//! Moves declarations of a module to a new file next to it, with the imports both sides need.

use std::fmt::Write as _;

use rustc_hash::FxHashSet;
use tsrs_ast::{self as ast, Kind, Node, SourceFile, Symbol};
use tsrs_core::collections::OrderedMap;
use tsrs_core::{P, tspath};
use tsrs_lsproto::CodeActionKind;

use crate::inline_variable::value_symbol;
use crate::quick_fixes::import_name_range;
use crate::signature::{is_alias, references};
use crate::{
    Edit, Refactoring, Selection, end_of, new_line_of, removal_range, start_of, text_of, walk,
};

/// The names imported from one module.
#[derive(Default)]
struct Names {
    default: Option<String>,
    namespace: Option<String>,
    named: Vec<String>,
}

pub fn move_to_file(selection: &Selection) -> Option<Refactoring> {
    let file = selection.file;
    // The rest of a file that is not a module can use the declaration without an import.
    if !file.statements().nodes().iter().any(|&s| is_module_syntax(s)) || file.is_declaration_file()
    {
        return None;
    }
    let moved = selected_declarations(selection)?;
    let is_moved = |node: P<Node>| ast::find_ancestor(node, |n| moved.contains(&n)).is_some();
    let names: Vec<P<Node>> =
        moved.iter().flat_map(|&statement| declared_names(statement)).collect();
    let first_name = names.first()?.text();

    let directory = tspath::get_directory_path(file.file_name());
    let extension = &file.file_name()[file.file_name().rfind('.')?..];
    let mut stem = first_name.to_string();
    let mut suffix = 1;
    while selection
        .ls
        .read_file(&tspath::combine_paths(&directory, &[&format!("{stem}{extension}")]))
        .is_some()
    {
        stem = format!("{first_name}{suffix}");
        suffix += 1;
    }
    let new_file = tspath::combine_paths(&directory, &[&format!("{stem}{extension}")]);
    let old_stem =
        file.file_name()[directory.len() + 1..file.file_name().len() - extension.len()].to_string();
    let suffix = specifier_extension(file);

    let text = file.text();
    let new_line = new_line_of(text);
    let quote = quote_of(file);
    let mut edits: Vec<Edit> = Vec::new();
    let mut imports: OrderedMap<String, Names> = OrderedMap::default();
    let mut to_export: FxHashSet<P<Node>> = FxHashSet::default();
    let mut used_by_rest: Vec<&'static str> = Vec::new();
    let mut imported_here: OrderedMap<P<Node>, bool> = OrderedMap::default();
    {
        let program = selection.ls.get_program();
        let mut checker = program.get_type_checker_for_file(selection.ctx, file);
        let mut seen: FxHashSet<(P<Symbol>, bool)> = FxHashSet::default();
        let mut possible = true;
        walk(file.as_node(), &mut |node| {
            if node.kind() != Kind::Identifier {
                return;
            }
            let Some(symbol) = value_symbol(&mut checker, node) else {
                return;
            };
            let inside = is_moved(node);
            let Some(&declaration) = symbol.declarations().first() else {
                return;
            };
            if ast::get_source_file_of_node(declaration) != Some(file) || declaration == node {
                return;
            }
            let is_import = is_alias(symbol.flags())
                && matches!(
                    declaration.kind(),
                    Kind::ImportSpecifier | Kind::ImportClause | Kind::NamespaceImport
                );
            if is_import {
                let is_name = ast::find_ancestor(node, |n| n == declaration).is_some();
                let kept = imported_here.entry(declaration).or_insert(false);
                *kept |= !inside && !is_name;
                if inside && seen.insert((symbol, inside)) {
                    possible &= add_import(&mut imports, declaration).is_some();
                }
                return;
            }
            let Some(statement) = top_level_statement(declaration) else {
                return;
            };
            if !declared_names(statement).iter().any(|name| name.parent() == Some(declaration)) {
                return;
            }
            if inside && !moved.contains(&statement) && seen.insert((symbol, inside)) {
                let specifier = format!("./{old_stem}{suffix}");
                imports.entry(specifier).or_default().named.push(symbol.name().to_string());
                to_export.insert(statement);
            } else if !inside && moved.contains(&statement) && seen.insert((symbol, inside)) {
                used_by_rest.push(symbol.name());
                to_export.insert(statement);
            }
        });
        if !possible {
            return None;
        }
    }

    // Imports only the moved code used.
    let unused: Vec<P<Node>> = imported_here
        .iter()
        .filter(|&(_, &kept)| !kept)
        .map(|(&declaration, _)| declaration)
        .filter(|&declaration| {
            let name = declaration.name().map(|name| name.text());
            name.is_some_and(|name| {
                imports.values().any(|names| {
                    names.default.as_deref() == Some(name)
                        || names.namespace.as_deref() == Some(name)
                        || names
                            .named
                            .iter()
                            .any(|n| n.rsplit(' ').next().is_some_and(|local| local == name))
                })
            })
        })
        .collect();
    remove_imports(selection, &unused, &mut edits)?;

    let mut content = String::new();
    for (specifier, names) in &imports {
        write_import(&mut content, names, specifier, quote, new_line);
    }
    if !content.is_empty() {
        content.push_str(new_line);
    }
    for (i, &statement) in moved.iter().enumerate() {
        let range = removal_range(statement, file);
        let start = tsrs_scanner::get_token_pos_of_node(statement, file, true);
        let own = start_of(statement, file);
        let export = to_export.contains(&statement) && !is_exported(statement);
        if i > 0 {
            content.push_str(new_line);
        }
        let _ = write!(
            content,
            "{}{}{}{new_line}",
            &text[start as usize..own as usize],
            if export { "export " } else { "" },
            &text[own as usize..end_of(statement) as usize],
        );
        edits.push(Edit::delete(range));
    }
    for &statement in file.statements().nodes() {
        if to_export.contains(&statement) && !moved.contains(&statement) && !is_exported(statement)
        {
            edits.push(Edit::insert(start_of(statement, file), "export "));
        }
    }

    // Other files import the names from their new place, or through this file where that cannot be written.
    let new_specifier = format!("./{stem}{suffix}");
    let mut other_files: OrderedMap<P<SourceFile>, Vec<Edit>> = OrderedMap::default();
    let mut reexported: Vec<&'static str> = Vec::new();
    for &name in &names {
        let is_public = top_level_statement(name).is_some_and(is_exported);
        if is_public && !update_importers(selection, name, &old_stem, &stem, &mut other_files)? {
            reexported.push(name.text());
        }
    }
    let mut header = String::new();
    if !used_by_rest.is_empty() {
        let names = Names {
            named: used_by_rest.iter().map(|name| (*name).to_string()).collect(),
            ..Names::default()
        };
        write_import(&mut header, &names, &new_specifier, quote, new_line);
    }
    if !reexported.is_empty() {
        let _ = write!(
            header,
            "export {{ {} }} from {quote}{new_specifier}{quote};{new_line}",
            reexported.join(", ")
        );
    }
    if !header.is_empty() {
        edits.push(Edit::insert(import_position(file), header));
    }

    let title = format!("Move to new file '{stem}{extension}'");
    let mut refactoring = Refactoring::new(title, CodeActionKind::REFACTOR_MOVE, edits);
    refactoring.other_files = other_files.into_iter().collect();
    refactoring.created = Some((new_file, content));
    Some(refactoring)
}

fn is_module_syntax(statement: P<Node>) -> bool {
    matches!(
        statement.kind(),
        Kind::ImportDeclaration | Kind::ExportDeclaration | Kind::ExportAssignment
    ) || is_exported(statement)
}

fn has_modifier(statement: P<Node>, kind: Kind) -> bool {
    statement
        .modifiers()
        .is_some_and(|modifiers| modifiers.nodes().iter().any(|modifier| modifier.kind() == kind))
}

fn is_exported(statement: P<Node>) -> bool {
    has_modifier(statement, Kind::ExportKeyword)
}

fn top_level_statement(node: P<Node>) -> Option<P<Node>> {
    ast::find_ancestor(node, |node| {
        node.parent().is_some_and(|parent| parent.kind() == Kind::SourceFile)
    })
}

/// The top-level declarations the selection touches; with a cursor, the one whose name or keyword it is on.
fn selected_declarations(selection: &Selection) -> Option<Vec<P<Node>>> {
    let file = selection.file;
    let selected: Vec<P<Node>> = if selection.start == selection.end {
        let token = tsrs_astnav::get_touching_property_name(file, selection.start);
        let statement = top_level_statement(token)?;
        let is_head =
            declared_names(statement).contains(&token) || token.parent() == Some(statement);
        if !is_head {
            return None;
        }
        vec![statement]
    } else {
        file.statements()
            .nodes()
            .iter()
            .copied()
            .filter(|&s| start_of(s, file) < selection.end && end_of(s) > selection.start)
            .collect()
    };
    let movable = selected.iter().all(|&statement| {
        !declared_names(statement).is_empty() && !has_modifier(statement, Kind::DefaultKeyword)
    });
    let is_everything = selected.len()
        == file
            .statements()
            .nodes()
            .iter()
            .filter(|&&s| s.kind() != Kind::ImportDeclaration)
            .count();
    (movable && !selected.is_empty() && !is_everything).then_some(selected)
}

/// The names a top-level statement declares; empty if it is not a declaration that can move.
fn declared_names(statement: P<Node>) -> Vec<P<Node>> {
    match statement.kind() {
        Kind::FunctionDeclaration
        | Kind::ClassDeclaration
        | Kind::InterfaceDeclaration
        | Kind::TypeAliasDeclaration
        | Kind::EnumDeclaration => statement.name().into_iter().collect(),
        Kind::VariableStatement => {
            let list = statement.as_variable_statement().declaration_list;
            let names: Vec<P<Node>> = list
                .as_variable_declaration_list()
                .declarations
                .nodes()
                .iter()
                .filter_map(|declaration| declaration.name())
                .collect();
            if names.iter().all(|name| name.kind() == Kind::Identifier) {
                names
            } else {
                Vec::new()
            }
        }
        _ => Vec::new(),
    }
}

fn add_import(imports: &mut OrderedMap<String, Names>, declaration: P<Node>) -> Option<()> {
    let import = ast::find_ancestor(declaration, |n| n.kind() == Kind::ImportDeclaration)?;
    let specifier = import.as_import_declaration().module_specifier.text();
    let clause = import.as_import_declaration().import_clause?;
    let is_type = clause.is_type_only();
    let names = imports.entry(specifier.to_string()).or_default();
    let name = declaration.name()?.text();
    match declaration.kind() {
        Kind::ImportClause => names.default = Some(name.to_string()),
        Kind::NamespaceImport => names.namespace = Some(name.to_string()),
        _ => {
            let kind = if is_type || declaration.is_type_only() { "type " } else { "" };
            let original = declaration
                .property_name()
                .map_or_else(String::new, |property| format!("{} as ", property.text()));
            names.named.push(format!("{kind}{original}{name}"));
        }
    }
    Some(())
}

fn write_import(out: &mut String, names: &Names, specifier: &str, quote: char, new_line: &str) {
    if let Some(namespace) = &names.namespace {
        let _ = write!(out, "import * as {namespace} from {quote}{specifier}{quote};{new_line}");
    }
    let mut parts = Vec::new();
    parts.extend(names.default.clone());
    if !names.named.is_empty() {
        parts.push(format!("{{ {} }}", names.named.join(", ")));
    }
    if !parts.is_empty() {
        let _ =
            write!(out, "import {} from {quote}{specifier}{quote};{new_line}", parts.join(", "));
    }
}

/// Removes imported names; None if two edits would touch the same import in a way that cannot be combined.
fn remove_imports(selection: &Selection, unused: &[P<Node>], edits: &mut Vec<Edit>) -> Option<()> {
    let file = selection.file;
    let mut by_import: OrderedMap<P<Node>, Vec<P<Node>>> = OrderedMap::default();
    for &declaration in unused {
        let import = ast::find_ancestor(declaration, |n| n.kind() == Kind::ImportDeclaration)?;
        by_import.entry(import).or_default().push(declaration);
    }
    for (import, names) in by_import {
        let clause = import.as_import_declaration().import_clause?.as_import_clause();
        let elements = match clause.named_bindings {
            Some(bindings) if bindings.kind() == Kind::NamedImports => bindings.elements(),
            _ => &[],
        };
        let total = usize::from(clause.name.is_some())
            + if elements.is_empty() {
                usize::from(clause.named_bindings.is_some())
            } else {
                elements.len()
            };
        if names.len() == total {
            edits.push(Edit::delete(removal_range(import, file)));
        } else if let &[name] = names.as_slice() {
            edits.push(Edit::delete(import_name_range(import, name, selection)?));
        } else {
            // Write the list that stays.
            let kept: Vec<&str> = elements
                .iter()
                .filter(|element| !names.contains(element))
                .map(|&element| text_of(element, file))
                .collect();
            if names.iter().any(|name| name.kind() != Kind::ImportSpecifier) || kept.is_empty() {
                continue;
            }
            let bindings = clause.named_bindings?;
            edits.push(Edit::replace(
                start_of(bindings, file),
                end_of(bindings),
                format!("{{ {} }}", kept.join(", ")),
            ));
        }
    }
    Some(())
}

/// Points named imports of `name` in other files at the new file. False if a use needs the old module to have it.
fn update_importers(
    selection: &Selection,
    name: P<Node>,
    old_stem: &str,
    new_stem: &str,
    other_files: &mut OrderedMap<P<SourceFile>, Vec<Edit>>,
) -> Option<bool> {
    let mut found = Vec::new();
    for reference in references(selection, name)? {
        let file = ast::get_source_file_of_node(reference)?;
        if file == selection.file {
            continue;
        }
        let Some(import) = ast::find_ancestor(reference, |n| n.kind() == Kind::ImportDeclaration)
        else {
            // Uses of the imported name follow its import; `ns.name` and re-exports do not have one.
            let parent = reference.parent()?;
            if matches!(parent.kind(), Kind::ExportSpecifier)
                || parent.kind() == Kind::PropertyAccessExpression
                    && parent.name() == Some(reference)
                || parent.kind() == Kind::QualifiedName
            {
                return Some(false);
            }
            continue;
        };
        let specifier_node = import.as_import_declaration().module_specifier;
        let specifier = specifier_node.text();
        let (directory, last) = specifier.rsplit_once('/')?;
        let extension = last.strip_prefix(old_stem);
        let element = ast::find_ancestor(reference, |n| n.kind() == Kind::ImportSpecifier);
        match (extension, element) {
            (Some(extension), Some(element))
                if extension.is_empty() || extension.starts_with('.') =>
            {
                found.push((file, import, element, format!("{directory}/{new_stem}{extension}")));
            }
            _ => return Some(false),
        }
    }
    // One edit per import: several names moved from one import would overlap.
    if found.iter().any(|(file, import, ..)| {
        other_files.get(file).is_some_and(|edits| {
            let range = removal_range(*import, *file);
            edits.iter().any(|edit| edit.range.overlaps(range) || edit.range.pos() == range.end())
        })
    }) {
        return Some(false);
    }
    for (file, import, element, specifier) in found {
        let elements = import
            .as_import_declaration()
            .import_clause?
            .as_import_clause()
            .named_bindings?
            .elements();
        let clause = import.as_import_declaration().import_clause?;
        let specifier_node = import.as_import_declaration().module_specifier;
        let edits = other_files.entry(file).or_default();
        if elements.len() == 1 && clause.as_import_clause().name.is_none() {
            edits.push(Edit::replace(
                start_of(specifier_node, file) + 1,
                end_of(specifier_node) - 1,
                specifier,
            ));
            continue;
        }
        let inner = Selection { ctx: selection.ctx, ls: selection.ls, file, start: 0, end: 0 };
        edits.push(Edit::delete(import_name_range(import, element, &inner)?));
        let quote = &text_of(specifier_node, file)[..1];
        let kind = if clause.is_type_only() { "type " } else { "" };
        edits.push(Edit::insert(
            end_of(import),
            format!(
                "{}import {kind}{{ {} }} from {quote}{specifier}{quote};",
                new_line_of(file.text()),
                text_of(element, file)
            ),
        ));
    }
    Some(true)
}

/// After the last import, or at the start.
fn import_position(file: P<SourceFile>) -> u32 {
    let last = file
        .statements()
        .nodes()
        .iter()
        .rfind(|statement| statement.kind() == Kind::ImportDeclaration);
    match last {
        Some(&import) => removal_range(import, file).source_end().unwrap_or_else(|| end_of(import)),
        None => file
            .statements()
            .nodes()
            .first()
            .map_or(0, |&statement| tsrs_scanner::get_token_pos_of_node(statement, file, true)),
    }
}

/// The extension the file's relative imports are written with, such as `.js`.
fn specifier_extension(file: P<SourceFile>) -> &'static str {
    file.statements()
        .nodes()
        .iter()
        .filter(|statement| statement.kind() == Kind::ImportDeclaration)
        .map(|statement| statement.as_import_declaration().module_specifier.text())
        .find(|specifier| specifier.starts_with('.'))
        .and_then(|specifier| {
            [".js", ".jsx", ".ts", ".tsx", ".mjs", ".mts"]
                .into_iter()
                .find(|extension| specifier.ends_with(extension))
        })
        .unwrap_or("")
}

fn quote_of(file: P<SourceFile>) -> char {
    file.statements()
        .nodes()
        .iter()
        .find(|statement| statement.kind() == Kind::ImportDeclaration)
        .map(|&s| text_of(s.as_import_declaration().module_specifier, file))
        .and_then(|text| text.chars().next())
        .unwrap_or('"')
}
