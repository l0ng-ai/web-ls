//! Moves statements or an expression to a function or method of their own.

use rustc_hash::FxHashSet;
use tsrs_ast::{self as ast, Kind, Node, Symbol, SymbolFlags};
use tsrs_checker::{Checker, TypeFlags, TypeFormatFlags};
use tsrs_core::collections::OrderedMap;
use tsrs_core::{P, tspath};
use tsrs_lsproto::CodeActionKind;

use crate::extract_variable::{is_extractable, is_inside, selected_expression, unique_name};
use crate::inline_variable::value_symbol;
use crate::narrowing::{
    can_name_types, is_inferred_from_call, narrows_later, uses_narrowed_member,
};
use crate::{
    Edit, Refactoring, Selection, end_of, indentation_at, indentation_unit, is_in_statement_list,
    is_operand, is_script_with_types, is_suppressed, new_line_of, start_of, text_of, walk,
};

/// How a local variable is used by the selection.
#[derive(Default)]
struct Usage {
    /// Its first use in the selection, whose type is the parameter's.
    first: Option<P<Node>>,
    is_written: bool,
    is_declared: bool,
    /// Whether code after the selection uses it.
    is_used_after: bool,
}

pub fn extract_function(selection: &Selection) -> Option<Refactoring> {
    let file = selection.file;
    let expression = selected_expression(selection).filter(|&node| is_extractable(node));
    let nodes = match expression {
        Some(expression) if expression.parent()?.kind() != Kind::ExpressionStatement => {
            vec![expression]
        }
        _ => selected_statements(selection)?,
    };
    let is_expression = expression.is_some_and(|node| nodes == [node]);
    // A function's result has the type `string`, not the literal's.
    let ends_with_throw = nodes.last().is_some_and(|node| node.kind() == Kind::ThrowStatement);
    if ends_with_throw || is_suppressed(file.text(), start_of(nodes[0], file)) {
        return None;
    }
    let is_literal = |node: P<Node>| {
        ast::is_literal_expression(node)
            || node.kind() == Kind::PrefixUnaryExpression
            || matches!(node.kind(), Kind::TrueKeyword | Kind::FalseKeyword)
    };
    let returned = nodes.last().filter(|node| node.kind() == Kind::ReturnStatement);
    let returned = returned.and_then(|statement| statement.expression());
    if is_expression && is_literal(nodes[0]) || returned.is_some_and(is_literal) {
        return None;
    }
    let (first, last) = (nodes[0], *nodes.last()?);
    let in_selection = |node: P<Node>| nodes.iter().any(|&selected| is_inside(node, selected));

    let flow = Flow::of(&nodes)?;
    if is_expression && flow.returns {
        return None;
    }
    // A method if it needs `this`, otherwise a function of the module.
    let member =
        flow.uses_this
            .then(|| {
                ast::find_ancestor(first, |node| node.parent().is_some_and(ast::is_class_like))
                    .filter(|member| {
                        matches!(
                            member.kind(),
                            Kind::MethodDeclaration
                                | Kind::Constructor
                                | Kind::GetAccessor
                                | Kind::SetAccessor
                        )
                    })
            })
            .flatten();
    if flow.uses_this && (member.is_none() || crosses_function(first, member)) {
        return None;
    }
    let outer = ast::find_ancestor(first, |node| {
        node.parent().is_some_and(|parent| parent.kind() == Kind::SourceFile)
    })?;
    let anchor = member.unwrap_or(outer);
    // Only a constructor can assign to some properties.
    if member.is_some_and(|member| member.kind() == Kind::Constructor) && assigns_member(&nodes) {
        return None;
    }

    let mut checker = selection.checker_of_types()?;
    if uses_narrowed_member(&mut checker, file, &nodes)
        || is_expression
            && (narrows_later(&mut checker, file, first, false)
                || is_inferred_from_call(&mut checker, first))
        || ends_early(&mut checker, &nodes)
    {
        return None;
    }
    let mut usages: OrderedMap<P<Symbol>, Usage> = OrderedMap::default();
    let mut possible = true;
    let selection_end = end_of(last);
    walk(outer, &mut |node| {
        if node.kind() != Kind::Identifier {
            return;
        }
        let Some(symbol) = value_symbol(&mut checker, node) else {
            return;
        };
        let Some(&declaration) = symbol.declarations().first() else {
            return;
        };
        let is_local = declaration != outer
            && is_inside(declaration, outer)
            && ast::find_ancestor(declaration, |n| n == outer).is_some()
            && !is_module_level(declaration, outer);
        if !is_local {
            return;
        }
        let inside = in_selection(node);
        // Types and type parameters of the enclosing function do not exist outside it.
        if !symbol.flags().intersects(SymbolFlags::Variable) {
            let is_name = symbol.flags().intersects(
                SymbolFlags::Function | SymbolFlags::Class | SymbolFlags::Type | SymbolFlags::Enum,
            );
            let declared_inside = in_selection(declaration);
            possible &= !(is_name && inside != declared_inside);
            return;
        }
        let usage = usages.entry(symbol).or_default();
        if inside {
            usage.first.get_or_insert(node);
            usage.is_written |= ast::is_write_access(node) && !ast::is_declaration_name(node);
            usage.is_declared |= in_selection(declaration);
        } else if node.pos().source_offset().is_some_and(|pos| pos >= selection_end)
            || is_in_loop_with(node, first)
        {
            usage.is_used_after = true;
        }
    });
    if !possible {
        return None;
    }
    usages.retain(|_, usage| usage.first.is_some());
    // Its value goes in as an argument, but may not exist yet.
    let is_assigned_first = |usage: &Usage| {
        !usage.is_declared
            && usage.first.is_some_and(|node| {
                node.parent().is_some_and(|parent| {
                    parent.kind() == Kind::BinaryExpression
                        && parent.as_binary_expression().left == node
                        && parent.as_binary_expression().operator_token.kind() == Kind::EqualsToken
                })
            })
    };
    if usages.values().any(is_assigned_first) {
        return None;
    }

    let parameters: Vec<P<Symbol>> =
        usages.iter().filter(|(_, usage)| !usage.is_declared).map(|(&symbol, _)| symbol).collect();
    let declared: Vec<P<Symbol>> = usages
        .iter()
        .filter(|(_, usage)| usage.is_declared && usage.is_used_after)
        .map(|(&symbol, _)| symbol)
        .collect();
    let written: Vec<P<Symbol>> = usages
        .iter()
        .filter(|(_, usage)| !usage.is_declared && usage.is_written && usage.is_used_after)
        .map(|(&symbol, _)| symbol)
        .collect();
    // A closure that writes a variable of the function around it needs that variable itself.
    let writes_captured = usages.iter().any(|(&symbol, usage)| {
        !usage.is_declared
            && usage.is_written
            && symbol.declarations().first().is_some_and(|&declaration| {
                ast::get_containing_function(declaration) != ast::get_containing_function(first)
            })
    });
    if writes_captured
        || is_expression && usages.values().any(|usage| usage.is_written)
        || flow.returns && !(declared.is_empty() && written.is_empty())
        || !declared.is_empty() && !written.is_empty()
    {
        return None;
    }

    let has_types = is_script_with_types(file);
    let mut typed = Vec::with_capacity(parameters.len());
    for &symbol in &parameters {
        let usage = &usages[&symbol];
        if !has_types {
            typed.push(symbol.name().to_string());
            continue;
        }
        let kind = if usage.is_written {
            checker.get_type_of_symbol_exported(symbol)
        } else {
            checker.get_type_at_location(usage.first?)
        };
        // A type parameter of the enclosing function cannot be named in the new one.
        if mentions_type_parameter(kind) {
            return None;
        }
        let kind = checker.type_to_string_ex(kind, Some(anchor), printed_flags(), None);
        let is_local =
            type_parameters_around(first, anchor).iter().any(|name| has_word(&kind, name));
        if is_local
            || !can_name_types(&mut checker, &kind, anchor)
            || !can_import_types(selection, &kind)
        {
            return None;
        }
        typed.push(format!("{}: {kind}", symbol.name()));
    }
    drop(checker);

    let name = unique_name(selection, if is_expression { "getValue" } else { "extracted" });
    let text = file.text();
    let (new_line, unit) = (new_line_of(text), indentation_unit(text));
    let (start, end) = (start_of(first, file), end_of(last));
    let outer_indentation = indentation_at(text, start_of(anchor, file));
    let body_indentation = format!("{outer_indentation}{unit}");
    let selected = &text[start as usize..end as usize];
    let mut body = reindent(selected, indentation_at(text, start), &body_indentation, selection);
    if is_expression {
        body = format!("return {body};");
    }
    let results: Vec<&str> = declared.iter().chain(&written).map(|symbol| symbol.name()).collect();
    let result = match results.as_slice() {
        [] => None,
        [one] => Some((*one).to_string()),
        many => Some(format!("{{ {} }}", many.join(", "))),
    };
    if let Some(result) = &result {
        body = format!("{body}{new_line}{body_indentation}return {result};");
    }

    let arguments: Vec<&str> = parameters.iter().map(|symbol| symbol.name()).collect();
    let receiver = if member.is_some() { "this." } else { "" };
    let mut call = format!("{receiver}{name}({})", arguments.join(", "));
    if flow.awaits {
        call = format!("await {call}");
    }
    let is_jsx_child = is_expression
        && first
            .parent()
            .is_some_and(|parent| matches!(parent.kind(), Kind::JsxElement | Kind::JsxFragment));
    let replacement = if is_jsx_child {
        format!("{{{call}}}")
    } else if is_expression {
        // `await f()` binds less tightly than a member access.
        if flow.awaits && is_operand(first) { format!("({call})") } else { call }
    } else if flow.returns {
        format!("return {call};")
    } else if let Some(result) = &result {
        let reassigned = declared.iter().any(|symbol| is_reassigned_after(selection, *symbol, end));
        let keyword = if reassigned { "let" } else { "const" };
        // `let a: A | null = null` is more than its first value.
        let mut annotation = String::new();
        if reassigned {
            let types: Vec<P<Node>> = declared
                .iter()
                .filter_map(|symbol| symbol.declarations().first()?.type_node())
                .collect();
            match (types.as_slice(), declared.len()) {
                ([], _) => {}
                (&[kind], 1) => annotation = format!(": {}", text_of(kind, file)),
                _ => return None,
            }
        }
        match (declared.is_empty(), written.len()) {
            (false, _) => format!("{keyword} {result}{annotation} = {call};"),
            (true, 1) => format!("{result} = {call};"),
            (true, _) => format!("({result} = {call});"),
        }
    } else {
        format!("{call};")
    };

    let is_async = if flow.awaits { "async " } else { "" };
    let keyword = match member {
        Some(member) => {
            let is_static = member.modifiers().is_some_and(|modifiers| {
                modifiers.nodes().iter().any(|m| m.kind() == Kind::StaticKeyword)
            });
            let private = if has_types { "private " } else { "" };
            format!("{private}{}{is_async}", if is_static { "static " } else { "" })
        }
        None => format!("{is_async}function "),
    };
    let declaration = format!(
        "{new_line}{new_line}{outer_indentation}{keyword}{name}({}) {{{new_line}{body_indentation}{body}{new_line}{outer_indentation}}}",
        typed.join(", ")
    );
    let kind = if member.is_some() { "method" } else { "function" };
    Some(Refactoring::new(
        format!("Extract to {kind} '{name}'"),
        CodeActionKind::REFACTOR_EXTRACT,
        vec![Edit::replace(start, end, replacement), Edit::insert(end_of(anchor), declaration)],
    ))
}

/// Whether a call in the code, such as `redirect()`, never returns.
fn ends_early(checker: &mut Checker, nodes: &[P<Node>]) -> bool {
    let mut pending = nodes.to_vec();
    while let Some(node) = pending.pop() {
        if node.kind() == Kind::ExpressionStatement
            && node.expression().is_some_and(|expression| {
                checker.get_type_at_location(expression).flags().intersects(TypeFlags::Never)
            })
        {
            return true;
        }
        if !ast::is_function_like(node) {
            node.for_each_child(&mut |child| {
                pending.push(child);
                false
            });
        }
    }
    false
}

/// Whether the code assigns to a member of `this`.
fn assigns_member(nodes: &[P<Node>]) -> bool {
    let mut found = false;
    for &node in nodes {
        walk(node, &mut |node| {
            found |= node.kind() == Kind::PropertyAccessExpression
                && node.expression().is_some_and(|object| object.kind() == Kind::ThisKeyword)
                && ast::is_write_access(node);
        });
    }
    found
}

/// Whether the file can import each package that the text of a type has as `import("package")`. The dependency of a
/// dependency is not always installed where the file finds it.
fn can_import_types(selection: &Selection, kind: &str) -> bool {
    let directory = tspath::get_directory_path(selection.file.file_name());
    kind.split("import(\"").skip(1).filter_map(|rest| rest.split('"').next()).all(|specifier| {
        if specifier.starts_with('.') {
            return true;
        }
        let parts = if specifier.starts_with('@') { 2 } else { 1 };
        let package = specifier.split('/').take(parts).collect::<Vec<_>>().join("/");
        let installed = format!("/node_modules/{package}/");
        let types = package.trim_start_matches('@').replace('/', "__");
        let is_found = std::path::Path::new(&directory).ancestors().any(|ancestor| {
            let ancestor = ancestor.to_string_lossy();
            [&package, &format!("@types/{types}")].iter().any(|name| {
                let file =
                    tspath::combine_paths(&ancestor, &["node_modules", name, "package.json"]);
                selection.ls.read_file(&file).is_some()
            })
        });
        // Otherwise a module that is declared or mapped by the project.
        let program = selection.ls.get_program();
        is_found || !program.get_source_files().iter().any(|f| f.file_name().contains(&installed))
    })
}

/// The type parameters that exist at the node, but not next to `anchor`.
fn type_parameters_around(node: P<Node>, anchor: P<Node>) -> Vec<&'static str> {
    let mut names = Vec::new();
    let mut current = Some(node);
    while let Some(node) = current {
        if ast::is_function_like(node) || ast::is_class_like(node) {
            let parameters = node.type_parameters().iter();
            names.extend(parameters.filter_map(|p| p.name()).map(|name| name.text()));
        }
        current = node.parent().filter(|_| node != anchor);
    }
    names
}

fn has_word(text: &str, word: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    text.match_indices(word).any(|(at, _)| {
        !text[..at].ends_with(is_word) && !text[at + word.len()..].starts_with(is_word)
    })
}

fn printed_flags() -> TypeFormatFlags {
    // Without `UseAliasDefinedOutsideCurrentScope`, a type the file does not name is `import("...").Name`.
    TypeFormatFlags::NoTruncation | TypeFormatFlags::AllowUniqueESSymbolType
}

/// The type of an expression as it can be written at `scope`; literals count as their primitive type.
pub fn printed_type(selection: &Selection, expression: P<Node>, scope: P<Node>) -> Option<String> {
    let mut checker = selection.checker_of_types()?;
    let kind = checker.get_type_at_location(expression);
    if mentions_type_parameter(kind) {
        return None;
    }
    for (literal, name) in [
        (TypeFlags::StringLiteral, "string"),
        (TypeFlags::NumberLiteral, "number"),
        (TypeFlags::BooleanLiteral, "boolean"),
        (TypeFlags::BigIntLiteral, "bigint"),
    ] {
        if kind.flags().intersects(literal) && !kind.flags().intersects(TypeFlags::EnumLiteral) {
            return Some(name.to_string());
        }
    }
    printed(selection, &mut checker, kind, scope)
}

/// A type as it can be written at `scope`. None if a name in it means nothing there.
pub fn printed(
    selection: &Selection,
    checker: &mut Checker,
    kind: P<tsrs_checker::Type>,
    scope: P<Node>,
) -> Option<String> {
    let kind = checker.type_to_string_ex(kind, Some(scope), printed_flags(), None);
    (can_name_types(checker, &kind, scope) && can_import_types(selection, &kind)).then_some(kind)
}

pub fn mentions_type_parameter(kind: P<tsrs_checker::Type>) -> bool {
    kind.flags().intersects(TypeFlags::Instantiable)
}

/// The statements the selection covers, whole and next to each other.
fn selected_statements(selection: &Selection) -> Option<Vec<P<Node>>> {
    let file = selection.file;
    let selected = &file.text()[selection.start as usize..selection.end as usize];
    let trimmed = selected.trim();
    if trimmed.is_empty() {
        return None;
    }
    let start = selection.start + (selected.len() - selected.trim_start().len()) as u32;
    let end = start + trimmed.len() as u32;
    let token = tsrs_astnav::get_token_at_position(file, start);
    let first = ast::find_ancestor(token, |node| {
        is_in_statement_list(node) && start_of(node, file) == start
    })?;
    let container = first.parent()?;
    // At the top level there is no function to take the statements out of.
    if matches!(container.kind(), Kind::SourceFile | Kind::ModuleBlock) {
        return None;
    }
    let statements: Vec<P<Node>> = container
        .statements()
        .iter()
        .copied()
        .filter(|&node| start_of(node, file) >= start && end_of(node) <= end)
        .collect();
    let last = *statements.last()?;
    (end_of(last) == end || file.text()[end_of(last) as usize..end as usize].trim() == ";")
        .then_some(statements)
}

/// How the selection interacts with the function around it.
struct Flow {
    uses_this: bool,
    awaits: bool,
    /// The selection ends the function with a `return`.
    returns: bool,
}

impl Flow {
    /// None if control can leave the selection in a way a call cannot express.
    fn of(nodes: &[P<Node>]) -> Option<Flow> {
        let last = *nodes.last()?;
        let mut flow = Flow { uses_this: false, awaits: false, returns: false };
        // Whether a function, a loop and a `switch` around the node are inside the selection.
        let mut stack: Vec<(P<Node>, bool, bool, bool, bool)> =
            nodes.iter().map(|&node| (node, false, false, false, false)).collect();
        while let Some((node, in_function, in_arrow, in_loop, in_switch)) = stack.pop() {
            let owns_this = in_function && !in_arrow;
            match node.kind() {
                // `super()` is for constructors.
                Kind::SuperKeyword
                    if node
                        .parent()
                        .is_some_and(|parent| parent.kind() == Kind::CallExpression) =>
                {
                    return None;
                }
                Kind::ThisKeyword | Kind::SuperKeyword if !owns_this => flow.uses_this = true,
                Kind::Identifier if node.text() == "arguments" && !owns_this => return None,
                Kind::YieldExpression if !in_function => return None,
                Kind::AwaitExpression if !in_function => flow.awaits = true,
                Kind::ReturnStatement if !in_function => {
                    if node != last {
                        return None;
                    }
                    flow.returns = true;
                }
                Kind::BreakStatement | Kind::ContinueStatement if !in_function => {
                    let inside = in_loop || in_switch && node.kind() == Kind::BreakStatement;
                    if node.label().is_some() || !inside {
                        return None;
                    }
                }
                _ => {}
            }
            let is_function = ast::is_function_like(node);
            let is_arrow = node.kind() == Kind::ArrowFunction;
            let is_loop = matches!(
                node.kind(),
                Kind::ForStatement
                    | Kind::ForInStatement
                    | Kind::ForOfStatement
                    | Kind::WhileStatement
                    | Kind::DoStatement
            );
            if node.kind() == Kind::ForOfStatement && !in_function {
                // `for await`
                node.for_each_child(&mut |child| {
                    flow.awaits |= child.kind() == Kind::AwaitKeyword;
                    false
                });
            }
            // An arrow function keeps the `this` around it unless another function already has its own.
            let in_arrow = if is_function { is_arrow && !owns_this } else { in_arrow };
            let context = (
                in_function || is_function,
                in_arrow,
                !is_function && (in_loop || is_loop),
                !is_function && (in_switch || node.kind() == Kind::SwitchStatement),
            );
            node.for_each_child(&mut |child| {
                stack.push((child, context.0, context.1, context.2, context.3));
                false
            });
        }
        Some(flow)
    }
}

/// Whether a function with its own `this` is between the node and its class member.
fn crosses_function(node: P<Node>, member: Option<P<Node>>) -> bool {
    ast::find_ancestor(node, |n| {
        Some(n) == member
            || matches!(
                n.kind(),
                Kind::FunctionExpression | Kind::FunctionDeclaration | Kind::ClassExpression
            )
    }) != member
}

/// Whether the declaration is `outer` itself or one of its variables, which the whole module sees.
fn is_module_level(declaration: P<Node>, outer: P<Node>) -> bool {
    declaration == outer
        || outer.kind() == Kind::VariableStatement
            && ast::find_ancestor(declaration, |node| {
                node.parent() == Some(outer)
                    || ast::is_function_like(node)
                    || node.kind() == Kind::Block
            })
            .is_some_and(|node| node.parent() == Some(outer))
}

/// Whether both nodes are in a loop, so that code before the selection runs after it, too.
fn is_in_loop_with(node: P<Node>, selected: P<Node>) -> bool {
    ast::find_ancestor(selected, |ancestor| {
        matches!(
            ancestor.kind(),
            Kind::ForStatement
                | Kind::ForInStatement
                | Kind::ForOfStatement
                | Kind::WhileStatement
                | Kind::DoStatement
        ) && is_inside(node, ancestor)
    })
    .is_some()
}

fn is_reassigned_after(selection: &Selection, symbol: P<Symbol>, end: u32) -> bool {
    let program = selection.ls.get_program();
    let mut checker = program.get_type_checker_for_file(selection.ctx, selection.file);
    let mut found = false;
    walk(selection.file.as_node(), &mut |node| {
        found |= node.kind() == Kind::Identifier
            && node.text() == symbol.name()
            && node.pos().source_offset().is_some_and(|pos| pos >= end)
            && ast::is_write_access(node)
            && value_symbol(&mut checker, node) == Some(symbol);
    });
    found
}

/// Moves the lines after the first from one indentation to another. Lines inside template strings keep theirs.
pub fn reindent(text: &str, from: &str, to: &str, selection: &Selection) -> String {
    let mut protected: FxHashSet<usize> = FxHashSet::default();
    let file = selection.file;
    let base = text.as_ptr().addr() - file.text().as_ptr().addr();
    walk(file.as_node(), &mut |node| {
        if matches!(
            node.kind(),
            Kind::StringLiteral
                | Kind::NoSubstitutionTemplateLiteral
                | Kind::TemplateHead
                | Kind::TemplateMiddle
                | Kind::TemplateTail
        ) && let Some(end) = node.end().source_offset()
        {
            let start = start_of(node, file) as usize;
            if end as usize <= base || start >= base + text.len() {
                return;
            }
            let content = &file.text()[start..end as usize];
            protected.extend(content.match_indices('\n').map(|(i, _)| start + i + 1));
        }
    });
    let mut result = String::with_capacity(text.len());
    let mut offset = base;
    for line in text.split_inclusive('\n') {
        if offset == base || protected.contains(&offset) {
            result.push_str(line);
        } else if line.trim().is_empty() {
            result.push_str(line.trim_start_matches([' ', '\t']));
        } else {
            result.push_str(to);
            result.push_str(line.strip_prefix(from).unwrap_or_else(|| line.trim_start()));
        }
        offset += line.len();
    }
    result
}
