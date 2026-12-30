//! What a problem in the value of an Angular binding is about. Angular's options turn off the check of the value of an
//! input, or the type of `$event`, and nothing else in the binding.

use std::ops::Range;

use tsrs_ast::{Kind, Node};
use tsrs_core::{P, ScriptKind};

use crate::with_syntax_tree;

/// What kind of problem the checker found.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// A value does not have the type that is asked of it. It is at the value, or at what it is assigned to.
    Value,
    ArgumentCount,
    Other,
}

/// Whether a problem with a value at `range` in `[input]="value"` is that the input does not take it.
///
/// It can be at the value itself or at a part of it, such as a property of an object. The arguments of a call in it are
/// no such parts. Without `with_parts` those of objects and arrays are not, either.
pub fn is_for_input(value: &str, range: Range<usize>, with_parts: bool) -> bool {
    !is_before_pipe(value, &range)
        && with_input_path(value, range, |path| {
            path.windows(2).all(|pair| {
                let (parent, child) = (pair[0], pair[1]);
                match parent.kind() {
                    Kind::ConditionalExpression => {
                        parent.as_conditional_expression().condition != child
                    }
                    Kind::BinaryExpression => matches!(
                        parent.as_binary_expression().operator_token.kind(),
                        Kind::BarBarToken
                            | Kind::QuestionQuestionToken
                            | Kind::AmpersandAmpersandToken
                    ),
                    Kind::SourceFile
                    | Kind::ExpressionStatement
                    | Kind::ParenthesizedExpression
                    | Kind::NonNullExpression => true,
                    Kind::ObjectLiteralExpression
                    | Kind::PropertyAssignment
                    | Kind::ArrayLiteralExpression
                    | Kind::SpreadElement
                    | Kind::ArrowFunction => with_parts,
                    _ => false,
                }
            })
        })
}

/// Whether a problem with a value at `range` in `[input]="value"` is about what a pipe takes or returns.
pub fn is_of_pipe(value: &str, range: Range<usize>) -> bool {
    is_before_pipe(value, &range)
        || with_input_path(value, range, |path| {
            path.iter().any(|node| {
                node.kind() == Kind::BinaryExpression
                    && node.as_binary_expression().operator_token.kind() == Kind::BarToken
            })
        })
}

/// Whether `range` is what a pipe takes. That can be all of `a || b`, unlike for the operator.
fn is_before_pipe(value: &str, range: &Range<usize>) -> bool {
    let rest = value[range.end..].trim_start();
    rest.starts_with('|') && !rest.starts_with("||")
}

/// Whether a problem at `range` in `(output)="handler"` would not be there if `$event` had the type `any`.
pub fn is_of_event(handler: &str, range: Range<usize>, problem: Problem) -> bool {
    with_path(handler, range, |path| {
        let node = path[path.len() - 1];
        let parent = path.len().checked_sub(2).map(|i| path[i]);
        // An argument for a method of `$event`.
        let is_argument = path.windows(2).any(|pair| {
            pair[0].kind() == Kind::CallExpression
                && pair[0].arguments().iter().any(|&argument| argument == pair[1])
                && pair[0].expression().is_some_and(is_any)
        });
        if is_argument {
            return true;
        }
        let is_member = parent.filter(|parent| parent.kind() == Kind::PropertyAccessExpression);
        let is_member = is_member.and_then(|parent| parent.expression()).is_some_and(is_any);
        match problem {
            Problem::ArgumentCount => {
                is_member
                    || node.kind() == Kind::CallExpression && node.expression().is_some_and(is_any)
            }
            Problem::Value => {
                // At the name of a function whose overloads all fail.
                let call = path.iter().rev().find(|node| node.kind() == Kind::CallExpression);
                let is_callee = |call: P<Node>| {
                    call.expression().is_some_and(|callee| callee == node || parent == Some(callee))
                };
                if let Some(&call) = call
                    && is_callee(call)
                {
                    return call.arguments().iter().any(|&argument| is_any(argument));
                }
                let value = path.iter().rev().take(3).find_map(|&node| assigned(node));
                is_any(node) || value.is_some_and(is_any)
            }
            Problem::Other => {
                let operands = (node.kind() == Kind::BinaryExpression).then(|| {
                    let binary = node.as_binary_expression();
                    is_any(binary.left) || is_any(binary.right.get())
                });
                let index = (node.kind() == Kind::ElementAccessExpression)
                    .then(|| node.as_element_access_expression().argument_expression);
                is_member
                    || is_any(node)
                    || operands.unwrap_or_default()
                    || index.is_some_and(is_any)
            }
        }
    })
}

/// Writes `value | pipe:argument` as `value | pipe|argument`, which TypeScript can parse, with every offset as it was.
fn without_pipe_arguments(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut text = value.to_owned();
    // For each bracket around the position, the number of open `?` after a pipe.
    let mut pipes = vec![None];
    let mut pos = 0;
    while pos < bytes.len() {
        let next = bytes.get(pos + 1);
        let conditions = pipes.last_mut().and_then(Option::as_mut);
        match (bytes[pos], conditions) {
            (quote @ (b'"' | b'\'' | b'`'), _) => {
                pos += memchr::memchr(quote, &bytes[pos + 1..]).map_or(0, |length| length + 1);
            }
            (b'(' | b'[' | b'{', _) => pipes.push(None),
            (b')' | b']' | b'}', _) => {
                pipes.pop();
            }
            (b'|', _) if next == Some(&b'|') => pos += 1,
            (b'?', _) if matches!(next, Some(b'?' | b'.')) => pos += 1,
            (b'|', None) => {
                pipes.pop();
                pipes.push(Some(0));
            }
            (b',', Some(_)) => {
                pipes.pop();
                pipes.push(None);
            }
            (b'?', Some(conditions)) => *conditions += 1,
            (b':', Some(0)) => text.replace_range(pos..=pos, "|"),
            (b':', Some(conditions)) => *conditions -= 1,
            _ => {}
        }
        pos += 1;
    }
    text
}

/// What an assignment or a property of an object assigns.
fn assigned(node: P<Node>) -> Option<P<Node>> {
    match node.kind() {
        Kind::PropertyAssignment => node.initializer(),
        Kind::BinaryExpression => {
            let binary = node.as_binary_expression();
            (binary.operator_token.kind() == Kind::EqualsToken).then(|| binary.right.get())
        }
        _ => None,
    }
}

/// Whether an expression has the type `any` if `$event` has it. An object with `$event` in it has not.
fn is_any(node: P<Node>) -> bool {
    match node.kind() {
        Kind::Identifier => node.text() == "$event",
        Kind::PropertyAccessExpression
        | Kind::ElementAccessExpression
        | Kind::CallExpression
        | Kind::ParenthesizedExpression
        | Kind::NonNullExpression => node.expression().is_some_and(is_any),
        Kind::ConditionalExpression => {
            let conditional = node.as_conditional_expression();
            is_any(conditional.when_true) || is_any(conditional.when_false)
        }
        Kind::BinaryExpression => {
            let binary = node.as_binary_expression();
            let right = is_any(binary.right.get());
            match binary.operator_token.kind() {
                Kind::EqualsToken | Kind::CommaToken => right,
                Kind::PlusToken
                | Kind::BarBarToken
                | Kind::QuestionQuestionToken
                | Kind::AmpersandAmpersandToken => right || is_any(binary.left),
                _ => false,
            }
        }
        _ => false,
    }
}

fn with_input_path(
    value: &str,
    range: Range<usize>,
    action: impl FnOnce(&[P<Node>]) -> bool,
) -> bool {
    // In parentheses `{ a: 1 }` is no block.
    let range = range.start + 1..range.end + 1;
    with_path(&format!("({})", without_pipe_arguments(value)), range, action)
}

/// Calls `action` with the nodes around `range`, from the file to the innermost one.
fn with_path(text: &str, range: Range<usize>, action: impl FnOnce(&[P<Node>]) -> bool) -> bool {
    with_syntax_tree("/binding", text, ".ts", ScriptKind::TS, |file| {
        let mut path = Vec::new();
        let mut next = file.statements().nodes().iter().copied().find(|&node| has(node, &range));
        while let Some(node) = next {
            path.push(node);
            next = None;
            node.for_each_child(&mut |child| {
                if has(child, &range) {
                    next = Some(child);
                }
                next.is_some()
            });
        }
        !path.is_empty() && action(&path)
    })
}

fn has(node: P<Node>, range: &Range<usize>) -> bool {
    let offset =
        |position: tsrs_core::TextPos| position.source_offset().unwrap_or_default() as usize;
    offset(node.pos()) <= range.start && range.end <= offset(node.end())
}
