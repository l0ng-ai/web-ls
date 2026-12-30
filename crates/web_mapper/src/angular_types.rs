//! What the templates of a project know about its Angular components, directives and pipes.
//!
//! A template names them by their selectors, which are no part of their types. So each module that declares some also
//! gets a file that adds them to global interfaces, one for each selector, and the code generated for a template looks
//! them up there. The checker connects the two, whichever file changes.

use std::fmt::Write as _;

use tsrs_ast::{self as ast, Kind as SyntaxKind, Node as SyntaxNode, SourceFile};
use tsrs_core::{P, tspath};
use tsrs_spanmap::{Feature, Kind};

use crate::Output;
use crate::code::{Code, Span};
use crate::expression::quoted;

/// Types for the generated code of a template. `T` is one of the global interfaces, or `any` for an unknown selector.
pub const HELPERS: &str = "\
declare global { interface __VLS_Angular {} }
type __VLS_Lookup<K extends string> = K extends keyof __VLS_Angular ? __VLS_Angular[K] : any;
type __VLS_Entry<T> = __VLS_Any<T> extends true ? any : T[Exclude<keyof T, \"tag\">];
type __VLS_InstanceOf<E> = __VLS_Any<E> extends true ? any : E extends { type: abstract new (...args: any) => infer I } ? I : any;
type __VLS_Members<T> = __VLS_InstanceOf<__VLS_Entry<T>> & { [name: string]: any };
type __VLS_Member<E, L extends string, K extends string> = __VLS_Any<E> extends true ? any : E extends { type: abstract new (...args: any) => infer I } & { [P in L]: { [Q in K]: infer M } } ? M extends keyof I ? I[M] : any : any;
type __VLS_Accepted<V> = __VLS_Any<V> extends true ? any : V extends import(\"@angular/core\").InputSignalWithTransform<any, infer W> ? W : V;
type __VLS_Input<T, K extends string> = __VLS_Accepted<__VLS_Member<__VLS_Entry<T>, \"inputs\", K>>;
type __VLS_TwoWay<T, K extends string> = __VLS_Input<T, K> | import(\"@angular/core\").Signal<__VLS_Input<T, K>>;
type __VLS_Emitted<V> = __VLS_Any<V> extends true ? any : V extends { emit(value?: infer E): void } ? E : V extends { subscribe(next: (value: infer E) => void): any } ? E : any;
type __VLS_Output<T, K extends string> = __VLS_Emitted<__VLS_Member<__VLS_Entry<T>, \"outputs\", K>>;
type __VLS_Transform<T> = __VLS_Any<T> extends true ? any : __VLS_InstanceOf<__VLS_Entry<T>> extends { transform: infer F } ? F : any;
declare function __VLS_accept<T>(value: T): void;
";

/// The type a template has for a selector. A name that is not declared would be slower: the checker compares it to every
/// global name, to suggest a similar one.
pub fn lookup(kind: &str, name: &str) -> String {
    format!("__VLS_Lookup<\"{}\">", interface(kind, name))
}

/// The global interface for a selector: `kind` is `Component`, `Directive` or `Pipe`.
fn interface(kind: &str, name: &str) -> String {
    let mut result = format!("__VLS_{kind}_");
    for c in name.chars() {
        match c {
            '-' => result.push('_'),
            '_' => result.push_str("__"),
            c if c.is_alphanumeric() => result.push(c),
            c => {
                let _ = write!(result, "_{:x}_", c as u32);
            }
        }
    }
    result
}

/// The names of members in a template and in the class.
#[derive(Default)]
struct Members {
    inputs: Vec<(String, &'static str)>,
    outputs: Vec<(String, &'static str)>,
}

pub fn declarations(file: P<SourceFile>) -> Option<Output> {
    let source = file.text();
    if file.is_declaration_file()
        || memchr::memmem::find(source.as_bytes(), b"@angular/core").is_none()
    {
        return None;
    }
    let base = &*tspath::get_base_file_name(file.file_name());
    let module = base.strip_suffix(".ts")?;
    let mut code = Code::default();
    for &class in file.statements().nodes() {
        let is_exported = class
            .modifiers()
            .is_some_and(|list| list.nodes().iter().any(|m| m.kind() == SyntaxKind::ExportKeyword));
        if class.kind() != SyntaxKind::ClassDeclaration || !is_exported {
            continue;
        }
        let Some(name) = class.name() else {
            continue;
        };
        for (decorator, call) in class.modifier_nodes().iter().filter_map(|&node| decorator(node)) {
            let options = call.arguments().first().copied();
            let mut interfaces = Vec::new();
            match decorator {
                "Component" | "Directive" => {
                    let selector = options.and_then(|options| string_option(options, "selector"));
                    for part in selector.unwrap_or_default().split(',').map(str::trim) {
                        let attribute =
                            part.strip_prefix('[').and_then(|part| part.strip_suffix(']'));
                        if attribute.is_some_and(is_name) {
                            interfaces.push(interface("Directive", attribute.unwrap_or_default()));
                        } else if is_name(part) {
                            interfaces.push(interface("Component", part));
                        }
                    }
                }
                "Pipe" => interfaces.extend(
                    options
                        .and_then(|options| string_option(options, "name"))
                        .map(|name| interface("Pipe", name)),
                ),
                _ => {}
            }
            if interfaces.is_empty() {
                continue;
            }
            // The types of a generic class depend on what the template passes to it.
            let members = if class.type_parameters().is_empty() {
                members(class)
            } else {
                Members::default()
            };
            let end = name.end().source_offset().unwrap_or_default() as usize;
            let span = Span::new(end - name.text().len().min(end), end);
            for interface in interfaces {
                code.push(if code.is_empty() { "declare global {\n" } else { "" });
                let _ = write!(
                    code.text,
                    "interface __VLS_Angular {{ {interface}: {interface} }}\ninterface {interface} {{\n"
                );
                // Every declaration has this one, so that the selector leads to all of them.
                code.mapped("tag", span, Kind::ATOM, Feature::Definition);
                let key = quoted(&format!("{}#{}", file.file_name(), name.text()));
                let _ = write!(
                    code.text,
                    ": true;\n{key}: {{ type: typeof import({}).{}; inputs: {{",
                    // See `angular::translate`.
                    quoted(&format!("./{module}.js")),
                    name.text()
                );
                push_members(&mut code, &members.inputs);
                code.push(" }; outputs: {");
                push_members(&mut code, &members.outputs);
                code.push(" } };\n}\n");
            }
        }
    }
    if code.is_empty() {
        return None;
    }
    code.push("}\nexport {};\n");
    Some(Output { code, extension: ".ts", is_checked: false })
}

fn push_members(code: &mut Code, members: &[(String, &'static str)]) {
    for (name, member) in members {
        let _ = write!(code.text, " {}: {};", quoted(name), quoted(member));
    }
}

fn is_name(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
}

/// The name and call of `@name(...)`.
fn decorator(node: P<SyntaxNode>) -> Option<(&'static str, P<SyntaxNode>)> {
    if node.kind() != SyntaxKind::Decorator {
        return None;
    }
    let call = node.as_decorator().expression;
    if call.kind() != SyntaxKind::CallExpression {
        return None;
    }
    let callee = call.expression().filter(|callee| callee.kind() == SyntaxKind::Identifier)?;
    Some((callee.text(), call))
}

fn option(options: P<SyntaxNode>, name: &str) -> Option<P<SyntaxNode>> {
    if options.kind() != SyntaxKind::ObjectLiteralExpression {
        return None;
    }
    options
        .properties()
        .iter()
        .filter(|property| {
            property.kind() == SyntaxKind::PropertyAssignment
                && property
                    .name()
                    .is_some_and(|key| key.kind() == SyntaxKind::Identifier && key.text() == name)
        })
        .find_map(|property| property.initializer())
}

fn string_option(options: P<SyntaxNode>, name: &str) -> Option<&'static str> {
    option(options, name).filter(|&value| ast::is_string_literal_like(value)).map(|v| v.text())
}

fn members(class: P<SyntaxNode>) -> Members {
    let mut result = Members::default();
    for &member in class.members() {
        let is_property = matches!(
            member.kind(),
            SyntaxKind::PropertyDeclaration | SyntaxKind::GetAccessor | SyntaxKind::SetAccessor
        );
        let name = member.name().filter(|name| name.kind() == SyntaxKind::Identifier);
        let Some(name) = name.filter(|_| is_property).map(|name| name.text()) else {
            continue;
        };
        for (decorator, call) in member.modifier_nodes().iter().filter_map(|&node| decorator(node))
        {
            let argument = call.arguments().first().copied();
            let alias = argument.and_then(|argument| {
                if ast::is_string_literal_like(argument) {
                    Some(argument.text())
                } else {
                    string_option(argument, "alias")
                }
            });
            let public = alias.unwrap_or(name).to_string();
            match decorator {
                // A transform takes other types than the member has.
                "Input" if argument.is_none_or(|a| option(a, "transform").is_none()) => {
                    result.inputs.push((public, name));
                }
                "Output" => result.outputs.push((public, name)),
                _ => {}
            }
        }
        // `input()`, `input.required()`
        let initializer = (member.kind() == SyntaxKind::PropertyDeclaration)
            .then(|| member.initializer())
            .flatten()
            .filter(|value| value.kind() == SyntaxKind::CallExpression);
        let Some(call) = initializer else {
            continue;
        };
        let Some(mut callee) = call.expression() else {
            continue;
        };
        if callee.kind() == SyntaxKind::PropertyAccessExpression
            && callee.name().is_some_and(|name| name.text() == "required")
            && let Some(object) = callee.expression()
        {
            callee = object;
        }
        if callee.kind() != SyntaxKind::Identifier {
            continue;
        }
        let alias = call.arguments().last().and_then(|&options| string_option(options, "alias"));
        let public = alias.unwrap_or(name);
        match callee.text() {
            "input" => result.inputs.push((public.to_string(), name)),
            "model" => {
                result.inputs.push((public.to_string(), name));
                result.outputs.push((format!("{public}Change"), name));
            }
            "output" | "outputFromObservable" => result.outputs.push((public.to_string(), name)),
            _ => {}
        }
    }
    result
}
