//! Refactorings that depend on every use of a declaration in the program.

use tsrs_ast::{self as ast, Kind, Node, SourceFile, SymbolFlags};
use tsrs_core::P;
use tsrs_core::collections::OrderedMap;
use tsrs_lsproto::CodeActionKind;

use crate::inline_variable::{has_effects, value_symbol};
use crate::{
    Edit, Refactoring, Selection, is_in_statement_list, list_element_range, removal_range, start_of,
};

/// The nodes that refer to the declaration named `name`, itself included. None if one is not a node of the program.
pub fn references(selection: &Selection, name: P<Node>) -> Option<Vec<P<Node>>> {
    let files = selection.ls.get_program().get_source_files();
    selection
        .ls
        .get_referenced_symbols_for_node_exported(
            selection.ctx,
            start_of(name, selection.file),
            name,
            files,
        )
        .iter()
        .flat_map(|symbol| &symbol.references)
        .map(|entry| entry.node())
        .collect()
}

/// The declaration whose name the cursor is on.
fn declaration_at(selection: &Selection) -> Option<(P<Node>, P<Node>)> {
    let name = tsrs_astnav::get_touching_property_name(selection.file, selection.start);
    let declaration = name.parent()?;
    (name.kind() == Kind::Identifier && declaration.name() == Some(name))
        .then_some((name, declaration))
}

/// Deletes a declaration nothing refers to.
pub fn delete_unused(selection: &Selection) -> Option<Refactoring> {
    let file = selection.file;
    let (name, declaration) = declaration_at(selection)?;
    let target = match declaration.kind() {
        Kind::VariableDeclaration => {
            let list = declaration.parent()?;
            let statement = list.parent()?;
            // `for (let i = 0; ...)` declares a variable, too, and is a statement of its own.
            let is_only = statement.kind() == Kind::VariableStatement
                && list.as_variable_declaration_list().declarations.nodes().len() == 1;
            if !is_only || declaration.initializer().is_some_and(has_effects_when_deleted) {
                return None;
            }
            statement
        }
        _ => declaration,
    };
    let is_member = target.parent().is_some_and(|parent| {
        ast::is_class_like(parent) || parent.kind() == Kind::InterfaceDeclaration
    });
    if !is_in_statement_list(target) && !is_member {
        return None;
    }
    // The props of a component are used through types that do not lead back here.
    if file.is_content_mapped() && target.kind() == Kind::PropertySignature {
        return None;
    }
    // Uses inside the declaration, such as a recursive call, go with it.
    let is_used = references(selection, name)?.into_iter().any(|reference| {
        reference != name && ast::find_ancestor(reference, |node| node == target).is_none()
    });
    if is_used {
        return None;
    }
    Some(Refactoring::new(
        format!("Delete '{}' (no usages found)", name.text()),
        CodeActionKind::REFACTOR_REWRITE,
        vec![Edit::delete(removal_range(target, file))],
    ))
}

/// A function or a new object is not evaluated by deleting it, but a call was.
fn has_effects_when_deleted(initializer: P<Node>) -> bool {
    !matches!(
        initializer.kind(),
        Kind::ArrowFunction
            | Kind::FunctionExpression
            | Kind::ClassExpression
            | Kind::ObjectLiteralExpression
            | Kind::ArrayLiteralExpression
    ) && has_effects(initializer)
}

/// Removes an unused parameter from a function and its argument from every call.
pub fn remove_parameter(selection: &Selection) -> Option<Refactoring> {
    let file = selection.file;
    let (name, parameter) = declaration_at(selection)?;
    let function = parameter.parent()?;
    if parameter.kind() != Kind::Parameter
        || !matches!(function.kind(), Kind::FunctionDeclaration | Kind::MethodDeclaration)
        || parameter.modifiers().is_some()
    {
        return None;
    }
    // A method can implement or override one with the same parameters.
    let has_heritage = function.kind() == Kind::MethodDeclaration
        && function.parent().is_some_and(|class| {
            let mut found = false;
            class.for_each_child(&mut |child| {
                found |= child.kind() == Kind::HeritageClause;
                false
            });
            found
        });
    if has_heritage || references(selection, name)?.iter().any(|&reference| reference != name) {
        return None;
    }
    let function_name = function.name()?;
    {
        let program = selection.ls.get_program();
        let mut checker = program.get_type_checker_for_file(selection.ctx, file);
        // Overloads.
        if value_symbol(&mut checker, function_name)?.declarations().len() != 1 {
            return None;
        }
    }
    let index = function.parameters().iter().position(|&p| p == parameter)?;
    let mut edits: OrderedMap<P<SourceFile>, Vec<Edit>> = OrderedMap::default();
    edits.entry(file).or_default().push(Edit::delete(list_element_range(
        function.parameters(),
        parameter,
        file,
    )));
    for reference in references(selection, function_name)? {
        if reference == function_name {
            continue;
        }
        let parent = reference.parent()?;
        if matches!(parent.kind(), Kind::ImportSpecifier | Kind::ExportSpecifier) {
            // `import { f as g }`: uses of `g` are references of their own.
            continue;
        }
        let callee =
            if parent.kind() == Kind::PropertyAccessExpression { parent } else { reference };
        let call = callee.parent()?;
        if call.kind() != Kind::CallExpression || call.expression() != Some(callee) {
            return None;
        }
        let arguments = call.arguments();
        if arguments.iter().take(index + 1).any(|a| a.kind() == Kind::SpreadElement) {
            return None;
        }
        if let Some(&argument) = arguments.get(index) {
            if has_effects_when_deleted(argument) {
                return None;
            }
            let call_file = ast::get_source_file_of_node(call)?;
            // Calls nested in each other's arguments would need overlapping edits.
            let nested = ast::find_ancestor(argument.parent()?.parent(), |node| {
                node.kind() == Kind::CallExpression
                    && node.expression().is_some_and(|callee| {
                        callee.kind() == Kind::Identifier && callee.text() == function_name.text()
                    })
            });
            if nested.is_some() {
                return None;
            }
            edits
                .entry(call_file)
                .or_default()
                .push(Edit::delete(list_element_range(arguments, argument, call_file)));
        }
    }
    let own = edits.shift_remove(&file).unwrap_or_default();
    let mut refactoring = Refactoring::new(
        format!("Remove parameter '{}' and its arguments", name.text()),
        CodeActionKind::REFACTOR_REWRITE,
        own,
    );
    refactoring.other_files = edits.into_iter().collect();
    Some(refactoring)
}

/// Whether a symbol is an import, that is, only a name for a declaration elsewhere.
pub fn is_alias(flags: SymbolFlags) -> bool {
    flags.intersects(SymbolFlags::Alias)
}
