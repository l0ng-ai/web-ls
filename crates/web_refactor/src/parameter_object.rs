//! One object in place of a function's parameters, here and in every call.

use tsrs_ast::{self as ast, Kind, Node, SourceFile};
use tsrs_core::P;
use tsrs_core::collections::OrderedMap;
use tsrs_lsproto::CodeActionKind;

use crate::extract_function::printed;
use crate::signature::{calls_of, mentions};
use crate::{Edit, Refactoring, Selection, end_of, is_script_with_types, start_of, text_of, walk};

/// `function f(a: A, b: B)` -> `function f({ a, b }: { a: A; b: B; })`, and `f(x, y)` -> `f({ a: x, b: y })`.
pub fn parameters_to_object(selection: &Selection) -> Option<Refactoring> {
    let file = selection.file;
    let token = tsrs_astnav::get_touching_token(file, selection.start);
    let function = ast::get_containing_function(token)?;
    let body = function.body()?;
    if !is_script_with_types(file)
        // In its documentation.
        || selection.start < start_of(function, file)
        || start_of(token, file) >= start_of(body, file)
    {
        return None;
    }
    let name = match function.kind() {
        Kind::FunctionDeclaration => function.name()?,
        Kind::MethodDeclaration if ast::is_class_like(function.parent()?) => function.name()?,
        Kind::Constructor => {
            tsrs_astnav::find_child_of_kind(function, Kind::ConstructorKeyword, file)?
        }
        Kind::ArrowFunction | Kind::FunctionExpression => {
            let variable = function.parent().filter(|node| {
                node.kind() == Kind::VariableDeclaration
                    && ast::is_var_const(*node)
                    && node.type_node().is_none()
            })?;
            variable.name()?
        }
        _ => return None,
    };
    let all = function.parameters();
    let has_this = all.first().is_some_and(|&first| ast::is_this_parameter(first));
    let parameters = &all[usize::from(has_this)..];
    let (&first, &last) = (parameters.first()?, parameters.last()?);
    let is_value = matches!(function.kind(), Kind::ArrowFunction | Kind::FunctionExpression);
    // By its own name it calls itself.
    if is_value && function.name().is_some_and(|own| {
        mentions(body, own.text())
            || parameters.iter().any(|&parameter| mentions(parameter, own.text()))
    })
        // What a decorator registers gets its arguments from elsewhere.
        || ast::has_decorators(function)
        || function.kind() == Kind::Constructor && ast::has_decorators(function.parent()?)
        || mentions(function, "arguments")
        || !are_independent(function, parameters)
        // In an object type it is not the one of the class.
        || parameters.iter().filter_map(|parameter| parameter.type_node()).any(has_this_type)
        || has_directive(body)
    {
        return None;
    }
    let names: Vec<&str> = parameters
        .iter()
        .map(|parameter| parameter.name().filter(|name| name.kind() == Kind::Identifier))
        .map(|name| name.map(|name| name.text()))
        .collect::<Option<_>>()?;
    let written = written(selection, function, parameters, &names)?;
    let is_rest = last.as_parameter_declaration().dot_dot_dot_token().is_some();
    let is_optional = |parameter: P<Node>| {
        parameter.question_token().is_some()
            || parameter.initializer().is_some()
            || is_rest && parameter == last
    };
    let required = parameters.iter().rposition(|&p| !is_optional(p)).map_or(0, |i| i + 1);

    let mut edits: OrderedMap<P<SourceFile>, Vec<Edit>> = OrderedMap::default();
    let mut written_edits = vec![Edit::replace(start_of(first, file), end_of(last), written)];
    if function.kind() == Kind::ArrowFunction
        && tsrs_astnav::find_child_of_kind(function, Kind::OpenParenToken, file).is_none()
    {
        written_edits.insert(0, Edit::insert(start_of(first, file), "("));
        written_edits.push(Edit::insert(end_of(last), ")"));
    }
    edits.insert(file, written_edits);
    for call in calls_of(selection, function, name)? {
        let arguments = call.arguments();
        let call_file = ast::get_source_file_of_node(call)?;
        // In a default value, which is replaced as a whole.
        if call_file == file && (first.pos()..last.end()).contains(&call.pos()) {
            return None;
        }
        let is_complete = arguments.len() >= required
            && (is_rest || arguments.len() <= parameters.len())
            && arguments.iter().all(|argument| argument.kind() != Kind::SpreadElement);
        if !is_complete {
            return None;
        }
        let (Some(&start), Some(&end)) = (arguments.first(), arguments.last()) else {
            continue;
        };
        let edits = edits.entry(call_file).or_default();
        for (index, (&argument, &name)) in arguments.iter().zip(&names).enumerate() {
            let brace = if argument == start { "{ " } else { "" };
            let is_list = is_rest && index + 1 == parameters.len();
            let is_same = argument.kind() == Kind::Identifier && argument.text() == name;
            let property = if is_list {
                format!("{brace}{name}: [")
            } else if is_same {
                brace.to_string()
            } else {
                format!("{brace}{name}: ")
            };
            if !property.is_empty() {
                edits.push(Edit::insert(start_of(argument, call_file), property));
            }
        }
        let close = if is_rest && arguments.len() >= parameters.len() { "] }" } else { " }" };
        edits.push(Edit::insert(end_of(end), close));
    }
    Some(Refactoring::across_files(
        "Convert parameters to destructured object",
        CodeActionKind::REFACTOR_REWRITE,
        file,
        edits,
    ))
}

fn has_this_type(kind: P<Node>) -> bool {
    let mut found = false;
    walk(kind, &mut |node| found |= node.kind() == Kind::ThisType);
    found
}

/// Whether the body starts with `"use strict"` or the like, which is not allowed with a pattern.
pub fn has_directive(body: P<Node>) -> bool {
    body.kind() == Kind::Block
        && body.statements().first().is_some_and(|first| {
            first.kind() == Kind::ExpressionStatement
                && first.expression().is_some_and(|value| value.kind() == Kind::StringLiteral)
        })
}

/// Whether no type refers to a parameter, which a pattern does not allow.
pub fn are_independent(function: P<Node>, parameters: &[P<Node>]) -> bool {
    let mut refers = function.type_node().is_some_and(|kind| kind.kind() == Kind::TypePredicate);
    for kind in parameters.iter().filter_map(|parameter| parameter.type_node()) {
        walk(kind, &mut |node| {
            refers |= node.kind() == Kind::TypeQuery
                && parameters
                    .iter()
                    .filter_map(|parameter| parameter.name())
                    .filter(|name| name.kind() == Kind::Identifier)
                    .any(|name| mentions(node, name.text()));
        });
    }
    !refers
}

/// The pattern and its type. None if a comment would be lost or a type cannot be written.
fn written(
    selection: &Selection,
    function: P<Node>,
    parameters: &[P<Node>],
    names: &[&str],
) -> Option<String> {
    let file = selection.file;
    let (first, last) = (*parameters.first()?, *parameters.last()?);
    let own = &file.text()[start_of(first, file) as usize..end_of(last) as usize];
    if own.contains("//") || own.contains("/*") {
        return None;
    }
    let mut checker = selection.checker_of_types()?;
    let (mut pattern, mut members) = (Vec::new(), Vec::new());
    let mut is_optional = true;
    for (&parameter, name) in parameters.iter().zip(names) {
        if parameter.modifiers().is_some() {
            return None;
        }
        let initializer = parameter.initializer();
        let is_rest = parameter.as_parameter_declaration().dot_dot_dot_token().is_some();
        let kind = match parameter.type_node() {
            Some(kind) => Some(text_of(kind, file).to_string()),
            None if initializer.is_some() || is_rest => {
                let kind = checker.get_type_at_location(parameter);
                Some(printed(selection, &mut checker, kind, function)?)
            }
            None => None,
        };
        let value = initializer.map(|value| text_of(value, file));
        if is_rest {
            let list = checker.get_type_at_location(parameter);
            if !checker.is_array_type(list) {
                return None;
            }
        }
        pattern.push(match value {
            Some(value) => format!("{name} = {value}"),
            None if is_rest => format!("{name} = []"),
            None => (*name).to_string(),
        });
        let can_be_left_out =
            is_rest || initializer.is_some() || parameter.question_token().is_some();
        is_optional &= can_be_left_out;
        let question = if can_be_left_out { "?" } else { "" };
        let kind = kind.map_or_else(String::new, |kind| format!(": {kind}"));
        members.push(format!("{name}{question}{kind};"));
    }
    let default = if is_optional { " = {}" } else { "" };
    Some(format!("{{ {} }}: {{ {} }}{default}", pattern.join(", "), members.join(" ")))
}
