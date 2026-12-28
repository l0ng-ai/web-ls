//! Moves declarations of a module to a new file next to it, with the imports both sides need.

use std::fmt::Write as _;

use rustc_hash::FxHashSet;
use tsrs_ast::{self as ast, Kind, Node, SourceFile, Symbol, SymbolFlags};
use tsrs_core::collections::OrderedMap;
use tsrs_core::{ModuleResolutionKind, P, tspath};
use tsrs_lsproto::CodeActionKind;

use crate::inline_variable::{exported_name, value_symbol};
use crate::quick_fixes::import_name_range;
use crate::signature::{is_alias, references};
use crate::{
    Edit, Refactoring, Selection, end_of, is_script_with_types, line_start, new_line_of,
    removal_range, start_of, text_of, walk,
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
    let mut moved = selected_declarations(selection)?;
    add_related(file, &mut moved);
    if moved.len() == file.statements().nodes().iter().filter(|s| !is_import(**s)).count() {
        return None;
    }
    let is_component = file.is_content_mapped();
    if is_component && !moved.iter().all(|&statement| can_leave_component(statement)) {
        return None;
    }
    let is_moved = |node: P<Node>| ast::find_ancestor(node, |n| moved.contains(&n)).is_some();
    // Overloads have one name.
    let mut names: Vec<P<Node>> = Vec::new();
    for name in moved.iter().flat_map(|&statement| declared_names(statement)) {
        if !names.iter().any(|other| other.text() == name.text()) {
            names.push(name);
        }
    }
    let first_name = names.first()?.text();

    let directory = tspath::get_directory_path(file.file_name());
    // Svelte compiles `name.svelte.ts`.
    let is_svelte = file.file_name().rsplit('.').nth(1) == Some("svelte");
    let own_extension = if is_svelte {
        &file.file_name()[file.file_name().rfind(".svelte.")?..]
    } else {
        &file.file_name()[file.file_name().rfind('.')?..]
    };
    let extension = match (is_component, is_script_with_types(file)) {
        (false, _) => own_extension,
        (true, true) => ".ts",
        (true, false) => ".js",
    };
    let mut stem = first_name.to_string();
    let mut suffix = 1;
    // An import of `./name` could mean any of them.
    let is_taken = |stem: &str| {
        [extension, ".ts", ".tsx", ".d.ts", ".js", ".jsx", ".mts", ".cts", "/index.ts"].iter().any(
            |extension| {
                let path = tspath::combine_paths(&directory, &[&format!("{stem}{extension}")]);
                selection.ls.read_file(&path).is_some()
            },
        )
    };
    while is_taken(&stem) {
        stem = format!("{first_name}{suffix}");
        suffix += 1;
    }
    let new_file = tspath::combine_paths(&directory, &[&format!("{stem}{extension}")]);
    let old_stem = file.file_name()
        [directory.len() + 1..file.file_name().len() - own_extension.len()]
        .to_string();
    let suffix =
        format!("{}{}", if is_svelte { ".svelte" } else { "" }, specifier_extension(selection));

    let text = file.text();
    let new_line = new_line_of(text);
    let quote = quote_of(file);
    let mut edits: Vec<Edit> = Vec::new();
    let mut imports: OrderedMap<String, Names> = OrderedMap::default();
    let mut to_export: FxHashSet<P<Node>> = FxHashSet::default();
    let mut used_by_rest: Vec<&'static str> = Vec::new();
    let mut imported_here: OrderedMap<P<Node>, bool> = OrderedMap::default();
    // `export { name }` and `export default name`.
    let mut listed: Vec<&'static str> = Vec::new();
    walk(file.as_node(), &mut |node| {
        if node.kind() != Kind::Identifier {
            return;
        }
        let is_default = node.parent().is_some_and(|parent| {
            parent.kind() == Kind::ExportAssignment && parent.expression() == Some(node)
        });
        let exported = exported_name(node);
        if exported == Some(node.text()) {
            listed.push(node.text());
        }
        if !is_default && exported.is_none() {
            return;
        }
        let Some(&name) = names.iter().find(|name| name.text() == node.text()) else {
            return;
        };
        if !used_by_rest.contains(&name.text()) {
            used_by_rest.push(name.text());
        }
        to_export.extend(top_level_statement(name));
        // A type of this file needs no `type` in the list, an imported one can.
        let is_marked = ast::find_ancestor(node, |n| {
            n.is_type_only() && matches!(n.kind(), Kind::ExportSpecifier | Kind::ExportDeclaration)
        })
        .is_some();
        if !is_default && !is_marked && top_level_statement(name).is_some_and(is_type) {
            edits.push(Edit::insert(start_of(node, file), "type "));
        }
    });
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
            let statement = top_level_statement(declaration).filter(|&statement| {
                declared_names(statement).iter().any(|name| name.parent() == Some(declaration))
            });
            let Some(statement) = statement else {
                // The type parameters of a component.
                let is_local = SymbolFlags::TypeParameter | SymbolFlags::Variable;
                possible &=
                    !inside || is_moved(declaration) || !symbol.flags().intersects(is_local);
                return;
            };
            // Only the module that declares a variable can assign to it.
            possible &= inside == moved.contains(&statement) || !ast::is_write_access(node);
            if inside && !moved.contains(&statement) && seen.insert((symbol, inside)) {
                let specifier = format!("./{old_stem}{suffix}");
                let name = specifier_of(statement, symbol.name());
                imports.entry(specifier).or_default().named.push(name);
                to_export.insert(statement);
            } else if !inside && moved.contains(&statement) && seen.insert((symbol, inside)) {
                if !used_by_rest.contains(&symbol.name()) {
                    used_by_rest.push(symbol.name());
                }
                to_export.insert(statement);
            }
        });
        // Nothing can be imported from the code of a component.
        if !possible || is_component && !to_export.iter().all(|statement| moved.contains(statement))
        {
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

    // The code of a component can be indented as a whole.
    let indent = &text[line_start(text, start_of(moved[0], file)) as usize..];
    let indent = &indent[..indent.len() - indent.trim_start_matches([' ', '\t']).len()];
    let mut content = String::new();
    let first = file.statements().nodes().first().map_or(0, |&s| start_of(s, file));
    if text[..first as usize].contains("// @ts-nocheck") {
        content.push_str("// @ts-nocheck");
        content.push_str(new_line);
    }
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
            without_indent(&text[start as usize..own as usize], indent),
            if export { "export " } else { "" },
            without_indent(&text[own as usize..end_of(statement) as usize], indent),
        );
        edits.push(Edit::delete(range));
    }
    for &statement in file.statements().nodes() {
        let is_listed =
            || declared_names(statement).iter().all(|name| listed.contains(&name.text()));
        if to_export.contains(&statement)
            && !moved.contains(&statement)
            && !is_exported(statement)
            && !is_listed()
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
        let imported = Names {
            named: used_by_rest.iter().map(|name| moved_specifier(&names, name)).collect(),
            ..Names::default()
        };
        write_import(&mut header, &imported, &new_specifier, quote, new_line);
    }
    if !reexported.is_empty() {
        let named: Vec<String> =
            reexported.iter().map(|name| moved_specifier(&names, name)).collect();
        let (keyword, list) = named_list(&named);
        let _ =
            write!(header, "export {keyword}{list} from {quote}{new_specifier}{quote};{new_line}");
    }
    if !header.is_empty() {
        if !indent.is_empty() {
            let has_import =
                file.statements().nodes().iter().any(|&statement| is_import(statement));
            header = header
                .split_inclusive('\n')
                .flat_map(|line| if has_import { [indent, line] } else { [line, indent] })
                .collect();
        }
        // Before an `export` that is added at the same place.
        edits.insert(0, Edit::insert(import_position(file), header));
    }

    let title = format!("Move to new file '{stem}{extension}'");
    let mut refactoring = Refactoring::new(title, CodeActionKind::REFACTOR_MOVE, edits);
    refactoring.other_files = other_files.into_iter().collect();
    refactoring.created = Some((new_file, content));
    Some(refactoring)
}

/// Types, functions and constants that work in any module, unlike what belongs to an instance of the component.
fn can_leave_component(statement: P<Node>) -> bool {
    let is_plain = match statement.kind() {
        Kind::FunctionDeclaration => true,
        Kind::VariableStatement => {
            let list = statement.as_variable_statement().declaration_list;
            list.as_variable_declaration_list().declarations.nodes().iter().all(|declaration| {
                declaration.initializer().is_some_and(|initializer| {
                    ast::is_function_like(initializer) || ast::is_literal_expression(initializer)
                })
            }) && ast::is_var_const(list)
        }
        _ => is_type(statement),
    };
    let mut is_free = is_plain
        && !is_exported(statement)
        && declared_names(statement).iter().all(|name| name.text() != "Props");
    walk(statement, &mut |node| {
        // Runes and stores, the page, and JSX, which each framework compiles in its own way.
        is_free &= !(node.kind() == Kind::Identifier
            && (node.text().starts_with('$') || node.text() == "Astro")
            || ast::is_jsx_opening_like_element(node)
            || node.kind() == Kind::JsxFragment);
    });
    is_free
}

fn without_indent(text: &str, indent: &str) -> String {
    if indent.is_empty() {
        return text.to_string();
    }
    text.split_inclusive('\n').map(|line| line.strip_prefix(indent).unwrap_or(line)).collect()
}

fn is_import(statement: P<Node>) -> bool {
    statement.kind() == Kind::ImportDeclaration
}

fn is_type(statement: P<Node>) -> bool {
    matches!(statement.kind(), Kind::InterfaceDeclaration | Kind::TypeAliasDeclaration)
}

/// How an import names what the statement declares.
fn specifier_of(statement: P<Node>, name: &str) -> String {
    format!("{}{name}", if is_type(statement) { "type " } else { "" })
}

fn moved_specifier(names: &[P<Node>], name: &str) -> String {
    names
        .iter()
        .find(|node| node.text() == name)
        .and_then(|&node| top_level_statement(node))
        .map_or_else(|| name.to_string(), |statement| specifier_of(statement, name))
}

/// `type ` for a list of nothing else, and the list in braces.
fn named_list(named: &[String]) -> (&'static str, String) {
    let types: Vec<&str> = named.iter().filter_map(|name| name.strip_prefix("type ")).collect();
    if types.len() == named.len() {
        ("type ", format!("{{ {} }}", types.join(", ")))
    } else {
        ("", format!("{{ {} }}", named.join(", ")))
    }
}

/// The overloads of a function, declarations merged with one, and `Component.displayName = "..."` stay together.
fn add_related(file: P<SourceFile>, moved: &mut Vec<P<Node>>) {
    let names: Vec<&str> =
        moved.iter().flat_map(|&s| declared_names(s)).map(|name| name.text()).collect();
    let is_related = |statement: P<Node>| {
        if statement.kind() != Kind::ExpressionStatement {
            let declared = declared_names(statement);
            return declared.iter().any(|name| names.contains(&name.text())).then_some(());
        }
        let expression = statement.expression()?;
        if expression.kind() != Kind::BinaryExpression {
            return None;
        }
        let binary = expression.as_binary_expression();
        let is_assignment = binary.operator_token.kind() == Kind::EqualsToken
            && binary.left.kind() == Kind::PropertyAccessExpression;
        let object = binary.left.expression().filter(|_| is_assignment)?;
        (object.kind() == Kind::Identifier && names.contains(&object.text())).then_some(())
    };
    let related: Vec<P<Node>> = file
        .statements()
        .nodes()
        .iter()
        .copied()
        .filter(|&statement| is_related(statement).is_some())
        .collect();
    *moved = related;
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
    let mut keyword = "";
    if !names.named.is_empty() {
        let (kind, list) = named_list(&names.named);
        if parts.is_empty() {
            keyword = kind;
            parts.push(list);
        } else {
            parts.push(format!("{{ {} }}", names.named.join(", ")));
        }
    }
    if !parts.is_empty() {
        let _ = write!(
            out,
            "import {keyword}{} from {quote}{specifier}{quote};{new_line}",
            parts.join(", ")
        );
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
            // `const { name } = await import("...")`
            if matches!(parent.kind(), Kind::ExportSpecifier | Kind::BindingElement)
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
        // `./name` can also be the index of a directory, which passes the name on.
        if !is_module(selection, specifier_node) {
            return Some(false);
        }
        match (extension, element) {
            (Some(extension), Some(element))
                if extension.is_empty() || extension.starts_with('.') =>
            {
                // A class is found by its name and by its constructor.
                if found.iter().any(|&(_, _, other, _)| other == element) {
                    continue;
                }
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

/// Whether the import's path leads to the selection's file.
fn is_module(selection: &Selection, specifier: P<Node>) -> bool {
    let Some(file) = ast::get_source_file_of_node(specifier) else {
        return false;
    };
    let program = selection.ls.get_program();
    let mut checker = program.get_type_checker_for_file(selection.ctx, file);
    checker
        .get_symbol_at_location_exported(specifier)
        .is_some_and(|module| module.declarations().contains(&selection.file.as_node()))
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
fn specifier_extension(selection: &Selection) -> &'static str {
    let is_required = matches!(
        selection.ls.get_program().options().get_module_resolution_kind(),
        ModuleResolutionKind::NODE16 | ModuleResolutionKind::NODE_NEXT
    );
    let file = selection.file;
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
        .unwrap_or(match file.file_name().rsplit('.').next() {
            Some("mts" | "mjs") if is_required => ".mjs",
            Some("cts" | "cjs") if is_required => ".cjs",
            _ if is_required => ".js",
            _ => "",
        })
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
