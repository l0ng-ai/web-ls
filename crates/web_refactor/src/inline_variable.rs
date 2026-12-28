//! `const a = b.c; f(a)` -> `f(b.c)`

use rustc_hash::FxHashMap;
use tsrs_ast::{self as ast, Kind, Node, Symbol, SymbolFlags};
use tsrs_checker::Checker;
use tsrs_core::{P, TextRange};
use tsrs_lsproto::CodeActionKind;

use crate::{
    Edit, Refactoring, Selection, end_of, is_in_statement_list, removal_range, start_of, text_of,
    walk,
};

pub fn inline_variable(selection: &Selection) -> Option<Refactoring> {
    let file = selection.file;
    let token = tsrs_astnav::get_touching_property_name(file, selection.start);
    if token.kind() != Kind::Identifier || selection.end > end_of(token) {
        return None;
    }
    let program = selection.ls.get_program();
    let mut checker = program.get_type_checker_for_file(selection.ctx, file);
    let symbol = value_symbol(&mut checker, token)?;
    let &[declaration] = symbol.declarations() else {
        return None;
    };
    if declaration.kind() != Kind::VariableDeclaration
        || ast::get_source_file_of_node(declaration) != Some(file)
    {
        return None;
    }
    let name = declaration.name()?;
    let initializer = declaration.initializer()?;
    let list = declaration.parent()?;
    let statement = list.parent()?;
    if name.kind() != Kind::Identifier
        || statement.kind() != Kind::VariableStatement
        || list.as_variable_declaration_list().declarations.nodes().len() != 1
        || statement.as_variable_statement().modifiers().is_some()
        || !is_in_statement_list(statement)
    {
        return None;
    }

    // The names the initializer uses must mean the same wherever it is copied to.
    let mut captured: FxHashMap<&'static str, P<Symbol>> = FxHashMap::default();
    let mut captures_self = false;
    walk(initializer, &mut |node| {
        if node.kind() == Kind::Identifier
            && let Some(used) = value_symbol(&mut checker, node)
        {
            captures_self |= used == symbol;
            captured.insert(node.text(), used);
        }
    });
    if captures_self {
        return None;
    }

    let mut references = Vec::new();
    let mut possible = true;
    walk(file.as_node(), &mut |node| {
        if node.kind() != Kind::Identifier || node == name {
            return;
        }
        let text = node.text();
        // `export { name }`
        possible &= text != name.text() || exported_name(node).is_none();
        if text == name.text() && value_symbol(&mut checker, node) == Some(symbol) {
            references.push(node);
        } else if let Some(&captured) = captured.get(text)
            && let Some(other) = value_symbol(&mut checker, node)
        {
            if other == captured {
                // `const a = x; x = 2; f(a)`
                possible &= !ast::is_write_access(node);
            } else if ast::is_declaration_name(node) && !is_property(other) {
                // The copy could end up where this name hides the captured one.
                possible = false;
            }
        }
    });
    if !possible || references.is_empty() {
        return None;
    }

    // `if (a) f(a)` narrows `a`; TypeScript does the same only for expressions that are references.
    let is_reference = matches!(
        initializer.kind(),
        Kind::Identifier | Kind::ThisKeyword | Kind::PropertyAccessExpression
    );
    if !is_reference {
        let declared = checker.get_type_of_symbol_exported(symbol);
        for &reference in &references {
            if !ast::is_part_of_type_query(reference)
                && checker.get_type_at_location(reference) != declared
            {
                return None;
            }
            // `if (a.b) f(a.b)` narrows `a.b` through `a`.
            let mut node = reference;
            while references.len() > 1
                && let Some(access) = node.parent().filter(|parent| {
                    parent.kind() == Kind::PropertyAccessExpression
                        && parent.expression() == Some(node)
                })
            {
                let property = checker.get_symbol_at_location_exported(access.name()?);
                if property.is_some_and(|property| {
                    checker.get_type_of_symbol_exported(property)
                        != checker.get_type_at_location(access)
                }) {
                    return None;
                }
                node = access;
            }
        }
    }

    let effects = has_effects(initializer);
    let home = ast::get_containing_function(name);
    for &reference in &references {
        let parent = reference.parent()?;
        if ast::is_write_access(reference)
            || ast::is_part_of_type_query(reference)
            || matches!(
                parent.kind(),
                Kind::ExportSpecifier
                    | Kind::ExportAssignment
                    | Kind::JsxOpeningElement
                    | Kind::JsxClosingElement
                    | Kind::JsxSelfClosingElement
            )
        {
            return None;
        }
        // A copy with effects must still run once and at the same time: right after the declaration.
        if effects
            && (references.len() > 1
                || ast::get_containing_function(reference) != home
                || !is_in_next_statement(statement, reference))
        {
            return None;
        }
        // `this`, `arguments` and `await` belong to the function around them.
        if ast::get_containing_function(reference) != home && depends_on_function(initializer) {
            return None;
        }
    }

    let value = text_of(initializer, file);
    let mut edits = vec![Edit { range: removal_range(statement, file), text: String::new() }];
    edits.extend(references.iter().map(|&reference| {
        let text = if needs_parentheses(initializer, reference) {
            format!("({value})")
        } else {
            value.to_string()
        };
        let is_shorthand =
            reference.parent().is_some_and(|p| p.kind() == Kind::ShorthandPropertyAssignment);
        Edit {
            range: TextRange::new(start_of(reference, file), end_of(reference)),
            text: if is_shorthand { format!("{}: {text}", name.text()) } else { text },
        }
    }));
    Some(Refactoring::new(
        format!("Inline variable '{}'", name.text()),
        CodeActionKind::REFACTOR_INLINE,
        edits,
    ))
}

/// The name that `export { variable as name }` gives the variable, for the identifier `variable`.
pub fn exported_name(variable: P<Node>) -> Option<&'static str> {
    let specifier = variable.parent().filter(|parent| parent.kind() == Kind::ExportSpecifier)?;
    let list = ast::find_ancestor(specifier, |node| node.kind() == Kind::ExportDeclaration)?;
    let name = specifier.name()?;
    (specifier.property_name().unwrap_or(name) == variable
        && list.as_export_declaration().module_specifier.is_none())
    .then(|| name.text())
}

/// The symbol an identifier refers to; for `{ a }` that is the variable, not the property.
pub fn value_symbol(checker: &mut Checker, node: P<Node>) -> Option<P<Symbol>> {
    let parent = node.parent()?;
    if parent.kind() == Kind::ShorthandPropertyAssignment {
        return checker.get_shorthand_assignment_value_symbol(Some(parent));
    }
    checker.get_symbol_at_location_exported(node)
}

fn is_property(symbol: P<Symbol>) -> bool {
    symbol.flags().intersects(
        SymbolFlags::Property
            | SymbolFlags::Method
            | SymbolFlags::GetAccessor
            | SymbolFlags::SetAccessor
            | SymbolFlags::EnumMember,
    )
}

/// Whether evaluating the expression twice, or later, could make a difference. Reading a property counts as pure.
pub fn has_effects(expression: P<Node>) -> bool {
    let mut found = false;
    let mut stack = vec![expression];
    while let Some(node) = stack.pop() {
        match node.kind() {
            Kind::CallExpression
            | Kind::NewExpression
            | Kind::TaggedTemplateExpression
            | Kind::AwaitExpression
            | Kind::YieldExpression
            | Kind::DeleteExpression
            | Kind::PostfixUnaryExpression
            // Each evaluation makes another object.
            | Kind::ObjectLiteralExpression
            | Kind::ArrayLiteralExpression
            | Kind::RegularExpressionLiteral
            | Kind::ArrowFunction
            | Kind::FunctionExpression
            | Kind::ClassExpression
            | Kind::JsxElement
            | Kind::JsxSelfClosingElement
            | Kind::JsxFragment => {
                found = true;
                break;
            }
            Kind::PrefixUnaryExpression | Kind::BinaryExpression => {
                let mut assigns = false;
                node.for_each_child(&mut |child| {
                    assigns |= ast::is_assignment_target(child);
                    false
                });
                if assigns {
                    found = true;
                    break;
                }
            }
            _ => {}
        }
        node.for_each_child(&mut |child| {
            stack.push(child);
            false
        });
    }
    found
}

pub fn depends_on_function(expression: P<Node>) -> bool {
    let mut found = false;
    walk(expression, &mut |node| {
        found |= matches!(
            node.kind(),
            Kind::ThisKeyword | Kind::SuperKeyword | Kind::AwaitExpression | Kind::YieldExpression
        ) || node.kind() == Kind::Identifier && node.text() == "arguments";
    });
    found
}

/// Whether `reference` is evaluated once, in the statement after `statement`.
fn is_in_next_statement(statement: P<Node>, reference: P<Node>) -> bool {
    let Some(next) = ast::find_ancestor(reference, |node| node.parent() == statement.parent())
    else {
        return false;
    };
    let mut siblings = Vec::new();
    if let Some(parent) = statement.parent() {
        parent.for_each_child(&mut |child| {
            siblings.push(child);
            false
        });
    }
    let follows = siblings.windows(2).any(|pair| pair[0] == statement && pair[1] == next);
    let is_simple = matches!(
        next.kind(),
        Kind::ExpressionStatement
            | Kind::ReturnStatement
            | Kind::VariableStatement
            | Kind::ThrowStatement
    );
    // Nothing before it in the statement may have effects of its own, or be skipped.
    let evaluated_first = {
        let mut node = reference;
        let mut first = true;
        while node != next {
            let Some(parent) = node.parent() else {
                return false;
            };
            first &= match parent.kind() {
                Kind::BinaryExpression => {
                    let binary = parent.as_binary_expression();
                    binary.left == node || !has_effects(binary.left)
                }
                Kind::ConditionalExpression => parent.as_conditional_expression().condition == node,
                Kind::CallExpression | Kind::NewExpression => {
                    parent.expression().is_none_or(|callee| callee == node || !has_effects(callee))
                        && parent
                            .arguments()
                            .iter()
                            .take_while(|&&argument| argument != node)
                            .all(|&argument| !has_effects(argument))
                }
                Kind::ReturnStatement
                | Kind::ExpressionStatement
                | Kind::ThrowStatement
                | Kind::AwaitExpression
                | Kind::ParenthesizedExpression
                | Kind::PropertyAccessExpression
                | Kind::AsExpression
                | Kind::SatisfiesExpression
                | Kind::NonNullExpression
                | Kind::SpreadElement
                | Kind::VariableDeclaration
                | Kind::VariableStatement => true,
                Kind::VariableDeclarationList => {
                    parent.as_variable_declaration_list().declarations.nodes().first()
                        == Some(&node)
                }
                _ => false,
            };
            node = parent;
        }
        first
    };
    // `a && f(x)`: the right side may not run.
    let conditional = ast::find_ancestor(reference, |node| {
        node == next
            || node.parent().is_some_and(|parent| {
                parent.kind() == Kind::BinaryExpression
                    && parent.as_binary_expression().right.get() == node
                    && matches!(
                        parent.as_binary_expression().operator_token.kind(),
                        Kind::AmpersandAmpersandToken
                            | Kind::BarBarToken
                            | Kind::QuestionQuestionToken
                    )
            })
    });
    follows && is_simple && evaluated_first && conditional == Some(next)
}

fn needs_parentheses(initializer: P<Node>, reference: P<Node>) -> bool {
    let is_primary = matches!(
        initializer.kind(),
        Kind::Identifier
            | Kind::StringLiteral
            | Kind::NoSubstitutionTemplateLiteral
            | Kind::TemplateExpression
            | Kind::BigIntLiteral
            | Kind::TrueKeyword
            | Kind::FalseKeyword
            | Kind::NullKeyword
            | Kind::ThisKeyword
            | Kind::ArrayLiteralExpression
            | Kind::ParenthesizedExpression
            | Kind::PropertyAccessExpression
            | Kind::ElementAccessExpression
            | Kind::CallExpression
    );
    let Some(parent) = reference.parent() else {
        return true;
    };
    // `a?.b` in `(a?.b).c` would extend the chain, and `new (f())()` is not `new f()()`.
    if is_primary {
        let in_chain = initializer.flags().intersects(ast::NodeFlags::OptionalChain)
            && matches!(
                parent.kind(),
                Kind::PropertyAccessExpression
                    | Kind::ElementAccessExpression
                    | Kind::CallExpression
                    | Kind::NonNullExpression
            )
            && parent.expression() == Some(reference);
        let constructed = parent.kind() == Kind::NewExpression
            && parent.expression() == Some(reference)
            && initializer.kind() != Kind::Identifier;
        return in_chain || constructed;
    }
    let stands_alone = match parent.kind() {
        Kind::VariableDeclaration
        | Kind::ReturnStatement
        | Kind::PropertyAssignment
        | Kind::ShorthandPropertyAssignment
        | Kind::ArrayLiteralExpression
        | Kind::JsxExpression
        | Kind::ParenthesizedExpression
        | Kind::TemplateSpan
        | Kind::IfStatement
        | Kind::ThrowStatement => true,
        Kind::CallExpression | Kind::NewExpression => parent.expression() != Some(reference),
        Kind::ElementAccessExpression => {
            parent.as_element_access_expression().argument_expression == reference
        }
        _ => false,
    };
    // `a = (b, c)`: a comma would separate arguments.
    let is_comma = initializer.kind() == Kind::BinaryExpression
        && initializer.as_binary_expression().operator_token.kind() == Kind::CommaToken;
    !stands_alone || is_comma
}
