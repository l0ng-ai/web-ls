//! `foo(a + b)` -> `const value = a + b; foo(value)`

use rustc_hash::FxHashSet;
use tsrs_ast::{self as ast, Kind, Node, NodeFlags};
use tsrs_checker::TypeFlags;
use tsrs_core::{P, TextRange};
use tsrs_ls::lsutil::utilities::probably_uses_semicolons;
use tsrs_lsproto::CodeActionKind;

use crate::narrowing::{is_inferred_from_call, is_narrowed_inside, narrows_later};
use crate::{
    Edit, Refactoring, Selection, end_of, indentation_at, indentation_unit, is_in_statement_list,
    is_suppressed, line_start, new_line_of, start_of, text_of, walk,
};

/// Where the declaration goes.
enum Place {
    /// Before this statement of a list.
    Before(P<Node>),
    /// Into a block made of this statement, the body of an `if` or a loop.
    Statement(P<Node>),
    /// Into a block made of this arrow function's expression.
    ArrowBody(P<Node>),
}

pub fn extract_variable(selection: &Selection) -> Option<Refactoring> {
    let expression = selected_expression(selection)?;
    let file = selection.file;
    if !is_extractable(expression) {
        return None;
    }
    // There is no value in the result of `redirect()`, and code after it would seem to run.
    let flags = {
        let program = selection.ls.get_program();
        let mut checker = program.get_type_checker_for_file(selection.ctx, file);
        checker.get_type_at_location(expression).flags()
    };
    // In `a[key]`, TypeScript relates a generic key to `a` only where it is written.
    let is_generic_key = flags.intersects(TypeFlags::Instantiable)
        && expression.parent().is_some_and(|parent| parent.kind() == Kind::ElementAccessExpression);
    if flags.intersects(TypeFlags::Never | TypeFlags::Void) || is_generic_key {
        return None;
    }
    let place = find_place(expression)?;
    // `typeof a === "string"` says something about `a` only in this form.
    let compares_type = expression.parent().is_some_and(|parent| {
        parent.kind() == Kind::BinaryExpression && {
            let binary = parent.as_binary_expression();
            [binary.left, binary.right.get()]
                .iter()
                .any(|side| side.kind() == Kind::TypeOfExpression)
        }
    });
    if compares_type || is_suppressed(file.text(), start_of(expression, file)) {
        return None;
    }
    {
        let (Place::Before(anchor) | Place::Statement(anchor) | Place::ArrowBody(anchor)) = place;
        let program = selection.ls.get_program();
        let mut checker = program.get_type_checker_for_file(selection.ctx, file);
        if narrows_later(&mut checker, file, expression, true)
            || is_narrowed_inside(&mut checker, expression, anchor)
            || is_inferred_from_call(&mut checker, expression)
        {
            return None;
        }
    }
    let anchor = match place {
        Place::Before(node) | Place::Statement(node) | Place::ArrowBody(node) => node,
    };
    if uses_names_declared_in(selection, expression, anchor) {
        return None;
    }

    let text = file.text();
    let name = unique_name(selection, &suggest_name(expression));
    let semicolon = if probably_uses_semicolons(file) { ";" } else { "" };
    let mut value = text_of(expression, file).to_string();
    if expression.kind() == Kind::BinaryExpression
        && expression.as_binary_expression().operator_token.kind() == Kind::CommaToken
    {
        value = format!("({value})");
    }
    let declaration = format!("const {name} = {value}{semicolon}");
    let title = format!("Extract to constant '{name}'");
    let kind = CodeActionKind::REFACTOR_EXTRACT;

    let start = start_of(expression, file);
    let range = TextRange::new(start, end_of(expression));
    let anchor_start = start_of(anchor, file);

    // `compute();` becomes the declaration itself.
    if let Place::Before(statement) = place
        && statement.kind() == Kind::ExpressionStatement
        && statement.expression() == Some(expression)
    {
        let edits =
            vec![Edit { range: TextRange::new(start, start), text: format!("const {name} = ") }];
        return Some(Refactoring::new(title, kind, edits));
    }

    let is_jsx_child = expression
        .parent()
        .is_some_and(|parent| matches!(parent.kind(), Kind::JsxElement | Kind::JsxFragment));
    let reference = if is_jsx_child { format!("{{{name}}}") } else { name };
    let new_line = new_line_of(text);
    let indentation = indentation_at(text, anchor_start);
    let before = |text: String| Edit { range: TextRange::new(anchor_start, anchor_start), text };
    let after = |text: String| Edit { range: TextRange::new(end_of(anchor), end_of(anchor)), text };
    let replace = Edit { range, text: reference };
    let unit = indentation_unit(text);
    let edits = match place {
        Place::Before(_) => {
            vec![before(format!("{declaration}{new_line}{indentation}")), replace]
        }
        Place::Statement(_) => {
            // A statement on a line of its own is already indented; the brace goes after the `if (...)` before it,
            // unless that line ends in a comment.
            let previous = text[..anchor_start as usize].trim_end();
            let own_line = text[previous.len()..anchor_start as usize].contains(['\n', '\r']);
            let outer = if own_line {
                indentation.strip_suffix(unit).unwrap_or(indentation)
            } else {
                indentation
            };
            let previous_line = &previous[line_start(text, previous.len() as u32) as usize..];
            let gap = if own_line && previous_line.contains("//") {
                format!("{new_line}{outer}")
            } else {
                " ".to_string()
            };
            vec![
                Edit {
                    range: TextRange::new(previous.len() as u32, anchor_start),
                    text: format!(
                        "{gap}{{{new_line}{outer}{unit}{declaration}{new_line}{outer}{unit}"
                    ),
                },
                replace,
                after(format!("{new_line}{outer}}}")),
            ]
        }
        Place::ArrowBody(_) => vec![
            before(format!(
                "{{{new_line}{indentation}{unit}{declaration}{new_line}{indentation}{unit}return "
            )),
            replace,
            after(format!("{semicolon}{new_line}{indentation}}}")),
        ],
    };
    Some(Refactoring::new(title, kind, edits))
}

/// The expression the selection covers exactly, not counting surrounding whitespace.
pub fn selected_expression(selection: &Selection) -> Option<P<Node>> {
    let file = selection.file;
    let selected = &file.text()[selection.start as usize..selection.end as usize];
    let trimmed = selected.trim();
    if trimmed.is_empty() {
        return None;
    }
    let start = selection.start + (selected.len() - selected.trim_start().len()) as u32;
    let end = start + trimmed.len() as u32;
    let token = tsrs_astnav::get_token_at_position(file, start);
    ast::find_ancestor(token, |node| {
        node.kind() != Kind::SourceFile
            && start_of(node, file) == start
            && node.end().source_offset() == Some(end)
            && ast::is_expression_node(node)
    })
}

pub fn is_extractable(expression: P<Node>) -> bool {
    if matches!(
        expression.kind(),
        Kind::SuperKeyword
            | Kind::SpreadElement
            | Kind::OmittedExpression
            | Kind::QualifiedName
            | Kind::PrivateIdentifier
    ) || ast::is_part_of_type_node(expression)
        || ast::is_part_of_type_query(expression)
        || ast::is_assignment_target(expression)
    {
        return false;
    }
    let Some(parent) = expression.parent() else {
        return false;
    };
    let is_access =
        matches!(expression.kind(), Kind::PropertyAccessExpression | Kind::ElementAccessExpression);
    match parent.kind() {
        // `a.b()` calls with `a` as `this`; a variable would lose it.
        Kind::CallExpression | Kind::TaggedTemplateExpression if is_access => {
            if parent.kind() == Kind::TaggedTemplateExpression
                || parent.expression() == Some(expression)
            {
                return false;
            }
        }
        Kind::CallExpression
            if matches!(expression.kind(), Kind::ImportKeyword)
                && parent.expression() == Some(expression) =>
        {
            return false;
        }
        Kind::DeleteExpression
        | Kind::JsxOpeningElement
        | Kind::JsxClosingElement
        | Kind::JsxSelfClosingElement
        | Kind::Decorator => return false,
        _ => {}
    }
    // `a?.b` in `a?.b.c` decides whether `.c` is evaluated.
    let continues_chain = expression.flags().intersects(NodeFlags::OptionalChain)
        && parent.flags().intersects(NodeFlags::OptionalChain)
        && parent.expression() == Some(expression);
    !continues_chain
}

/// Finds the nearest place where a declaration can go and is evaluated as often as the expression.
fn find_place(expression: P<Node>) -> Option<Place> {
    let mut node = expression;
    loop {
        if is_in_statement_list(node) {
            return Some(Place::Before(node));
        }
        let parent = node.parent()?;
        match parent.kind() {
            Kind::ArrowFunction if parent.body() == Some(node) => {
                return Some(Place::ArrowBody(node));
            }
            // The body of an `if`, `else` or loop. `else if` continues a chain and is evaluated in it, too.
            Kind::IfStatement
            | Kind::WhileStatement
            | Kind::DoStatement
            | Kind::ForStatement
            | Kind::ForInStatement
            | Kind::ForOfStatement
            | Kind::LabeledStatement
            | Kind::WithStatement
                if ast::is_statement(node) =>
            {
                if parent.kind() == Kind::LabeledStatement {
                    return None;
                }
                return Some(Place::Statement(node));
            }
            // Evaluated on every iteration, on every call, or in the class's scope.
            Kind::WhileStatement
            | Kind::DoStatement
            | Kind::ForStatement
            | Kind::Parameter
            | Kind::PropertyDeclaration
            | Kind::EnumMember
            | Kind::Decorator
            | Kind::HeritageClause
            | Kind::CaseClause => return None,
            // A computed name inside a class or object is evaluated with it.
            _ if ast::is_class_like(parent) => return None,
            _ => {}
        }
        node = parent;
    }
}

/// Whether the expression uses a name that does not exist yet before `anchor`.
fn uses_names_declared_in(selection: &Selection, expression: P<Node>, anchor: P<Node>) -> bool {
    let mut names = Vec::new();
    walk(expression, &mut |node| {
        if node.kind() == Kind::Identifier {
            names.push(node);
        }
    });
    if names.is_empty() {
        return false;
    }
    let program = selection.ls.get_program();
    let mut checker = program.get_type_checker_for_file(selection.ctx, selection.file);
    names.into_iter().any(|name| {
        let Some(symbol) = checker.get_symbol_at_location_exported(name) else {
            return false;
        };
        symbol.declarations().iter().any(|&declaration| {
            ast::get_source_file_of_node(declaration) == Some(selection.file)
                && is_inside(declaration, anchor)
                && !is_inside(declaration, expression)
                // Properties of the same statement's types and objects are not looked up as names.
                && !is_member(declaration)
        })
    })
}

pub fn is_member(declaration: P<Node>) -> bool {
    matches!(
        declaration.kind(),
        Kind::PropertyAssignment
            | Kind::ShorthandPropertyAssignment
            | Kind::PropertySignature
            | Kind::PropertyDeclaration
            | Kind::MethodDeclaration
            | Kind::MethodSignature
            | Kind::GetAccessor
            | Kind::SetAccessor
            | Kind::JsxAttribute
    )
}

pub fn is_inside(node: P<Node>, container: P<Node>) -> bool {
    container.pos() <= node.pos() && node.end() <= container.end()
}

fn suggest_name(expression: P<Node>) -> String {
    let mut node = expression;
    loop {
        node = match node.kind() {
            Kind::Identifier => return local_name(node.text()),
            Kind::PropertyAccessExpression => {
                return local_name(node.as_property_access_expression().name.text());
            }
            Kind::CallExpression | Kind::NewExpression => {
                let Some(callee) = node.expression() else {
                    break;
                };
                let name = match callee.kind() {
                    Kind::Identifier => callee.text(),
                    Kind::PropertyAccessExpression => {
                        callee.as_property_access_expression().name.text()
                    }
                    _ => break,
                };
                let noun = ["get", "create", "fetch", "make", "use", "to"]
                    .iter()
                    .filter_map(|verb| name.strip_prefix(verb))
                    .find(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase()));
                return match noun {
                    Some(noun) => local_name(noun),
                    None if node.kind() == Kind::NewExpression => local_name(name),
                    None => format!("{}Result", local_name(name)),
                };
            }
            Kind::AwaitExpression
            | Kind::ParenthesizedExpression
            | Kind::NonNullExpression
            | Kind::AsExpression
            | Kind::SatisfiesExpression => {
                let Some(inner) = node.expression() else {
                    break;
                };
                inner
            }
            Kind::JsxElement | Kind::JsxSelfClosingElement | Kind::JsxFragment => {
                return "element".to_string();
            }
            Kind::ArrowFunction | Kind::FunctionExpression => return "callback".to_string(),
            _ => break,
        };
    }
    "value".to_string()
}

/// `URLParser` -> `urlParser`, `#count` -> `count`
fn local_name(name: &str) -> String {
    let name = name.trim_start_matches('#');
    let upper = name.chars().take_while(char::is_ascii_uppercase).count();
    let lowered = match upper {
        0 => 0,
        _ if upper == name.len() || upper == 1 => upper,
        _ => upper - 1,
    };
    format!("{}{}", name[..lowered].to_ascii_lowercase(), &name[lowered..])
}

/// Whether the identifier names a member, which a variable cannot clash with.
pub fn is_member_name(node: P<Node>) -> bool {
    node.parent().is_some_and(|parent| match parent.kind() {
        Kind::PropertyAccessExpression => parent.as_property_access_expression().name == node,
        // `{ a }` reads the variable `a`.
        Kind::ShorthandPropertyAssignment => false,
        _ => is_member(parent) && parent.name() == Some(node),
    })
}

pub fn unique_name(selection: &Selection, base: &str) -> String {
    let mut used = FxHashSet::default();
    walk(selection.file.as_node(), &mut |node| {
        if node.kind() == Kind::Identifier && !is_member_name(node) {
            used.insert(node.text());
        }
    });
    let is_free = |name: &str| !used.contains(name) && !is_reserved(name);
    if is_free(base) {
        return base.to_string();
    }
    let mut suffix = 1;
    loop {
        let name = format!("{base}{suffix}");
        if is_free(&name) {
            return name;
        }
        suffix += 1;
    }
}

fn is_reserved(name: &str) -> bool {
    matches!(
        name,
        "" | "arguments"
            | "await"
            | "break"
            | "case"
            | "catch"
            | "class"
            | "const"
            | "continue"
            | "debugger"
            | "default"
            | "delete"
            | "do"
            | "else"
            | "enum"
            | "eval"
            | "export"
            | "extends"
            | "false"
            | "finally"
            | "for"
            | "function"
            | "if"
            | "implements"
            | "import"
            | "in"
            | "instanceof"
            | "interface"
            | "let"
            | "new"
            | "null"
            | "package"
            | "private"
            | "protected"
            | "public"
            | "return"
            | "static"
            | "super"
            | "switch"
            | "this"
            | "throw"
            | "true"
            | "try"
            | "typeof"
            | "undefined"
            | "var"
            | "void"
            | "while"
            | "with"
            | "yield"
    )
}
