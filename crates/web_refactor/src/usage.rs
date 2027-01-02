//! Types for parameters without one, from how the program uses them.
//!
//! TypeScript's fix also makes up object and function types from the members a parameter is used with. Here such a use
//! says nothing: a parameter that only has those is left as it is.

use std::fmt::Write as _;

use tsrs_ast::{self as ast, Kind, Node, SourceFile};
use tsrs_checker::{Checker, ContextFlags, ObjectFlags, Type, TypeFlags, UnionReduction};
use tsrs_core::P;

use crate::extract_function::{mentions_type_parameter, printed};
use crate::quick_fixes::{Fix, Problem};
use crate::signature::reference_nodes;
use crate::{
    Edit, end_of, indentation_at, is_script_with_types, line_start, new_line_of, start_of,
};

/// A parameter with its type, and whether a call leaves it out.
type Annotation = (P<Node>, String, bool);

impl Problem<'_> {
    /// Annotates the parameters of the function that have no type.
    pub fn infer_parameter_types(&self) -> Option<Fix> {
        let selection = self.selection;
        let file = selection.file;
        let token = tsrs_astnav::get_token_at_position(file, self.start);
        let parameter = token.parent().filter(|parent| parent.kind() == Kind::Parameter)?;
        parameter.name().filter(|name| name.kind() == Kind::Identifier)?;
        let function = parameter.parent()?;
        let uses_of = |name: Option<P<Node>>| -> Vec<P<Node>> {
            name.filter(|name| matches!(name.kind(), Kind::Identifier | Kind::ConstructorKeyword))
                .map_or_else(Vec::new, |name| {
                    reference_nodes(selection, name).into_iter().flatten().collect()
                })
        };
        let is_setter = function.kind() == Kind::SetAccessor;
        if is_setter && function.name()?.kind() != Kind::Identifier {
            return None;
        }
        let calls = uses_of(match function.kind() {
            Kind::Constructor => {
                tsrs_astnav::find_child_of_kind(function, Kind::ConstructorKeyword, file)
            }
            Kind::ArrowFunction | Kind::FunctionExpression => function
                .parent()
                .filter(|parent| {
                    matches!(parent.kind(), Kind::VariableDeclaration | Kind::PropertyDeclaration)
                })
                .and_then(|variable| variable.name())
                .filter(|name| name.kind() == Kind::Identifier)
                .or_else(|| function.name()),
            _ => function.name(),
        });
        let parameters = function.parameters();
        // One with a type may come from a comment, without a place in the text.
        let uses = parameters
            .iter()
            .map(|parameter| uses_of(parameter.name().filter(|_| parameter.type_node().is_none())));
        let uses: Vec<_> = uses.collect();
        let infer = |checker: &mut Checker| -> Option<Vec<Annotation>> {
            let calls = if is_setter {
                let values = calls.iter().filter_map(|&name| assigned_value(name));
                values.map(|value| vec![checker.get_type_at_location(value)]).collect()
            } else {
                arguments(checker, &calls)?
            };
            let has_this = ast::is_this_parameter(parameters[0]);
            let mut annotations = Vec::new();
            for (index, (&parameter, uses)) in parameters.iter().zip(&uses).enumerate() {
                if parameter.type_node().is_some() || parameter.initializer().is_some() {
                    continue;
                }
                // A pattern has no name for a comment.
                if !is_script_with_types(file)
                    && parameter.name().is_some_and(|name| name.kind() != Kind::Identifier)
                {
                    continue;
                }
                // What it is called with would be part of its type.
                let is_callee = |&node: &P<Node>| {
                    node.parent().is_some_and(|call| {
                        call.kind() == Kind::CallExpression && call.expression() == Some(node)
                    })
                };
                if uses.iter().any(is_callee) {
                    continue;
                }
                let is_rest = parameter.as_parameter_declaration().dot_dot_dot_token().is_some();
                // `this` is a parameter without an argument.
                let index = index - usize::from(has_this && index > 0);
                let mut types = Vec::new();
                let mut is_optional = false;
                for arguments in &calls {
                    match arguments.get(index..) {
                        Some(rest) if is_rest => types.extend_from_slice(rest),
                        Some(&[argument, ..]) => types.push(argument),
                        _ => {
                            is_optional = true;
                            types.push(checker.get_undefined_type());
                        }
                    }
                }
                let needed: Vec<_> = if is_rest {
                    Vec::new()
                } else {
                    uses.iter().filter_map(|&node| type_of_use(checker, node)).collect()
                };
                // `"a"` stays one where a use takes only some strings.
                for kind in &mut types {
                    if !needed.iter().any(|&need| {
                        !need.flags().intersects(TypeFlags::Any | TypeFlags::Unknown)
                            && checker.is_type_assignable_to_exported(*kind, need)
                    }) {
                        *kind = checker.get_base_type_of_literal_type(*kind);
                    }
                }
                let passed = types.clone();
                types.extend(needed);
                if let Some(kind) = combined(checker, types)
                    && passed.iter().all(|&own| checker.is_type_assignable_to_exported(own, kind))
                    && let Some(kind) = printed(selection, checker, kind, function)
                    // No import has such a path.
                    && !kind.contains("/node_modules/")
                    // It would end the comment in JavaScript.
                    && (is_script_with_types(file) || !kind.contains("*/"))
                {
                    let kind = match is_rest {
                        true if kind.contains(' ') => format!("({kind})[]"),
                        true => format!("{kind}[]"),
                        false => kind,
                    };
                    annotations.push((parameter, kind, is_optional && !is_rest));
                }
            }
            Some(annotations)
        };
        // Questions about a file that the checker of its errors did not check yet would add errors to it.
        let is_elsewhere = |&name: &P<Node>| {
            (is_setter || call_of(name).is_some())
                && ast::get_source_file_of_node(name).is_none_or(|other| other != file)
        };
        let types = if calls.iter().any(is_elsewhere) {
            let program = selection.ls.get_program();
            infer(&mut program.get_type_checker_for_file(selection.ctx, file))?
        } else {
            infer(&mut *selection.checker_of_types()?)?
        };
        if !types.iter().any(|&(annotated, ..)| annotated == parameter) {
            return None;
        }
        let title = if is_setter {
            format!("Infer type of '{}' from usage", function.name()?.text())
        } else {
            "Infer parameter types from usage".to_string()
        };
        let is_value = matches!(function.kind(), Kind::ArrowFunction | Kind::FunctionExpression);
        let mut edits = Vec::new();
        if !is_script_with_types(file) && !is_value {
            return Some((title, vec![documented(function, file, &types)?]));
        }
        let needs_parentheses = function.kind() == Kind::ArrowFunction
            && tsrs_astnav::find_child_of_kind(function, Kind::OpenParenToken, file).is_none();
        let (open, close) = if needs_parentheses { ("(", ")") } else { ("", "") };
        for (parameter, kind, _) in types {
            let (start, end) = (start_of(parameter, file), end_of(parameter));
            if is_script_with_types(file) {
                if needs_parentheses {
                    edits.push(Edit::insert(start, open));
                }
                edits.push(Edit::insert(end, format!(": {kind}{close}")));
            } else {
                edits.push(Edit::insert(start, format!("{open}/** @type {{{kind}}} */ ")));
                if needs_parentheses {
                    edits.push(Edit::insert(end, close));
                }
            }
        }
        Some((title, edits))
    }
}

/// The `@param` tags of a function in JavaScript, added to its comment if it has one. A tag without a type gets it.
fn documented(function: P<Node>, file: P<SourceFile>, types: &[Annotation]) -> Option<Edit> {
    let text = file.text();
    let start = start_of(function, file);
    let new_line = format!("{}{}", new_line_of(text), indentation_at(text, start));
    let comments = tsrs_scanner::get_token_pos_of_node(function, file, true);
    let above = text[comments as usize..start as usize].trim_end();
    let open = above.rfind("/**").map(|open| comments + open as u32);
    let known = function.jsdoc(Some(file.get())).last().and_then(|comment| comment.as_jsdoc().tags);
    let mut tags = String::new();
    let mut insertions = Vec::new();
    for (parameter, kind, is_optional) in types {
        let name = parameter.name()?.text();
        let tag = known.iter().flat_map(|tags| tags.nodes()).find(|tag| {
            tag.kind() == Kind::JSDocParameterTag && {
                let tag = tag.as_jsdoc_parameter_or_property_tag();
                tag.type_expression.is_none()
                    && tag.name().kind() == Kind::Identifier
                    && tag.name().text() == name
            }
        });
        let (before, after) = if *is_optional { ("[", "]") } else { ("", "") };
        let Some(tag) = tag else {
            let _ = write!(tags, "{new_line} * @param {{{kind}}} {before}{name}{after}");
            continue;
        };
        let known = tag.as_jsdoc_parameter_or_property_tag();
        let place = start_of(known.name(), file);
        if known.is_bracketed {
            let bracket = text[start_of(*tag, file) as usize..place as usize].rfind('[')? as u32;
            insertions.push((start_of(*tag, file) + bracket, format!("{{{kind}}} ")));
        } else {
            insertions.push((place, format!("{{{kind}}} {before}")));
            insertions.push((place + name.len() as u32, after.to_string()));
        }
    }
    let Some(open) = open else {
        return Some(Edit::insert(start, format!("/**{tags}{new_line} */{new_line}")));
    };
    let mut content =
        text[open as usize + 3..comments as usize + above.len()].strip_suffix("*/")?.to_string();
    let close = open + 5 + content.len() as u32;
    insertions.sort_by_key(|&(place, _)| place);
    for (place, written) in insertions.iter().rev() {
        content.insert_str(place.checked_sub(open + 3)? as usize, written);
    }
    if tags.is_empty() {
        return Some(Edit::replace(open, close, format!("/**{content}*/")));
    }
    if line_start(text, close) > open {
        let content = content.trim_end();
        return Some(Edit::replace(open, close, format!("/**{content}{tags}{new_line} */")));
    }
    let content = content.trim();
    let content =
        if content.is_empty() { String::new() } else { format!("{new_line} * {content}") };
    Some(Edit::replace(open, close, format!("/**{content}{tags}{new_line} */")))
}

/// What the setter named here is given.
fn assigned_value(name: P<Node>) -> Option<P<Node>> {
    let target = name.parent()?;
    let assignment = target.parent().filter(|node| ast::is_assignment_expression(*node, true))?;
    let assignment = assignment.as_binary_expression();
    (assignment.left == target).then(|| assignment.right.get())
}

/// The types of the arguments of each call of a function. None if one spreads a list, whose length is not known.
fn arguments(checker: &mut Checker, references: &[P<Node>]) -> Option<Vec<Vec<P<Type>>>> {
    let mut calls = Vec::new();
    for call in references.iter().filter_map(|&reference| call_of(reference)) {
        if call.arguments().iter().any(|argument| argument.kind() == Kind::SpreadElement) {
            return None;
        }
        let arguments = call.arguments().iter();
        calls.push(arguments.map(|&argument| checker.get_type_at_location(argument)).collect());
    }
    Some(calls)
}

/// The call of the function that is named here, as in `a.f()` and `(f)()`.
fn call_of(reference: P<Node>) -> Option<P<Node>> {
    let mut callee = reference;
    if ast::is_right_side_of_property_access(reference) {
        callee = reference.parent()?;
    }
    while let Some(outer) = callee.parent().filter(|outer| {
        matches!(outer.kind(), Kind::ParenthesizedExpression | Kind::NonNullExpression)
    }) {
        callee = outer;
    }
    callee.parent().filter(|call| {
        matches!(call.kind(), Kind::CallExpression | Kind::NewExpression)
            && call.expression() == Some(callee)
    })
}

/// What a place that reads or writes a parameter takes or gives it.
fn type_of_use(checker: &mut Checker, node: P<Node>) -> Option<P<Type>> {
    let parent = node.parent()?;
    match parent.kind() {
        Kind::PostfixUnaryExpression => Some(checker.get_number_type()),
        Kind::PrefixUnaryExpression => match parent.as_prefix_unary_expression().operator {
            Kind::PlusToken => Some(string_or_number(checker)),
            Kind::ExclamationToken => None,
            _ => Some(checker.get_number_type()),
        },
        Kind::BinaryExpression => type_of_operand(checker, node, parent)
            .map(|kind| checker.get_base_type_of_literal_type(kind)),
        Kind::CaseClause => {
            let switch = parent.parent()?.parent()?;
            let kind = checker.get_type_at_location(switch.expression()?);
            Some(checker.get_base_type_of_literal_type(kind))
        }
        Kind::ElementAccessExpression
            if parent.as_element_access_expression().argument_expression == node =>
        {
            Some(string_or_number(checker))
        }
        Kind::PropertyAssignment | Kind::ShorthandPropertyAssignment => None,
        _ if ast::is_expression_node(node) => {
            checker.get_contextual_type_exported(node, ContextFlags::None)
        }
        _ => None,
    }
}

fn type_of_operand(checker: &mut Checker, node: P<Node>, parent: P<Node>) -> Option<P<Type>> {
    let binary = parent.as_binary_expression();
    let is_left = binary.left == node;
    let other = if is_left { binary.right.get() } else { binary.left };
    match binary.operator_token.kind() {
        Kind::EqualsToken
        | Kind::EqualsEqualsToken
        | Kind::EqualsEqualsEqualsToken
        | Kind::ExclamationEqualsEqualsToken
        | Kind::ExclamationEqualsToken
        | Kind::AmpersandAmpersandEqualsToken
        | Kind::QuestionQuestionEqualsToken
        | Kind::BarBarEqualsToken => Some(checker.get_type_at_location(other)),
        Kind::BarBarToken | Kind::QuestionQuestionToken => {
            let is_assigned = parent.parent().is_some_and(|outer| {
                outer.kind() == Kind::VariableDeclaration
                    || ast::is_assignment_expression(outer, true)
            });
            (is_left && is_assigned).then(|| checker.get_type_at_location(other))
        }
        Kind::InKeyword => is_left.then(|| checker.get_string_type()),
        Kind::AmpersandAmpersandToken | Kind::CommaToken | Kind::InstanceOfKeyword => None,
        operator => {
            let kind = checker.get_type_at_location(other);
            let flags = kind.flags();
            let is_sum = matches!(operator, Kind::PlusToken | Kind::PlusEqualsToken);
            let is_order = matches!(
                operator,
                Kind::LessThanToken
                    | Kind::LessThanEqualsToken
                    | Kind::GreaterThanToken
                    | Kind::GreaterThanEqualsToken
            );
            if flags.intersects(TypeFlags::EnumLike)
                || is_order && flags.intersects(TypeFlags::StringLike)
            {
                Some(kind)
            } else if !is_sum || flags.intersects(TypeFlags::NumberLike) {
                Some(checker.get_number_type())
            } else if flags.intersects(TypeFlags::StringLike) {
                Some(checker.get_string_type())
            } else {
                (!flags.intersects(TypeFlags::Any)).then(|| string_or_number(checker))
            }
        }
    }
}

fn string_or_number(checker: &mut Checker) -> P<Type> {
    let types = [checker.get_string_type(), checker.get_number_type()];
    checker.get_union_type(&types)
}

/// One type for all, without those that say less than another. None if none says anything.
fn combined(checker: &mut Checker, mut types: Vec<P<Type>>) -> Option<P<Type>> {
    let (string, number) = (checker.get_string_type(), checker.get_number_type());
    let either = string_or_number(checker);
    let is_primitive = types.iter().any(|&kind| kind == string || kind == number);
    types.retain(|&kind| {
        let says_nothing = TypeFlags::Any | TypeFlags::Never | TypeFlags::Void;
        !kind.flags().intersects(says_nothing)
            && !mentions_type_parameter(kind)
            && (!is_primitive || kind != either)
    });
    let is_literal = |kind: P<Type>| {
        kind.flags().intersects(TypeFlags::Object)
            && kind.object_flags().intersects(ObjectFlags::Anonymous)
    };
    if types.iter().any(|&kind| !kind.flags().intersects(TypeFlags::Nullable) && !is_literal(kind))
    {
        types.retain(|&kind| !is_literal(kind));
    }
    if types.iter().all(|kind| kind.flags().intersects(TypeFlags::Nullable)) {
        return None;
    }
    // TypeScript makes one type of several literals.
    let literals: Vec<_> = types.iter().copied().filter(|&kind| is_literal(kind)).collect();
    if literals.windows(2).any(|pair| {
        !checker.is_type_assignable_to_exported(pair[0], pair[1])
            || !checker.is_type_assignable_to_exported(pair[1], pair[0])
    }) {
        return None;
    }
    let union = checker.get_union_type_ex_exported(&types, UnionReduction::Subtype);
    Some(checker.get_widened_type(union))
}
