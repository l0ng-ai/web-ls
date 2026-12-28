//! What TypeScript knows about a value from the code around it, and would no longer know in a function of its own.

use rustc_hash::FxHashSet;
use tsrs_ast::{self as ast, Kind, Node, SourceFile, SymbolFlags};
use tsrs_checker::{Checker, TypeFlags};
use tsrs_core::P;

use crate::inline_variable::value_symbol;
use crate::{end_of, start_of, text_of, walk};

/// Whether the node is a name, or a member of one: what a condition can narrow.
fn is_narrowable(node: P<Node>) -> bool {
    let mut node = node;
    while node.kind() == Kind::PropertyAccessExpression {
        let Some(object) = node.expression() else {
            return false;
        };
        node = object;
    }
    matches!(node.kind(), Kind::Identifier | Kind::ThisKeyword | Kind::MetaProperty)
}

/// Whether the type at the node is not the one its declaration has.
fn is_narrowed(checker: &mut Checker, node: P<Node>) -> bool {
    let symbol = if node.kind() == Kind::PropertyAccessExpression {
        node.name().and_then(|name| checker.get_symbol_at_location_exported(name))
    } else {
        value_symbol(checker, node)
    };
    let kind = checker.get_type_at_location(node);
    match symbol {
        Some(symbol) => checker.get_type_of_symbol_exported(symbol) != kind,
        // Found through an index signature, which cannot be compared here.
        None => {
            node.kind() == Kind::PropertyAccessExpression
                && !kind.flags().intersects(TypeFlags::Any)
        }
    }
}

/// How the expression decides which code runs next.
#[derive(Clone, Copy, PartialEq)]
enum Condition {
    None,
    /// Its own value does.
    Whole,
    /// It is compared, called or accessed first.
    Part,
}

fn condition(expression: P<Node>) -> Condition {
    let mut result = Condition::Whole;
    let mut node = expression;
    while let Some(parent) = node.parent() {
        match parent.kind() {
            Kind::ParenthesizedExpression | Kind::PrefixUnaryExpression => {}
            Kind::PropertyAccessExpression
            | Kind::ElementAccessExpression
            | Kind::CallExpression
            | Kind::NonNullExpression
            | Kind::TypeOfExpression => result = Condition::Part,
            Kind::BinaryExpression => {
                let binary = parent.as_binary_expression();
                let is_logical = matches!(
                    binary.operator_token.kind(),
                    Kind::AmpersandAmpersandToken | Kind::BarBarToken | Kind::QuestionQuestionToken
                );
                if is_logical && binary.left == node {
                    return result;
                }
                if !is_logical {
                    result = Condition::Part;
                }
            }
            Kind::ConditionalExpression => {
                let is_condition = parent.as_conditional_expression().condition == node;
                return if is_condition { result } else { Condition::None };
            }
            Kind::IfStatement
            | Kind::WhileStatement
            | Kind::DoStatement
            | Kind::SwitchStatement => {
                return if parent.expression() == Some(node) { result } else { Condition::None };
            }
            Kind::ForStatement => return result,
            _ => return Condition::None,
        }
        node = parent;
    }
    Condition::None
}

/// Whether code after the expression relies on what it says about a name or member. With `keeps_names`, conditions
/// on names are fine: TypeScript follows those through a constant.
pub fn narrows_later(
    checker: &mut Checker,
    file: P<SourceFile>,
    expression: P<Node>,
    keeps_names: bool,
) -> bool {
    let condition = condition(expression);
    if condition == Condition::None {
        return false;
    }
    let keeps_names = keeps_names && condition == Condition::Whole;
    let mut mentioned: FxHashSet<&str> = FxHashSet::default();
    let mut names: FxHashSet<&str> = FxHashSet::default();
    walk(expression, &mut |node| {
        let is_name = node.kind() == Kind::Identifier;
        if is_name && keeps_names {
            names.insert(text_of(node, file));
        } else if is_narrowable(node) {
            mentioned.insert(text_of(node, file));
        }
    });
    let scope = ast::get_containing_function(expression).unwrap_or_else(|| file.as_node());
    if keeps_names {
        // Not for one that is assigned to after its declaration.
        walk(scope, &mut |node| {
            let is_declared = node.parent().is_some_and(|parent| {
                matches!(parent.kind(), Kind::VariableDeclaration | Kind::Parameter)
            });
            if node.kind() == Kind::Identifier && !is_declared && ast::is_write_access(node) {
                names.remove(text_of(node, file)).then(|| mentioned.insert(text_of(node, file)));
            }
        });
    }
    let end = end_of(expression);
    let mut found = false;
    walk(scope, &mut |node| {
        found = found
            || is_narrowable(node)
                && start_of(node, file) >= end
                && mentioned.contains(text_of(node, file))
                && is_narrowed(checker, node);
    });
    found
}

/// Whether the node names a variable of the module, which a new function would use directly.
fn is_module_variable(checker: &mut Checker, node: P<Node>) -> bool {
    node.kind() == Kind::Identifier
        && value_symbol(checker, node).is_some_and(|symbol| {
            symbol.flags().intersects(SymbolFlags::Variable)
                && symbol
                    .declarations()
                    .first()
                    .is_some_and(|&d| ast::get_containing_function(d).is_none())
        })
}

/// Whether the code reads something whose type is known better from a condition before the code. The variables that
/// become parameters keep what is known.
pub fn uses_narrowed_member(checker: &mut Checker, file: P<SourceFile>, nodes: &[P<Node>]) -> bool {
    let mut seen: FxHashSet<&str> = FxHashSet::default();
    let mut found = false;
    for &node in nodes {
        walk(node, &mut |node| {
            // Only the first: a condition in the code itself can narrow the others.
            found = found
                || (node.kind() == Kind::PropertyAccessExpression && is_narrowable(node)
                    || is_module_variable(checker, node))
                    && !ast::is_write_access(node)
                    && seen.insert(text_of(node, file))
                    && is_narrowed(checker, node);
        });
    }
    found
}

/// Whether a condition between the expression and `anchor`, as in `a.b && f(a.b)`, decides what its type is.
pub fn is_narrowed_inside(checker: &mut Checker, expression: P<Node>, anchor: P<Node>) -> bool {
    let mut node = expression;
    let mut is_guarded = false;
    while node != anchor {
        let Some(parent) = node.parent() else {
            break;
        };
        is_guarded |= match parent.kind() {
            Kind::BinaryExpression => {
                let binary = parent.as_binary_expression();
                binary.right.get() == node
                    && matches!(
                        binary.operator_token.kind(),
                        Kind::AmpersandAmpersandToken
                            | Kind::BarBarToken
                            | Kind::QuestionQuestionToken
                    )
            }
            Kind::ConditionalExpression => parent.as_conditional_expression().condition != node,
            _ => false,
        };
        node = parent;
    }
    let mut found = false;
    if is_guarded {
        walk(expression, &mut |node| {
            found = found || is_narrowable(node) && is_narrowed(checker, node);
        });
    }
    found
}

/// Whether the call has type arguments that TypeScript infers.
fn infers(checker: &mut Checker, call: P<Node>) -> bool {
    if !matches!(call.kind(), Kind::CallExpression | Kind::NewExpression)
        || !call.type_arguments().is_empty()
    {
        return false;
    }
    let declaration = checker.get_resolved_signature_exported(call).declaration();
    declaration.is_some_and(|declaration| {
        let owner = if declaration.kind() == Kind::Constructor {
            declaration.parent().unwrap_or(declaration)
        } else {
            declaration
        };
        (ast::is_function_like(owner) || ast::is_class_like(owner))
            && !owner.type_parameters().is_empty()
    })
}

/// Whether the type of the expression comes from the call it is an argument of, as in `pipe(map((x) => x.a))`.
pub fn is_inferred_from_call(checker: &mut Checker, expression: P<Node>) -> bool {
    let mut node = expression;
    let call = loop {
        let Some(parent) = node.parent() else {
            return false;
        };
        match parent.kind() {
            Kind::CallExpression | Kind::NewExpression if parent.expression() != Some(node) => {
                break parent;
            }
            Kind::ParenthesizedExpression
            | Kind::ObjectLiteralExpression
            | Kind::ArrayLiteralExpression
            | Kind::PropertyAssignment
            | Kind::SpreadElement
            | Kind::ConditionalExpression => node = parent,
            _ => return false,
        }
    };
    let mut has_inference = false;
    let mut pending = vec![expression];
    while let Some(node) = pending.pop() {
        // The parameters of a function that is not in a call of its own.
        has_inference |= checker.is_context_sensitive_exported(node) && ast::is_function_like(node)
            || infers(checker, node);
        if !ast::is_function_like(node) {
            node.for_each_child(&mut |child| {
                pending.push(child);
                false
            });
        }
    }
    has_inference && infers(checker, call)
}

/// Whether every type that the text of a type names can be named at `scope`.
pub fn can_name_types(checker: &mut Checker, kind: &str, scope: P<Node>) -> bool {
    const KEYWORDS: [&str; 30] = [
        "any",
        "unknown",
        "never",
        "void",
        "string",
        "number",
        "boolean",
        "object",
        "symbol",
        "bigint",
        "null",
        "undefined",
        "true",
        "false",
        "typeof",
        "keyof",
        "readonly",
        "infer",
        "extends",
        "unique",
        "this",
        "new",
        "import",
        "abstract",
        "asserts",
        "is",
        "in",
        "out",
        "get",
        "set",
    ];
    let is_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    let mut pos = 0;
    while let Some(first) = kind[pos..].chars().next() {
        if matches!(first, '"' | '\'' | '`') {
            pos += kind[pos + 1..].find(first).map_or(kind.len() - pos, |n| n + 2);
            continue;
        }
        if !is_word(first) {
            pos += first.len_utf8();
            continue;
        }
        let length = kind[pos..].find(|c| !is_word(c)).unwrap_or(kind.len() - pos);
        let word = &kind[pos..pos + length];
        // Only in the code generated for a component.
        if word.starts_with("__VLS_") {
            return false;
        }
        let (before, after) = (kind[..pos].trim_end(), kind[pos + length..].trim_start());
        pos += length;
        // Members, parameters and properties.
        let is_other = first.is_ascii_digit()
            || before.ends_with('.') && !before.ends_with("...")
            || before.ends_with("typeof")
            || after.starts_with([':', '('])
            || after.starts_with("?:")
            || KEYWORDS.contains(&word);
        let meaning = SymbolFlags::Type | SymbolFlags::Namespace;
        if !is_other && checker.resolve_name_exported(word, scope, meaning, false).is_none() {
            return false;
        }
    }
    true
}
