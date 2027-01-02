//! Functions in place of arrow functions.

use tsrs_ast::{self as ast, Kind, ModifierFlags, Node};
use tsrs_core::{P, TextRange};

use crate::conversions::{Conversion, uses_own_scope};
use crate::extract_function::reindent;
use crate::inline_variable::value_symbol;
use crate::{
    Edit, Selection, after_modifiers, end_of, indentation_at, indentation_unit,
    is_in_statement_list, line_start, list_element_range, new_line_of, start_of, text_of, walk,
};

/// `const f = (a) => a;` -> `function f(a) { return a; }`, with the cursor on the variable or before the body.
pub fn to_named_function(selection: &Selection, token: P<Node>) -> Conversion {
    let file = selection.file;
    let text = file.text();
    let between = |start: u32, end: u32| text[start as usize..end as usize].trim();
    let (declaration, function) = if let Some(found) = variable_at(token) {
        found
    } else {
        let function = arrow_at(selection, token)?;
        (function.parent().filter(|node| node.kind() == Kind::VariableDeclaration)?, function)
    };
    let name = declaration.name().filter(|name| name.kind() == Kind::Identifier)?;
    let list = declaration.parent()?;
    let statement = list.parent().filter(|&statement| {
        statement.kind() == Kind::VariableStatement && is_in_statement_list(statement)
    })?;
    // A type of the variable types the parameters, and a comment would be lost.
    if between(end_of(name), start_of(function, file)) != "=" || uses_own_scope(function) {
        return None;
    }
    // A function is known in its block only.
    let block = statement.parent()?;
    if !ast::is_let(list)
        && !ast::is_var_const(list)
        && block.kind() == Kind::Block
        && !block.parent().is_some_and(ast::is_function_like_declaration)
    {
        return None;
    }
    // A function cannot be assigned to.
    let mut is_assigned = false;
    walk(file.as_node(), &mut |node| {
        is_assigned |= node.kind() == Kind::Identifier
            && node.text() == name.text()
            && ast::is_write_access(node)
            && node.parent() != Some(declaration)
            && (!is_declaration_name(node) || ast::is_assignment_target(node));
    });
    let program = selection.ls.get_program();
    let mut checker = program.get_type_checker_for_file(selection.ctx, file);
    if is_assigned || value_symbol(&mut checker, name)?.declarations().len() != 1 {
        return None;
    }
    let indentation = indentation_at(text, start_of(statement, file));
    let end = if text_of(statement, file).ends_with(';') { ";" } else { "" };
    let written = as_function(selection, function, &format!(" {}", name.text()), indentation, end)?;
    let declarations = list.as_variable_declaration_list().declarations.nodes();
    if declarations.len() > 1 {
        let is_exported =
            ast::get_combined_modifier_flags(declaration).intersects(ModifierFlags::Export);
        let export = if is_exported { "export " } else { "" };
        let removed = list_element_range(declarations, declaration, file);
        let offsets = (removed.pos().source_offset()?, removed.end().source_offset()?);
        if between(offsets.0, start_of(declaration, file)).contains('/')
            || between(end_of(declaration), offsets.1).contains('/')
        {
            return None;
        }
        let new_line = new_line_of(text);
        return Some((
            "Convert to named function",
            vec![
                Edit::delete(removed),
                Edit::insert(
                    end_of(statement),
                    format!("{new_line}{indentation}{export}{written}"),
                ),
            ],
        ));
    }
    let start = start_of(list, file);
    let has_comment = between(start, start_of(name, file)).contains('/')
        || !matches!(between(end_of(function), end_of(statement)), "" | ";");
    let edit = Edit { range: TextRange::new(start, end_of(statement)), text: written };
    (!has_comment).then(|| ("Convert to named function", vec![edit]))
}

/// `(a) => a` -> `function (a) { return a; }`, with the cursor before the body.
pub fn to_anonymous_function(selection: &Selection, token: P<Node>) -> Conversion {
    let file = selection.file;
    if variable_at(token).is_some() {
        return None;
    }
    let function = arrow_at(selection, token)?;
    let start = start_of(function, file);
    // A statement that starts with `function` declares one.
    let is_statement = ast::find_ancestor(function, |node| {
        node.kind() == Kind::ExpressionStatement && start_of(node, file) == start
    })
    .is_some();
    if is_statement || uses_own_scope(function) {
        return None;
    }
    let indentation = indentation_at(file.text(), start);
    let mut written = as_function(selection, function, " ", indentation, ";")?;
    // `return(a)=>a`
    if file.text()[..start as usize].ends_with(|c: char| c.is_alphanumeric()) {
        written.insert(0, ' ');
    }
    let edit = Edit::replace(start, end_of(function), written);
    Some(("Convert to anonymous function", vec![edit]))
}

/// The variable the token belongs to, and the function that is its value.
fn variable_at(token: P<Node>) -> Option<(P<Node>, P<Node>)> {
    let parent = token.parent()?;
    let declaration = match parent.kind() {
        Kind::VariableDeclaration => parent,
        Kind::VariableDeclarationList => {
            let &[only] = parent.as_variable_declaration_list().declarations.nodes() else {
                return None;
            };
            only
        }
        _ => return None,
    };
    let function = declaration.initializer()?;
    match function.kind() {
        Kind::ArrowFunction => {}
        // By its own name it calls itself.
        Kind::FunctionExpression => {
            let name = function.name().map_or("", |name| name.text());
            let mut is_used = false;
            walk(function, &mut |node| {
                is_used |= node.kind() == Kind::Identifier
                    && node.text() == name
                    && function.name() != Some(node);
            });
            if is_used {
                return None;
            }
        }
        _ => return None,
    }
    Some((declaration, function))
}

/// The arrow function with the cursor before its body.
fn arrow_at(selection: &Selection, token: P<Node>) -> Option<P<Node>> {
    let file = selection.file;
    let function = ast::get_containing_function(token)
        .filter(|function| function.kind() == Kind::ArrowFunction)?;
    (start_of(token, file) < start_of(function.body()?, file)).then_some(function)
}

fn is_declaration_name(node: P<Node>) -> bool {
    node.parent().is_some_and(|parent| ast::is_declaration(parent) && parent.name() == Some(node))
}

/// The text of a function with another name and, in place of an expression, a block that ends its statement with `end`.
fn as_function(
    selection: &Selection,
    function: P<Node>,
    name: &str,
    indentation: &str,
    end: &str,
) -> Option<String> {
    let file = selection.file;
    let text = file.text();
    let head = after_modifiers(function, file);
    let modifiers = text[start_of(function, file) as usize..head as usize].trim();
    let modifiers = if modifiers.is_empty() { String::new() } else { format!("{modifiers} ") };
    let body = function.body()?;
    let (start, body_end) = (start_of(body, file), end_of(body));
    if function.kind() == Kind::FunctionExpression {
        let star =
            if function.as_function_expression().asterisk_token().is_some() { "*" } else { "" };
        let open = tsrs_astnav::find_child_of_kind(function, Kind::LessThanToken, file)
            .or_else(|| tsrs_astnav::find_child_of_kind(function, Kind::OpenParenToken, file))?;
        if text[head as usize..start_of(open, file) as usize].contains('/') {
            return None;
        }
        let rest = &text[start_of(open, file) as usize..body_end as usize];
        return Some(format!("{modifiers}function{star}{name}{rest}"));
    }
    let arrow = function.as_arrow_function().equals_greater_than_token?;
    let mut signature = text[head as usize..start_of(arrow, file) as usize].trim().to_string();
    if tsrs_astnav::find_child_of_kind(function, Kind::OpenParenToken, file).is_none() {
        signature = format!("({signature})");
    }
    let comment = text[end_of(arrow) as usize..start as usize].trim();
    let own = text_of(body, file);
    let body = if body.kind() == Kind::Block {
        if comment.contains("//") {
            return None;
        }
        let space = if comment.is_empty() { "" } else { " " };
        format!("{comment}{space}{own}")
    } else {
        let new_line = new_line_of(text);
        let inner = format!("{new_line}{indentation}{}", indentation_unit(text));
        let is_below = line_start(text, start) > end_of(arrow);
        let value = if is_below {
            own.to_string()
        } else {
            reindent(own, indentation, &inner[new_line.len()..], selection)
        };
        let comment = if comment.is_empty() { String::new() } else { format!("{inner}{comment}") };
        format!("{{{comment}{inner}return {value}{end}{new_line}{indentation}}}")
    };
    Some(format!("{modifiers}function{name}{signature} {body}"))
}
