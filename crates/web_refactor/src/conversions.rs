//! Rewrites of one expression or statement that keep its meaning.

use tsrs_ast::{self as ast, Kind, Node};
use tsrs_core::P;
use tsrs_lsproto::CodeActionKind;

use crate::arrow_functions::{to_anonymous_function, to_named_function};
use crate::{
    Edit, Refactoring, Selection, end_of, indentation_at, indentation_unit, is_operand,
    new_line_of, start_of, text_of, walk,
};

pub fn conversions(selection: &Selection) -> Vec<Refactoring> {
    let token = tsrs_astnav::get_token_at_position(selection.file, selection.start);
    [
        arrow_body(selection, token),
        to_template(selection, token),
        flip_if(selection, token),
        to_arrow(selection, token),
        add_braces(selection, token),
        to_named_function(selection, token),
        to_anonymous_function(selection, token),
    ]
    .into_iter()
    .flatten()
    .map(|(title, edits)| Refactoring::new(title, CodeActionKind::REFACTOR_REWRITE, edits))
    .collect()
}

pub type Conversion = Option<(&'static str, Vec<Edit>)>;

/// `() => a` and `() => { return a; }`, with the cursor on the arrow.
fn arrow_body(selection: &Selection, token: P<Node>) -> Conversion {
    let file = selection.file;
    let function = token.parent()?;
    if token.kind() != Kind::EqualsGreaterThanToken || function.kind() != Kind::ArrowFunction {
        return None;
    }
    let body = function.body()?;
    let (start, end) = (start_of(body, file), end_of(body));
    if body.kind() != Kind::Block {
        let text = file.text();
        let (new_line, unit) = (new_line_of(text), indentation_unit(text));
        let indentation = indentation_at(text, start_of(function, file));
        // `=> ({ a })` needs its parentheses only as a body.
        let value = match body.kind() {
            Kind::ParenthesizedExpression => text_of(body.expression()?, file),
            _ => text_of(body, file),
        };
        let block =
            format!("{{{new_line}{indentation}{unit}return {value};{new_line}{indentation}}}");
        return Some(("Add braces to arrow function", vec![Edit::replace(start, end, block)]));
    }
    let &[statement] = body.statements() else {
        return None;
    };
    if statement.kind() != Kind::ReturnStatement || has_comments(selection, body, statement) {
        return None;
    }
    let value = statement.expression()?;
    let text = text_of(value, file);
    let is_comma = value.kind() == Kind::BinaryExpression
        && value.as_binary_expression().operator_token.kind() == Kind::CommaToken;
    let text =
        if text.starts_with('{') || is_comma { format!("({text})") } else { text.to_string() };
    Some(("Remove braces from arrow function", vec![Edit::replace(start, end, text)]))
}

/// Whether the block has text besides its only statement. In unfinished code it can lack either brace.
fn has_comments(selection: &Selection, block: P<Node>, statement: P<Node>) -> bool {
    let file = selection.file;
    let text = file.text();
    let before = &text[start_of(block, file) as usize..start_of(statement, file) as usize];
    let after = &text[end_of(statement) as usize..end_of(block) as usize];
    !before.strip_prefix('{').unwrap_or(before).trim().is_empty()
        || !after.strip_suffix('}').unwrap_or(after).trim().is_empty()
}

/// `"a" + b` -> `` `a${b}` ``
fn to_template(selection: &Selection, token: P<Node>) -> Conversion {
    let file = selection.file;
    let is_plus = |node: P<Node>| {
        node.kind() == Kind::BinaryExpression
            && node.as_binary_expression().operator_token.kind() == Kind::PlusToken
    };
    let mut root = ast::find_ancestor(token, is_plus)?;
    while let Some(parent) = root.parent().filter(|&parent| is_plus(parent)) {
        root = parent;
    }
    // `a + b + "c"` adds `a` and `b` first; only what follows the first string is concatenation.
    let mut parts = Vec::new();
    let mut node = root;
    while is_plus(node) {
        let binary = node.as_binary_expression();
        parts.push(binary.right.get());
        node = binary.left;
    }
    parts.push(node);
    parts.reverse();
    let is_string = |node: P<Node>| {
        matches!(node.kind(), Kind::StringLiteral | Kind::NoSubstitutionTemplateLiteral)
    };
    if !is_string(parts[0]) && !parts.get(1).copied().is_some_and(is_string) {
        return None;
    }
    let mut template = "`".to_string();
    for part in parts {
        let text = text_of(part, file);
        if is_string(part) {
            // Without its closing quote, the string can be one quote or end in a longer character.
            let content = text.get(1..text.len() - 1).unwrap_or(&text[1..]);
            if part.kind() == Kind::StringLiteral {
                let quote = &text[..1];
                let content = content.replace(&format!("\\{quote}"), quote);
                template.push_str(&content.replace('`', "\\`").replace("${", "\\${"));
            } else {
                template.push_str(content);
            }
        } else {
            template.push_str("${");
            template.push_str(text);
            template.push('}');
        }
    }
    template.push('`');
    let edit = Edit::replace(start_of(root, file), end_of(root), template);
    Some(("Convert to template string", vec![edit]))
}

/// Swaps the branches, with the cursor on `if`.
fn flip_if(selection: &Selection, token: P<Node>) -> Conversion {
    let file = selection.file;
    let statement = if token.kind() == Kind::IfStatement { token } else { token.parent()? };
    if statement.kind() != Kind::IfStatement
        || selection.start > start_of(statement, file) + 2
        || selection.start < start_of(statement, file)
    {
        return None;
    }
    let branches = statement.as_if_statement();
    let otherwise = branches.else_statement?;
    // Without braces an `else` could belong to another `if`.
    if branches.then_statement.kind() != Kind::Block || otherwise.kind() != Kind::Block {
        return None;
    }
    let replace =
        |node: P<Node>, text: String| Edit::replace(start_of(node, file), end_of(node), text);
    Some((
        "Flip if-else",
        vec![
            replace(branches.expression, negated(branches.expression, selection)),
            replace(branches.then_statement, text_of(otherwise, file).to_string()),
            replace(otherwise, text_of(branches.then_statement, file).to_string()),
        ],
    ))
}

fn negated(condition: P<Node>, selection: &Selection) -> String {
    let file = selection.file;
    let text = text_of(condition, file);
    match condition.kind() {
        Kind::PrefixUnaryExpression if text.starts_with('!') => {
            let operand = text[1..].trim_start();
            // `!!a` negates to `!a`, which `!` then the operand already is.
            return operand
                .strip_prefix('(')
                .and_then(|inner| inner.strip_suffix(')'))
                .filter(|inner| !inner.contains(['(', ')']))
                .unwrap_or(operand)
                .to_string();
        }
        Kind::BinaryExpression => {
            let binary = condition.as_binary_expression();
            let opposite = match binary.operator_token.kind() {
                Kind::EqualsEqualsEqualsToken => Some("!=="),
                Kind::ExclamationEqualsEqualsToken => Some("==="),
                Kind::EqualsEqualsToken => Some("!="),
                Kind::ExclamationEqualsToken => Some("=="),
                // `!(a < b)` is not `a >= b` when one is NaN.
                _ => None,
            };
            if let Some(opposite) = opposite {
                let (left, right) = (text_of(binary.left, file), text_of(binary.right.get(), file));
                return format!("{left} {opposite} {right}");
            }
        }
        Kind::Identifier
        | Kind::CallExpression
        | Kind::PropertyAccessExpression
        | Kind::ElementAccessExpression
        | Kind::ParenthesizedExpression => return format!("!{text}"),
        _ => {}
    }
    format!("!({text})")
}

/// `function (a) { ... }` -> `(a) => { ... }`, with the cursor on `function`.
fn to_arrow(selection: &Selection, token: P<Node>) -> Conversion {
    let file = selection.file;
    let function = ast::find_ancestor(token, |node| node.kind() == Kind::FunctionExpression)?;
    let text = file.text();
    let start = start_of(function, file);
    let body = function.body()?;
    let head = &text[start as usize..start_of(body, file) as usize];
    let keyword = head.find("function")?;
    if selection.start > start + keyword as u32 + 8 || function.name().is_some() {
        return None;
    }
    let after = &head[keyword + 8..];
    // A generator has no arrow form, and only a function can be constructed.
    if after.trim_start().starts_with('*')
        || uses_own_scope(function)
        || function.parent().is_some_and(|parent| parent.kind() == Kind::NewExpression)
    {
        return None;
    }
    let mut arrow = format!("{}{} => {}", &head[..keyword], after.trim(), text_of(body, file));
    if function.parent().is_some_and(|parent| {
        matches!(parent.kind(), Kind::BinaryExpression | Kind::ConditionalExpression)
            || is_operand(function)
    }) {
        arrow = format!("({arrow})");
    }
    Some(("Convert to arrow function", vec![Edit::replace(start, end_of(function), arrow)]))
}

/// Whether the function has `this`, `arguments` and the like in it.
pub fn uses_own_scope(function: P<Node>) -> bool {
    // Nested functions count, too: telling whose `this` it is would not allow much more.
    let mut found = false;
    walk(function, &mut |node| {
        found |= matches!(node.kind(), Kind::ThisKeyword | Kind::SuperKeyword)
            || (node.kind() == Kind::MetaProperty
                && node.name().is_some_and(|name| name.text() == "target"))
            || node.kind() == Kind::Identifier && matches!(node.text(), "arguments" | "this");
    });
    found
}

/// `if (a) b();` -> `if (a) { b(); }`, with the cursor on the keyword.
fn add_braces(selection: &Selection, token: P<Node>) -> Conversion {
    let file = selection.file;
    let statement = token.parent()?;
    let body = match (token.kind(), statement.kind()) {
        (Kind::ElseKeyword, Kind::IfStatement) => statement.as_if_statement().else_statement?,
        (Kind::IfKeyword, Kind::IfStatement) => statement.as_if_statement().then_statement,
        (
            Kind::ForKeyword | Kind::WhileKeyword,
            Kind::ForStatement | Kind::ForInStatement | Kind::ForOfStatement | Kind::WhileStatement,
        ) => statement.statement(),
        _ => return None,
    };
    if matches!(body.kind(), Kind::Block | Kind::IfStatement) {
        return None;
    }
    let text = file.text();
    let (new_line, unit) = (new_line_of(text), indentation_unit(text));
    let indentation = indentation_at(text, start_of(statement, file));
    let start = start_of(body, file);
    let previous = text[..start as usize].trim_end().len() as u32;
    let between = &text[token.end().source_offset()? as usize..start as usize];
    if between.contains("//") {
        return None;
    }
    let block =
        format!(" {{{new_line}{indentation}{unit}{}{new_line}{indentation}}}", text_of(body, file));
    Some(("Add braces", vec![Edit::replace(previous, end_of(body), block)]))
}
