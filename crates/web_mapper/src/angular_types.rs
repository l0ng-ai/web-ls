//! What the templates of a project know about its Angular components, directives and pipes.
//!
//! A template names them by their selectors, which are no part of their types. So each module that declares some also
//! gets a file that adds them to global interfaces, one for each selector, and the code generated for a template looks
//! them up there. The checker connects the two, whichever file changes. A template in a file of its own finds its class
//! in the same way, by its path.

use std::borrow::Cow;
use std::fmt::Write as _;

use rustc_hash::FxHashMap;
use tsrs_ast::{self as ast, Kind as SyntaxKind, Node as SyntaxNode, SourceFile};
use tsrs_core::{P, tspath};
use tsrs_scanner::get_token_pos_of_node;
use tsrs_spanmap::{Feature, Kind};

use crate::Output;
use crate::angular::mentions;
use crate::code::{Code, Span};
use crate::expression::quoted;

/// Types for the generated code of a template. None uses `keyof __VLS_Angular`: with packages it has hundreds of names,
/// and the checker would build that union again after every edit. `T` is one of the global interfaces, or `any` for an
/// unknown selector. `C` and `N` are the names of all that the selectors of an element can lead to, known or not:
/// components and directives. Which directives are in scope is not known. So the type of a component's input decides,
/// then that of any of the directives, and an event of the DOM that is also the output of a directive can be either.
const HELPERS: &str = "\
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
type __VLS_Statics<E> = E extends { statics: infer S } ? S : E extends { type: infer S } ? S : any;
type __VLS_ContextInputs<E> = __VLS_Any<E> extends true ? {} : E extends { context: infer M } ? M : {};
declare function __VLS_contextGuard<T>(): __VLS_Any<__VLS_Entry<T>> extends true ? (directive: any, context: any) => context is any : __VLS_Entry<T> extends { context: object } ? __VLS_Statics<__VLS_Entry<T>> extends { ngTemplateContextGuard: infer G } ? G : (directive: any, context: any) => context is any : (directive: any, context: any) => context is any;
declare function __VLS_contextOf<T>(): <D, X>(guard: (directive: D, context: any) => context is X) => (inputs: { [P in keyof __VLS_ContextInputs<__VLS_Entry<T>>]: __VLS_ContextInputs<__VLS_Entry<T>>[P] extends keyof D ? __VLS_Accepted<D[__VLS_ContextInputs<__VLS_Entry<T>>[P]]> : any }) => X;
declare function __VLS_inputs<T>(): { [P in keyof __VLS_ContextInputs<__VLS_Entry<T>>]: any };
type __VLS_Stop<T, K extends string> = __VLS_Any<__VLS_Entry<T>> extends true ? () => void : __VLS_Statics<__VLS_Entry<T>> extends { [P in `ngTemplateGuard_${K}`]: \"binding\" } ? () => never : () => void;
declare function __VLS_guard<T, K extends string>(): __VLS_Any<__VLS_Entry<T>> extends true ? (directive: any, value: any) => boolean : __VLS_Statics<__VLS_Entry<T>> extends { [P in `ngTemplateGuard_${K}`]: infer G extends (...args: any) => any } ? G : (directive: any, value: any) => boolean;
declare function __VLS_never(): never;
declare const __VLS_shown: boolean;
";

/// The interface with those of all selectors, and the one that a template has instead if it can use classes that only its
/// own file has.
const ROOT: &str = "__VLS_Angular";
const OWN: &str = "__VLS_Own";

/// The types above, for a template with `OWN` or without.
pub fn helpers(has_own: bool) -> Cow<'static, str> {
    if has_own {
        Cow::Owned(HELPERS.replace(&format!("{ROOT} extends"), &format!("{OWN} extends")))
    } else {
        Cow::Borrowed(HELPERS)
    }
}

/// The type a template has for a selector. A name that is not declared would be slower: the checker compares it to every
/// global name, to suggest a similar one.
pub fn lookup(kind: &str, name: &str) -> String {
    format!("__VLS_Lookup<\"{}\">", interface(kind, name))
}

/// The global interface for a template file, to which the script of its component adds the class. It is not a member of
/// `__VLS_Angular`: a project has a thousand of them, and the checker would go through all after every edit.
pub fn template_interface(template: &str) -> String {
    interface("Template", template)
}

/// The template files that a class at the top of a script names in its decorator.
fn templates_of(file: P<SourceFile>, class: P<SyntaxNode>) -> Vec<String> {
    // The component of a test only borrows a template.
    if class.kind() != SyntaxKind::ClassDeclaration || file.file_name().ends_with(".spec.ts") {
        return Vec::new();
    }
    let directory = tspath::get_directory_path(file.file_name());
    let decorators = class.modifier_nodes().iter().filter_map(|&node| decorator(node));
    decorators
        .filter(|(name, _)| *name == "Component")
        .filter_map(|(_, call)| string_option(*call.arguments().first()?, "templateUrl"))
        // Which directory `/` is depends on the build.
        .filter(|url| !url.starts_with('/') && url.strip_suffix(".html").is_some())
        .map(|url| tspath::resolve_path(&directory, &[url]))
        .collect()
}

pub fn templates(file: P<SourceFile>) -> Vec<String> {
    file.statements().nodes().iter().flat_map(|&class| templates_of(file, class)).collect()
}

/// The classes with names and a decorator of Angular. A test can declare one in a function.
pub fn classes(file: P<SourceFile>) -> Vec<P<SyntaxNode>> {
    fn visit(node: P<SyntaxNode>, classes: &mut Vec<P<SyntaxNode>>) {
        classes.extend(is_declared(node).then_some(node));
        node.for_each_child(&mut |child| {
            visit(child, classes);
            false
        });
    }
    fn is_declared(node: P<SyntaxNode>) -> bool {
        let is_angular = |&node: &P<SyntaxNode>| {
            decorator(node).is_some_and(|(name, _)| DECORATORS.contains(&name))
        };
        node.kind() == SyntaxKind::ClassDeclaration
            && node.name().is_some()
            && node.modifier_nodes().iter().any(is_angular)
    }
    let statements = file.statements().nodes();
    let mut classes: Vec<_> =
        statements.iter().copied().filter(|&node| is_declared(node)).collect();
    // Few files have one in a function, and the others need not be read for it.
    let written = DECORATORS
        .iter()
        .map(|name| memchr::memmem::find_iter(file.text().as_bytes(), &format!("@{name}")).count());
    if written.sum::<usize>() > classes.len() {
        classes.clear();
        for &node in statements {
            visit(node, &mut classes);
        }
    }
    classes
}

/// The global interface for a selector: `kind` is `Component`, `Directive` or `Pipe`. That of a file is a `Template`.
pub fn interface(kind: &str, name: &str) -> String {
    let mut result = format!("__VLS_{kind}_");
    for c in name.chars() {
        match c {
            '-' => result.push('_'),
            c if c.is_alphanumeric() => result.push(c),
            c => {
                let _ = write!(result, "${:x}$", c as u32);
            }
        }
    }
    result
}

const DECORATORS: [&str; 4] = ["Component", "Directive", "Pipe", "NgModule"];

/// The names of members in a template and in the class.
#[derive(Default)]
struct Members {
    inputs: Vec<(String, &'static str)>,
    outputs: Vec<(String, &'static str)>,
    /// What inputs take that is not the type of the property, as members of the class like Angular's own
    /// `ngAcceptInputType_name`.
    accepted: String,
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
        let has_modifier = |kind| {
            class.modifiers().is_some_and(|list| list.nodes().iter().any(|m| m.kind() == kind))
        };
        for template in templates_of(file, class) {
            let name = match class.name() {
                _ if has_modifier(SyntaxKind::DefaultKeyword) => "default",
                Some(name) => name.text(),
                None => continue,
            };
            // Of several components with the template, the one in `x.ts` is the owner of `x.html`. Among others the
            // first declaration of the property has its type.
            let is_own = template.strip_suffix(".html") == file.file_name().strip_suffix(".ts");
            let interface = template_interface(&template);
            let module = quoted(&format!("./{module}.js"));
            let class = format!("typeof import({module}).{name}");
            let owner = match (has_modifier(SyntaxKind::ExportKeyword), is_own) {
                // Nothing outside of the module can name it.
                (false, _) => String::new(),
                (true, true) => format!("own: {class}; "),
                (true, false) => format!("other: {class}; "),
            };
            code.push(if code.is_empty() { "declare global {\n" } else { "" });
            // The program is only built again if the imports of a file change, so the template is one.
            let _ = writeln!(
                code.text,
                "interface {interface} {{ {owner}file: import({}) }}",
                quoted(&template),
            );
        }
        if class.kind() != SyntaxKind::ClassDeclaration || !has_modifier(SyntaxKind::ExportKeyword)
        {
            continue;
        }
        let Some(name) = class.name() else {
            continue;
        };
        let is_default = has_modifier(SyntaxKind::DefaultKeyword);
        // See `angular::generate`.
        let module = quoted(&format!("./{module}.js"));
        let export = if is_default { "default" } else { name.text() };
        push_decorated(code, file, class, ROOT, &format!("import({module}).{export}"));
    }
}

/// Adds a class with a name to the interfaces of its selectors, see `push_class`. `class_type` is the type of the class.
fn push_decorated(
    code: &mut Code,
    file: P<SourceFile>,
    class: P<SyntaxNode>,
    root: &str,
    class_type: &str,
) {
    let Some(name) = class.name() else {
        return;
    };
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
        let is_generic = !class.type_parameters().is_empty();
        let context = context_inputs(class, || self::members(file, class, class_type).inputs);
        let members =
            if is_generic { Members::default() } else { members(file, class, class_type) };
        let mut types = format!("type: typeof {class_type}");
        if !members.accepted.is_empty() {
            let _ = write!(types, "; statics: typeof {class_type} & {{ {}}}", members.accepted);
        }
        push_class(code, file, name, root, &interfaces, &types, &members, context.as_deref());
    }
}

/// The classes of the file that the template of a component can use and that other files cannot name.
pub fn own_classes(
    file: P<SourceFile>,
    component: P<SyntaxNode>,
    classes: &[P<SyntaxNode>],
) -> Vec<P<SyntaxNode>> {
    let is_exported = |class: P<SyntaxNode>| {
        class.modifier_nodes().iter().any(|node| node.kind() == SyntaxKind::ExportKeyword)
    };
    if classes.iter().all(|&class| is_exported(class)) {
        return Vec::new();
    }
    let value = |name| option(options_of(component, "Component")?, name);
    let mut names = Vec::new();
    let mut is_any = false;
    if let Some(imports) = value("imports") {
        identifiers(imports, &mut names);
    } else if value("standalone").is_none_or(|value| value.kind() != SyntaxKind::TrueKeyword) {
        if let Some(scope) = component.parent() {
            declared_with(scope, component, &mut names);
        }
        // Something else can declare it. Without `standalone`, which version of Angular it is says whether that can be.
        let can_be_declared =
            value("standalone").is_some() || !is_exported(component) && !is_listed(file, component);
        is_any = names.is_empty() && can_be_declared;
    }
    // Where the template can name classes of the file, from the nearest.
    let scopes = || std::iter::successors(component.parent(), |node| node.parent());
    let mut at = 0;
    while let Some(&name) = names.get(at) {
        at += 1;
        let mut more = Vec::new();
        if let Some(list) = scopes().find_map(|scope| list_of(scope, name)) {
            identifiers(list, &mut more);
        }
        more.retain(|name| !names.contains(name));
        names.append(&mut more);
    }
    let mut own: Vec<P<SyntaxNode>> = Vec::new();
    for scope in scopes() {
        for &class in classes.iter().filter(|class| class.parent() == Some(scope)) {
            let name = class.name().map_or("", |name| name.text());
            let is_usable = class == component || is_any || names.contains(&name);
            let is_hidden =
                own.iter().any(|own| own.name().is_some_and(|other| other.text() == name));
            if is_usable && !is_hidden && options_of(class, "NgModule").is_none() {
                own.push(class);
            }
        }
    }
    own.retain(|&class| !is_exported(class));
    // Few templates have their own component in them.
    if own == [component] && !has_own_selector(file, component) {
        own.clear();
    }
    own
}

/// The object in the decorator of a class.
fn options_of(class: P<SyntaxNode>, name: &str) -> Option<P<SyntaxNode>> {
    let mut decorators = class.modifier_nodes().iter().filter_map(|&node| decorator(node));
    decorators.find(|(own, _)| *own == name)?.1.arguments().first().copied()
}

/// Whether the selector of a component is anywhere else in the file.
fn has_own_selector(file: P<SourceFile>, component: P<SyntaxNode>) -> bool {
    let selector =
        options_of(component, "Component").and_then(|own| string_option(own, "selector"));
    selector.unwrap_or_default().split(',').any(|part| {
        let name = part.trim().trim_matches(['[', ']']);
        !name.is_empty() && file.text().matches(name).count() > 1
    })
}

/// Whether the file exports a class in a list: `export { Host }`.
fn is_listed(file: P<SourceFile>, class: P<SyntaxNode>) -> bool {
    file.statements().nodes().iter().any(|statement| {
        statement.kind() == SyntaxKind::ExportDeclaration
            && statement.module_specifier().is_none()
            && statement.as_export_declaration().export_clause.is_some_and(|clause| {
                clause.kind() == SyntaxKind::NamedExports
                    && clause.elements().iter().any(|own| {
                        let name = own.property_name().or(own.name());
                        name.and_then(name_text) == class.name().and_then(name_text)
                    })
            })
    })
}

/// What a name in `imports` stands for, if `scope` declares it: the `exports` of a module, or a constant.
fn list_of(scope: P<SyntaxNode>, name: &str) -> Option<P<SyntaxNode>> {
    let is_name = |node: P<SyntaxNode>| node.name().and_then(name_text) == Some(name);
    let mut found = None;
    scope.for_each_child(&mut |node| {
        if node.kind() == SyntaxKind::ClassDeclaration && is_name(node) {
            found = options_of(node, "NgModule").and_then(|options| option(options, "exports"));
        } else if node.kind() == SyntaxKind::VariableStatement {
            let list = node.as_variable_statement().declaration_list;
            let declared = list.as_variable_declaration_list().declarations.nodes();
            let declared = declared.iter().find(|&&declared| is_name(declared));
            found = declared.and_then(|declared| declared.initializer());
        }
        found.is_some()
    });
    found
}

/// The names in a list: `[A, ui.B, forwardRef(() => C)]` has `A`, `ui` and `C`, as `B` is not a name of the file.
fn identifiers(node: P<SyntaxNode>, names: &mut Vec<&'static str>) {
    match node.kind() {
        SyntaxKind::Identifier => names.push(node.text()),
        SyntaxKind::PropertyAccessExpression => {
            if let Some(object) = node.expression() {
                identifiers(object, names);
            }
        }
        _ => {
            node.for_each_child(&mut |child| {
                identifiers(child, names);
                false
            });
        }
    }
}

/// The names in `declarations` and `imports` of the modules and test beds that declare a component.
fn declared_with(node: P<SyntaxNode>, component: P<SyntaxNode>, names: &mut Vec<&'static str>) {
    if node.kind() == SyntaxKind::ObjectLiteralExpression
        && let Some(declarations) = option(node, "declarations")
    {
        let mut own = Vec::new();
        identifiers(declarations, &mut own);
        if component.name().is_some_and(|name| own.contains(&name.text())) {
            names.append(&mut own);
            if let Some(imports) = option(node, "imports") {
                identifiers(imports, names);
            }
        }
    }
    node.for_each_child(&mut |child| {
        declared_with(child, component, names);
        false
    });
}

/// Declares `OWN`: `ROOT`, but with the classes of `own_classes` in place of those that have the same selectors. The text
/// has each by the name that `own_name` gives its position.
pub fn push_own(code: &mut Code, file: P<SourceFile>, classes: &[P<SyntaxNode>]) {
    code.push(&format!("interface {OWN} extends {ROOT} {{}}\n"));
    for (i, &class) in classes.iter().enumerate() {
        push_decorated(code, file, class, OWN, &own_name(i));
    }
}

pub fn own_name(position: usize) -> String {
    format!("{OWN}{position}")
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
        let members = Members {
            inputs: known(*inputs, false),
            outputs: known(*outputs, true),
            accepted: String::new(),
        };
        // The template does not say what the parameters of a generic class are.
        let parameters = match class.type_parameters().len() {
            0 => String::new(),
            count => format!("<{}>", vec!["any"; count].join(", ")),
        };
        let module = quoted(&module);
        let types = format!(
            "type: abstract new () => import({module}).{exported}{parameters}; statics: typeof import({module}).{exported}"
        );
        let context = context_inputs(class, || {
            let members =
                compiled_members(*inputs).into_iter().map(|(public, member, _)| (public, member));
            members.filter(|(_, member)| !is_accepting(class, member)).collect()
        });
        push_class(code, file, name, ROOT, &interfaces, &types, &members, context.as_deref());
    }
    Some(())
}

/// Whether an input takes other types than the member has.
fn is_accepting(class: P<SyntaxNode>, member: &str) -> bool {
    let accepted = format!("ngAcceptInputType_{member}");
    class.members().iter().any(|node| node.name().and_then(name_text) == Some(accepted.as_str()))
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
pub const HTML_ATTRIBUTES: [&str; 42] = [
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
    let text = |node| text_of(file, node);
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

fn text_of(file: P<SourceFile>, node: P<SyntaxNode>) -> &'static str {
    let end = node.end().source_offset().unwrap_or_default() as usize;
    &file.text()[get_token_pos_of_node(node, file, false) as usize..end]
}

/// What an input of the project takes, if that is not the type of its property.
fn accepted_type(
    file: P<SourceFile>,
    class: P<SyntaxNode>,
    member: &str,
    class_type: &str,
) -> Option<String> {
    let accepted = format!("ngAcceptInputType_{member}");
    let mut getter = None;
    let mut setter = None;
    for &node in class.members() {
        let Some(name) = node.name().and_then(name_text) else {
            continue;
        };
        if name == accepted {
            return Some(format!("(typeof {class_type})[{}]", quoted(name)));
        }
        if name == member && node.kind() == SyntaxKind::SetAccessor {
            setter = node.parameters().first().and_then(|value| value.type_node());
        } else if name == member && node.kind() == SyntaxKind::GetAccessor {
            getter = node.type_node();
        }
    }
    let (getter, setter) = (getter?, setter?);
    if is_closed(setter) {
        return Some(text_of(file, setter).to_string());
    }
    let parts = |node: P<SyntaxNode>| match node.kind() {
        SyntaxKind::UnionType => node.as_union_type_node().types().nodes().to_vec(),
        _ => vec![node],
    };
    let known: Vec<_> = parts(getter).into_iter().map(|part| text_of(file, part)).collect();
    let mut accepted = format!("{class_type}[{}]", quoted(member));
    for part in parts(setter) {
        let text = text_of(file, part);
        if known.contains(&text) {
            continue;
        }
        if is_closed(part) {
            let _ = write!(accepted, " | ({text})");
        } else if !is_object(part) {
            // A name is only known in its module, and can stand for strings.
            accepted.push_str(" | string");
        }
    }
    Some(accepted)
}

/// Whether no string is of this type.
fn is_object(node: P<SyntaxNode>) -> bool {
    match node.kind() {
        SyntaxKind::ArrayType
        | SyntaxKind::TupleType
        | SyntaxKind::TypeLiteral
        | SyntaxKind::FunctionType => true,
        SyntaxKind::TypeOperator => {
            node.as_type_operator_node().operator == SyntaxKind::ReadonlyKeyword
        }
        SyntaxKind::TypeReference => {
            is_array_name(node.as_type_reference_node().type_name().text())
        }
        _ => false,
    }
}

fn is_array_name(name: &str) -> bool {
    matches!(name, "Array" | "ReadonlyArray")
}

/// Whether a type has no names but those of arrays, so that it means the same in another module.
fn is_closed(node: P<SyntaxNode>) -> bool {
    let is_known = match node.kind() {
        SyntaxKind::Identifier => is_array_name(node.text()),
        kind => matches!(
            kind,
            SyntaxKind::StringKeyword
                | SyntaxKind::NumberKeyword
                | SyntaxKind::BooleanKeyword
                | SyntaxKind::BigIntKeyword
                | SyntaxKind::ObjectKeyword
                | SyntaxKind::SymbolKeyword
                | SyntaxKind::UndefinedKeyword
                | SyntaxKind::UnknownKeyword
                | SyntaxKind::AnyKeyword
                | SyntaxKind::NullKeyword
                | SyntaxKind::TrueKeyword
                | SyntaxKind::FalseKeyword
                | SyntaxKind::StringLiteral
                | SyntaxKind::NumericLiteral
                | SyntaxKind::LiteralType
                | SyntaxKind::UnionType
                | SyntaxKind::ParenthesizedType
                | SyntaxKind::ArrayType
                | SyntaxKind::TypeOperator
                | SyntaxKind::TypeReference
        ),
    };
    is_known && !node.for_each_child(&mut |child| !is_closed(child))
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

/// Adds a class to the interfaces of its selectors, and those to the interface `root`. `types` are the members that say what it is.
fn push_class(
    code: &mut Code,
    file: P<SourceFile>,
    name: P<SyntaxNode>,
    root: &str,
    interfaces: &[String],
    types: &str,
    members: &Members,
    context: Option<&[(String, &'static str)]>,
) {
    let end = name.end().source_offset().unwrap_or_default() as usize;
    let span = Span::new(end - name.text().len().min(end), end);
    for interface in interfaces {
        code.push(if code.is_empty() { "declare global {\n" } else { "" });
        let _ = write!(
            code.text,
            "interface {root} {{ {interface}: {interface} }}\ninterface {interface} {{\n"
        );
        // Every declaration has this one, so that the selector leads to all of them.
        code.mapped("tag", span, Kind::ATOM, Feature::Definition);
        let key = quoted(&format!("{}#{}", file.file_name(), name.text()));
        let _ = write!(code.text, ": true;\n{key}: {{ {types}; inputs: {{");
        push_members(code, &members.inputs);
        code.push(" }; outputs: {");
        push_members(code, &members.outputs);
        code.push(" }");
        if let Some(inputs) = context {
            code.push("; context: {");
            push_members(code, inputs);
            code.push(" }");
        }
        code.push(" };\n}\n");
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
pub fn decorator(node: P<SyntaxNode>) -> Option<(&'static str, P<SyntaxNode>)> {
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

pub fn option(options: P<SyntaxNode>, name: &str) -> Option<P<SyntaxNode>> {
    property(options, name)
        .filter(|property| property.kind() == SyntaxKind::PropertyAssignment)?
        .initializer()
}

/// Can be `{ name }`, too, whose value is written elsewhere.
fn property(options: P<SyntaxNode>, name: &str) -> Option<P<SyntaxNode>> {
    if options.kind() != SyntaxKind::ObjectLiteralExpression {
        return None;
    }
    let mut properties = options.properties().iter().copied();
    properties.find(|property| property.name().and_then(name_text) == Some(name))
}

pub fn string_option(options: P<SyntaxNode>, name: &str) -> Option<&'static str> {
    option(options, name)
        .map(bare)
        .filter(|&value| ast::is_string_literal_like(value))
        .map(|v| v.text())
}

/// The inputs that the context of a structural directive can depend on, if its class says which type that has. None, too,
/// if there can be a type parameter that the inputs known here do not tell: one of a base class, or one that no
/// input is about. Inputs with a transform tell none, in Angular either.
fn context_inputs(
    class: P<SyntaxNode>,
    inputs: impl FnOnce() -> Vec<(String, &'static str)>,
) -> Option<Vec<(String, &'static str)>> {
    let has_guard = class.members().iter().any(|member| {
        member.kind() == SyntaxKind::MethodDeclaration
            && member.name().is_some_and(|name| {
                name.kind() == SyntaxKind::Identifier && name.text() == "ngTemplateContextGuard"
            })
    });
    let inputs = has_guard.then(inputs)?;
    let is_told = |parameter: &str| {
        class.members().iter().any(|&member| {
            let is_input = member
                .name()
                .and_then(ast::try_get_text_of_property_name)
                .is_some_and(|name| inputs.iter().any(|&(_, input)| input == name));
            is_input
                && ast::get_source_file_of_node(member).is_some_and(|file| {
                    let start = get_token_pos_of_node(member, file, false) as usize;
                    let end = member.end().source_offset().unwrap_or_default() as usize;
                    mentions(&file.text()[start..end], parameter)
                })
        })
    };
    let is_known = class.type_parameters().is_empty()
        || ast::get_class_extends_heritage_element(class).is_none()
            && class
                .type_parameters()
                .iter()
                .all(|parameter| parameter.name().is_some_and(|name| is_told(name.text())));
    is_known.then_some(inputs)
}

/// Without parentheses and `as const`.
fn bare(node: P<SyntaxNode>) -> P<SyntaxNode> {
    ast::skip_outer_expressions(node, ast::OuterExpressionKinds::All)
}

/// The name for templates, unless the options give one that is not written there.
fn public_name(options: Option<P<SyntaxNode>>, name: &'static str) -> Option<&'static str> {
    match options.filter(|&options| property(options, "alias").is_some()) {
        Some(options) => string_option(options, "alias"),
        None => Some(name),
    }
}

fn members(file: P<SourceFile>, class: P<SyntaxNode>, class_type: &str) -> Members {
    let mut result = Members::default();
    for &member in class.members() {
        let is_property = matches!(
            member.kind(),
            SyntaxKind::PropertyDeclaration | SyntaxKind::GetAccessor | SyntaxKind::SetAccessor
        );
        let Some(name) = member.name().filter(|_| is_property).and_then(name_text) else {
            continue;
        };
        for (decorator, call) in member.modifier_nodes().iter().filter_map(|&node| decorator(node))
        {
            let argument = call.arguments().first().copied().map(bare);
            let public = match argument.filter(|&argument| ast::is_string_literal_like(argument)) {
                Some(alias) => Some(alias.text()),
                None => public_name(argument, name),
            };
            let Some(public) = public.map(str::to_string) else {
                continue;
            };
            match decorator {
                "Input" => {
                    let is_written = argument.is_none_or(|argument| {
                        ast::is_string_literal_like(argument)
                            || argument.kind() == SyntaxKind::ObjectLiteralExpression
                                && argument
                                    .properties()
                                    .iter()
                                    .all(|property| property.kind() != SyntaxKind::SpreadAssignment)
                    });
                    let accepted = match argument.and_then(|a| property(a, "transform")) {
                        // A transform takes other types than the member has.
                        Some(_) => {
                            let declared = argument
                                .and_then(|argument| option(argument, "transform"))
                                .filter(|value| value.kind() == SyntaxKind::ArrowFunction)
                                .and_then(|value| value.parameters().first()?.type_node())
                                .filter(|&declared| is_closed(declared));
                            Some(declared.map_or("any", |node| text_of(file, node)).to_string())
                        }
                        None if is_written => accepted_type(file, class, name, class_type),
                        // Options from elsewhere can have a transform.
                        None => Some("any".to_string()),
                    };
                    if let Some(accepted) = accepted {
                        let key = quoted(&format!("ngAcceptInputType_{name}"));
                        let _ = write!(result.accepted, "{key}: {accepted}; ");
                    }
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
        let Some(public) = public_name(call.arguments().last().copied(), name) else {
            continue;
        };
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
