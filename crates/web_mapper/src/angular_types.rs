//! What the templates of a project know about its Angular components, directives and pipes.
//!
//! A template names them by their selectors, which are no part of their types. So each module that declares some also
//! gets a file that adds them to global interfaces, one for each selector, and the code generated for a template looks
//! them up there. The checker connects the two, whichever file changes.

use std::fmt::Write as _;

use rustc_hash::FxHashMap;
use tsrs_ast::{self as ast, Kind as SyntaxKind, Node as SyntaxNode, SourceFile};
use tsrs_core::{P, tspath};
use tsrs_scanner::get_token_pos_of_node;
use tsrs_spanmap::{Feature, Kind};

use crate::Output;
use crate::code::{Code, Span};
use crate::expression::quoted;

/// Types for the generated code of a template. None uses `keyof __VLS_Angular`: with packages it has hundreds of names,
/// and the checker would build that union again after every edit. `T` is one of the global interfaces, or `any` for an
/// unknown selector. `C` and `N` are the names of all that the selectors of an element can lead to, known or not:
/// components and directives. Which directives are in scope is not known. So the type of a component's input decides,
/// then that of any of the directives, and an event of the DOM that is also the output of a directive can be either.
pub const HELPERS: &str = "\
declare global { interface __VLS_Angular {} }
type __VLS_Lookup<K extends string> = __VLS_Angular extends { [P in K]: infer V } ? V : any;
type __VLS_Entry<T> = __VLS_Any<T> extends true ? any : T[Exclude<keyof T, \"tag\">];
type __VLS_InstanceOf<E> = __VLS_Any<E> extends true ? any : E extends { type: abstract new (...args: any) => infer I } ? I : any;
type __VLS_Members<T> = __VLS_Public<__VLS_InstanceOf<__VLS_Entry<T>>> & { [name: string]: any };
type __VLS_Public<T> = { [P in keyof T]: T[P] };
type __VLS_On<N extends string> = N extends unknown ? __VLS_Angular extends { [P in N]: infer V } ? V : never : never;
type __VLS_Each<T> = T extends unknown ? T[Exclude<keyof T, \"tag\">] : never;
type __VLS_Or<T, D> = [T] extends [never] ? D : T;
type __VLS_Accepted<V> = __VLS_Any<V> extends true ? any : V extends import(\"@angular/core\").InputSignalWithTransform<any, infer W> ? W : V;
type __VLS_InputOf<E, K extends string> = E extends { type: abstract new (...args: any) => infer I; inputs: { [Q in K]: infer M extends string } } ? E extends { statics: { [P in `ngAcceptInputType_${M}`]: infer A } } ? A : M extends keyof I ? __VLS_Accepted<I[M]> : any : never;
type __VLS_Input<C extends string, N extends string, K extends string> = __VLS_Or<__VLS_InputOf<__VLS_Each<__VLS_On<C>>, K>, __VLS_Or<__VLS_InputOf<__VLS_Each<__VLS_On<N>>, K>, any>>;
type __VLS_TwoWay<C extends string, N extends string, K extends string> = __VLS_Input<C, N, K> | import(\"@angular/core\").Signal<__VLS_Input<C, N, K>>;
type __VLS_Emitted<V> = __VLS_Any<V> extends true ? any : V extends { emit(value?: infer E): void } ? E : V extends { subscribe(next: (value: infer E) => void): any } ? E : any;
type __VLS_OutputOf<E, K extends string> = E extends { type: abstract new (...args: any) => infer I; outputs: { [Q in K]: infer M } } ? M extends keyof I ? __VLS_Emitted<I[M]> : any : never;
type __VLS_Emits<O, K, D> = [O] extends [never] ? D : K extends keyof HTMLElementEventMap ? any : O;
type __VLS_Output<C extends string, N extends string, K extends string, D> = __VLS_Or<__VLS_OutputOf<__VLS_Each<__VLS_On<C>>, K>, __VLS_Emits<__VLS_OutputOf<__VLS_Each<__VLS_On<N>>, K>, K, D>>;
type __VLS_Transform<T> = __VLS_Any<T> extends true ? any : __VLS_InstanceOf<__VLS_Entry<T>> extends { transform: infer F } ? F : any;
declare function __VLS_accept<T>(value: T): void;
";

/// The type a template has for a selector. A name that is not declared would be slower: the checker compares it to every
/// global name, to suggest a similar one.
pub fn lookup(kind: &str, name: &str) -> String {
    format!("__VLS_Lookup<\"{}\">", interface(kind, name))
}

/// The global interface for a selector: `kind` is `Component`, `Directive` or `Pipe`.
pub fn interface(kind: &str, name: &str) -> String {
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
    memchr::memmem::find(source.as_bytes(), b"@angular/core")?;
    let base = &*tspath::get_base_file_name(file.file_name());
    let mut code = Code::default();
    if file.is_declaration_file() {
        compiled(file, base, &mut code)?;
    } else {
        decorated(file, base.strip_suffix(".ts")?, &mut code);
    }
    if code.is_empty() {
        return None;
    }
    code.push("}\nexport {};\n");
    Some(Output { code, extension: ".ts", is_checked: false, scripts: Vec::new() })
}

/// The classes of the project's own modules, from their decorators.
fn decorated(file: P<SourceFile>, module: &str, code: &mut Code) {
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
        let is_default =
            class.modifier_nodes().iter().any(|node| node.kind() == SyntaxKind::DefaultKeyword);
        for (decorator, call) in class.modifier_nodes().iter().filter_map(|&node| decorator(node)) {
            let options = call.arguments().first().copied();
            let mut interfaces = Vec::new();
            match decorator {
                "Component" | "Directive" => {
                    let selector = options.and_then(|options| string_option(options, "selector"));
                    interfaces = interfaces_of(selector.unwrap_or_default());
                }
                "Pipe" => interfaces.extend(
                    options
                        .and_then(|options| string_option(options, "name"))
                        .map(|name| interface("Pipe", name)),
                ),
                _ => {}
            }
            // The types of a generic class depend on what the template passes to it.
            let members = if class.type_parameters().is_empty() {
                members(class)
            } else {
                Members::default()
            };
            // See `angular::translate`.
            let module = quoted(&format!("./{module}.js"));
            let export = if is_default { "default" } else { name.text() };
            let types = format!("type: typeof import({module}).{export}");
            push_class(code, file, name, &interfaces, &types, &members);
        }
    }
}

/// The classes of a package, from what the Angular compiler writes into its types:
/// `static ɵcmp: i0.ɵɵComponentDeclaration<Class<any>, "selector", exportAs, { inputs }, { outputs }, ...>`.
fn compiled(file: P<SourceFile>, base: &str, code: &mut Code) -> Option<()> {
    let source = file.text().as_bytes();
    if memchr::memmem::find(source, "ɵɵComponentDeclaration<".as_bytes()).is_none()
        && memchr::memmem::find(source, "ɵɵDirectiveDeclaration<".as_bytes()).is_none()
    {
        return None;
    }
    let module = match base.strip_suffix(".d.mts") {
        Some(module) => format!("./{module}.mjs"),
        None => format!("./{}.js", base.strip_suffix(".d.ts")?),
    };
    // Names in the module and outside of it: `export { MatTable as M }`.
    let mut exports = FxHashMap::default();
    for &statement in file.statements().nodes() {
        if statement.kind() == SyntaxKind::ExportDeclaration
            && statement.module_specifier().is_none()
            && let Some(clause) = statement.as_export_declaration().export_clause
            && clause.kind() == SyntaxKind::NamedExports
        {
            for specifier in clause.elements() {
                let name = specifier.name()?;
                if name.kind() == SyntaxKind::Identifier {
                    exports.insert(specifier.property_name().unwrap_or(name).text(), name.text());
                }
            }
        }
    }
    for &class in file.statements().nodes() {
        if class.kind() != SyntaxKind::ClassDeclaration {
            continue;
        }
        let Some(name) = class.name() else {
            continue;
        };
        let has = |kind| class.modifier_nodes().iter().any(|m| m.kind() == kind);
        let exported = if has(SyntaxKind::DefaultKeyword) {
            Some("default")
        } else if has(SyntaxKind::ExportKeyword) {
            Some(name.text())
        } else {
            exports.get(name.text()).copied()
        };
        let (Some(exported), Some(arguments)) = (exported, compiled_arguments(class)) else {
            continue;
        };
        let [_, selector, _, inputs, outputs, ..] = arguments else {
            continue;
        };
        let mut interfaces = interfaces_of(string_type(*selector).unwrap_or_default());
        // Elements have these attributes, too, and the directive may not be in scope.
        interfaces
            .retain(|name| !HTML_ATTRIBUTES.iter().any(|own| *name == interface("Directive", own)));
        let known = |map, is_output| {
            let members = compiled_members(map).into_iter();
            let known = members.filter(|&(_, member, is_signal)| {
                has_known_type(file, class, member, is_signal || is_output)
            });
            known.map(|(public, member, _)| (public, member)).collect()
        };
        let members = Members { inputs: known(*inputs, false), outputs: known(*outputs, true) };
        // The template does not say what the parameters of a generic class are.
        let parameters = match class.type_parameters().len() {
            0 => String::new(),
            count => format!("<{}>", vec!["any"; count].join(", ")),
        };
        let module = quoted(&module);
        let types = format!(
            "type: abstract new () => import({module}).{exported}{parameters}; statics: typeof import({module}).{exported}"
        );
        push_class(code, file, name, &interfaces, &types, &members);
    }
    Some(())
}

/// The type arguments of a class's `ɵcmp` or `ɵdir`.
fn compiled_arguments(class: P<SyntaxNode>) -> Option<&'static [P<SyntaxNode>]> {
    class.members().iter().find_map(|member| {
        let name = member.name().filter(|_| member.kind() == SyntaxKind::PropertyDeclaration)?;
        if name.kind() != SyntaxKind::Identifier || !matches!(name.text(), "ɵcmp" | "ɵdir") {
            return None;
        }
        let declared = member.type_node().filter(|t| t.kind() == SyntaxKind::TypeReference)?;
        Some(declared.type_arguments())
    })
}

/// Attributes of HTML that a selector could name.
const HTML_ATTRIBUTES: [&str; 42] = [
    "action",
    "align",
    "alt",
    "autocomplete",
    "autofocus",
    "checked",
    "class",
    "content",
    "data",
    "dir",
    "disabled",
    "download",
    "draggable",
    "for",
    "form",
    "headers",
    "height",
    "hidden",
    "href",
    "id",
    "label",
    "lang",
    "list",
    "max",
    "min",
    "multiple",
    "name",
    "open",
    "pattern",
    "placeholder",
    "readonly",
    "required",
    "role",
    "selected",
    "size",
    "src",
    "style",
    "tabindex",
    "title",
    "translate",
    "type",
    "value",
];

/// `{ "member": { "alias": "name"; "required": false; } }`, or `{ "member": "name" }` before Angular 16. With whether
/// the member is a signal.
fn compiled_members(map: P<SyntaxNode>) -> Vec<(String, &'static str, bool)> {
    if map.kind() != SyntaxKind::TypeLiteral {
        return Vec::new();
    }
    let property = |member: P<SyntaxNode>| {
        let name = member.name().filter(|_| member.kind() == SyntaxKind::PropertySignature)?;
        Some((name_text(name)?, member.type_node()?))
    };
    let members = map.members().iter().filter_map(|&member| {
        let (name, value) = property(member)?;
        if value.kind() != SyntaxKind::TypeLiteral {
            return Some((string_type(value)?.to_string(), name, false));
        }
        let option = |name| {
            let mut options = value.members().iter().filter_map(|&option| property(option));
            options.find_map(|(key, value)| (key == name).then_some(value))
        };
        let is_signal = option("isSignal").is_some_and(|value| {
            value.kind() == SyntaxKind::LiteralType
                && value.as_literal_type_node().literal.kind() == SyntaxKind::TrueKeyword
        });
        Some((string_type(option("alias")?)?.to_string(), name, is_signal))
    });
    members.collect()
}

fn string_type(node: P<SyntaxNode>) -> Option<&'static str> {
    if node.kind() != SyntaxKind::LiteralType {
        return None;
    }
    let literal = node.as_literal_type_node().literal;
    ast::is_string_literal_like(literal).then(|| literal.text())
}

fn name_text(name: P<SyntaxNode>) -> Option<&'static str> {
    (name.kind() == SyntaxKind::Identifier || ast::is_string_literal_like(name))
        .then(|| name.text())
}

/// Whether the declared type of an input or output is the one that Angular checks.
fn has_known_type(
    file: P<SourceFile>,
    class: P<SyntaxNode>,
    member: &str,
    is_signal: bool,
) -> bool {
    let text = |node: P<SyntaxNode>| {
        let end = node.end().source_offset().unwrap_or_default() as usize;
        &file.text()[get_token_pos_of_node(node, file, false) as usize..end]
    };
    let accepted = format!("ngAcceptInputType_{member}");
    let mut declared = None;
    let mut setter = None;
    for &node in class.members() {
        let name = node.name().and_then(name_text);
        if name == Some(accepted.as_str()) {
            return true;
        }
        if name == Some(member) {
            if node.kind() == SyntaxKind::SetAccessor {
                setter = node.parameters().first().and_then(|value| value.type_node()).map(text);
            } else {
                declared = node.type_node().map(text);
            }
        }
    }
    // The type of the property is the getter's, and only `ngAcceptInputType_name` would tell what the setter takes.
    if let (Some(getter), Some(setter)) = (declared, setter)
        && getter != setter
    {
        return false;
    }
    let declared = declared.or(setter).unwrap_or_default();
    // With `any` for a parameter these are narrower than `any`: `keyof any` is `string | number | symbol`.
    let is_computed = !class.type_parameters().is_empty()
        && (declared.contains("keyof ") || declared.contains(" extends "));
    // An input that is not a signal can take one.
    let takes_signal =
        !is_signal && (declared.contains("InputSignal") || declared.contains("ModelSignal"));
    !is_computed && !takes_signal
}

/// The global interfaces for the parts of a selector that are only an element or an attribute.
fn interfaces_of(selector: &str) -> Vec<String> {
    let mut interfaces = Vec::new();
    for part in selector.split(',').map(str::trim) {
        let attribute = part.strip_prefix('[').and_then(|part| part.strip_suffix(']'));
        if attribute.is_some_and(is_name) {
            interfaces.push(interface("Directive", attribute.unwrap_or_default()));
        } else if is_name(part) {
            interfaces.push(interface("Component", part));
        }
    }
    interfaces
}

/// Adds a class to the global interfaces of its selectors. `types` are the members that say what it is.
fn push_class(
    code: &mut Code,
    file: P<SourceFile>,
    name: P<SyntaxNode>,
    interfaces: &[String],
    types: &str,
    members: &Members,
) {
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
        let _ = write!(code.text, ": true;\n{key}: {{ {types}; inputs: {{");
        push_members(code, &members.inputs);
        code.push(" }; outputs: {");
        push_members(code, &members.outputs);
        code.push(" } };\n}\n");
    }
}

fn push_members(code: &mut Code, members: &[(String, &'static str)]) {
    for (name, member) in members {
        let _ = write!(code.text, " {}: {};", quoted(name), quoted(member));
    }
}

pub fn is_name(text: &str) -> bool {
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
