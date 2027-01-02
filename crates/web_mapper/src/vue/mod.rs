//! Vue components.
//!
//! The generated module has the template as a function that is never called, then the component's type, then the script
//! as it is; with `<script setup>`, any other script comes before all of it. Statements the parser cannot make sense of while a script is being written so leave the
//! template alone.
//!
//! A name in the template appears twice: as a property of the component, whose type has references unwrapped, and in a
//! list that uses the script's variable itself. Features that need a type look at the first, features that look for
//! the declaration or other uses at the second.

pub mod events;
mod markup;
mod script;
mod template;

use std::fmt::Write as _;

use memchr::memmem;
use rustc_hash::{FxHashMap, FxHashSet};
use tsrs_ast::Kind as SyntaxKind;
use tsrs_core::{ScriptKind, tspath};
use tsrs_spanmap::{Feature, Kind};
use web_syntax::css::{self, Dialect};
use web_syntax::{NameKind, Role};

use crate::code::{Code, Edit, LINK, Piece, Span, script_kind};
use crate::expression::{camelize, capitalize, is_identifier, quoted};
use crate::scope::free_names;
use crate::{Output, with_syntax_tree};
pub use markup::is_native;
use markup::{Generator, RefTarget};
use script::{Blocks, Script};
use template::Element;

/// What precedes a name of the component.
const CONTEXT: &str = "__VLS_ctx.";

/// Names a template can use besides the component's own.
const GLOBALS: &str = " Infinity undefined NaN isFinite isNaN parseFloat parseInt decodeURI decodeURIComponent \
encodeURI encodeURIComponent Math Number Date Array Object Boolean String RegExp Map Set JSON Intl BigInt console \
Error Symbol arguments ";

const HELPERS: &str = "\
type __VLS_Any<T> = 0 extends 1 & T ? true : false;
declare const __VLS_native: { [K in keyof import(\"vue\").NativeElements]: (props: import(\"vue\").NativeElements[K] & Record<string, unknown>) => void } & Record<string, (props: Record<string, any>) => void>;
declare function __VLS_unknown(props: Record<string, any>): any;
declare function __VLS_same<T>(props: T): T;
type __VLS_Vue = typeof import(\"vue\");
type __VLS_IsVue2 = __VLS_Any<__VLS_Vue> extends true ? false : __VLS_Vue extends { default: { extend: any; filter: any } } ? true : false;
type __VLS_Define = __VLS_Any<__VLS_Vue> extends true ? any : __VLS_Vue extends { defineComponent: infer D } ? D : __VLS_Vue extends { default: { extend: infer D } } ? D : any;
type __VLS_Rest = __VLS_IsVue2 extends true ? { [name: string]: unknown; [event: `on${string}`]: ((...args: any[]) => any) | {} | null | undefined } : Record<string, unknown>;
declare function __VLS_filter<T>(filter: T): __VLS_Any<T> extends true ? (...args: any[]) => any : T extends (...args: any) => any ? T : (...args: any[]) => number;
type __VLS_InstanceOf<T> = T extends new (...args: any) => infer I ? I : never;
declare function __VLS_declared<T extends import(\"vue\").ComponentPropsOptions>(options: T): T;
type __VLS_PublicOptions<T> = { [K in keyof T]: T[K] extends { type: BooleanConstructor } ? T[K] : T[K] extends { required: true; default: any } ? Omit<T[K], \"required\"> : T[K] };
type __VLS_ElementOf<K extends string> = K extends keyof HTMLElementTagNameMap ? HTMLElementTagNameMap[K] : K extends keyof SVGElementTagNameMap ? SVGElementTagNameMap[K] : Element;
type __VLS_RefOf<T> = __VLS_Any<T> extends true ? any : T extends new (...args: any) => infer I ? I : T extends (props: any, context: any, expose: infer E, ...rest: any) => infer R ? __VLS_Any<E> extends true ? R : NonNullable<E> extends (exposed: infer X) => any ? X : any : any;
type __VLS_PropsOf<I> = __VLS_IsVue2 extends true ? {} : I extends { $props: infer P } ? P : {};
declare function __VLS_use<T>(component: T): __VLS_Any<T> extends true ? (props: Record<string, any>) => any : [T] extends [new (...args: any) => any] ? (props: __VLS_PropsOf<__VLS_InstanceOf<T>> & __VLS_Rest) => __VLS_InstanceOf<T> : [T] extends [() => any] ? (props: {}) => ReturnType<T> : [T] extends [(...args: any) => any] ? T : (props: Record<string, any>) => any;
declare function __VLS_slot<T, K extends string>(component: T, name: K): T extends { $slots: infer S } ? K extends keyof S ? NonNullable<S[K]> extends (props: infer P, ...args: any) => any ? P : any : any : any;
type __VLS_Each<T> = __VLS_Any<T> extends true ? any : T extends number ? [number, number] : T extends Iterable<infer U> ? [U, number] : [T[keyof T], Extract<keyof T, string>, number];
declare function __VLS_each<T>(source: T): __VLS_Each<NonNullable<T>>[];
type __VLS_Global<K extends string, L extends string> = K extends keyof import(\"vue\").GlobalComponents ? import(\"vue\").GlobalComponents[K] : L extends keyof import(\"vue\").GlobalComponents ? import(\"vue\").GlobalComponents[L] : any;
type __VLS_Overloads<T, P = unknown> = T extends (...args: infer A) => infer R ? P extends T ? never : __VLS_Overloads<P & T, P & ((...args: A) => R) & Pick<T, keyof T>> | A : never;
type __VLS_CallEmits<A> = { [E in A as E extends [infer N extends string, ...any] ? N : never]: E extends [any, ...infer V] ? (...args: V) => any : never };
type __VLS_EmitsOf<T> = T extends (...args: any) => any ? __VLS_CallEmits<__VLS_Overloads<(() => never) & T>> : import(\"vue\").ShortEmitsToObject<T>;
type __VLS_PublicProps = import(\"vue\").VNodeProps & import(\"vue\").AllowedComponentProps & import(\"vue\").ComponentCustomProps;
type __VLS_Instance<P, E extends import(\"vue\").EmitsOptions> = import(\"vue\").ComponentPublicInstance<P, {}, {}, {}, {}, E, __VLS_PublicProps & import(\"vue\").EmitsToProps<E>>;
";

pub fn generate(file_name: &str, source: &str) -> Output {
    let blocks = template::parse(source);
    let block = |name: &str| blocks.iter().find(|block| block.tag.text(source) == name);
    let scripts = Blocks::find(&blocks, source);
    let lang = scripts.lang(source);

    let mut generator = Generator::new(source);
    generator.setup = scripts.setup.map_or("", |script| script.content.text(source));
    generator.code.push(HELPERS);
    // Setup can use what the other script declares, which runs first.
    let push_normal =
        |code: &mut Code| scripts.normal.map(|script| push_script(code, source, script));
    let first = if scripts.setup.is_some() { push_normal(&mut generator.code) } else { None };
    let component = generator.code.len();
    generator.code.push("function __VLS_template() {\n");
    // At the start of a name the preceding expression segment also maps the cursor.
    // Put the links to script bindings first so rename finds the identifier.
    let links = generator.code.len();
    generator.code.push(";\n");
    if let Some(template) = block("template") {
        generator.nodes(&template.children);
    }
    for style in blocks.iter().filter(|block| block.tag.text(source) == "style") {
        style_expressions(&mut generator, style);
    }
    generator.code.push("return {} as {");
    let mut slot_names = FxHashSet::default();
    for slot in std::mem::take(&mut generator.slots) {
        // Branches can have a slot with the same name each.
        generator.code.push(if slot_names.insert(slot.name.clone()) { " " } else { " } & { " });
        match slot.span {
            Some(span) if quoted(&slot.name).len() == slot.name.len() + 2 => {
                // Without quotes the name is all of the declaration's name, which a definition leads to.
                let quote = if is_identifier(&slot.name) { "" } else { "\"" };
                generator.code.push(quote);
                generator.code.mapped(&slot.name, span, Kind::VERBATIM, LINK);
                generator.code.push(quote);
            }
            _ => generator.code.push(&quoted(&slot.name)),
        }
        let _ = write!(generator.code.text, "?: (props: typeof {}) => any;", slot.variable);
    }
    generator.code.push(" };\n}\n");
    let types = generator.code.len();

    let setup = scripts.setup.map(|script| push_script(&mut generator.code, source, script));
    let setup_end = generator.code.len();
    let normal = if scripts.setup.is_some() { first } else { push_normal(&mut generator.code) };

    // The builds of version 2 take JSX in scripts of JavaScript.
    let has_jsx = lang == "js"
        && [scripts.normal, scripts.setup].iter().flatten().any(|script| {
            let text = script.content.text(source);
            text.contains("/>") || text.contains("</")
        });
    let extension = if has_jsx || matches!(lang, "tsx" | "jsx") { ".tsx" } else { ".ts" };
    let script_kind = if extension == ".tsx" { ScriptKind::TSX } else { ScriptKind::TS };
    let Generator { code, expressions, tags, refs, directives, has_filters, .. } = generator;

    let edits = with_syntax_tree(file_name, &code.text, extension, script_kind, |file| {
        let mut script =
            Script::analyze(file, &code, normal, setup, scripts.generic(source).is_some());
        let mut edits = Vec::new();
        let mut links_text: Vec<Piece> = vec![Piece::Text("[".to_string())];
        let mut link = |text: &str, span: Span, is_shorthand: bool, features: Feature| {
            // In the same form, so that renaming adds the key.
            let (open, close) = if is_shorthand { ("{ ", " }, ") } else { ("", ", ") };
            links_text.push(Piece::Text(open.to_string()));
            links_text.push(Piece::Source {
                text: text.to_string(),
                span,
                kind: if span.text(source) == text { Kind::VERBATIM } else { Kind::ALIAS },
                features,
            });
            links_text.push(Piece::Text(close.to_string()));
        };

        let mut globals = Vec::new();
        let mut used = Vec::new();
        let template = file.statements().nodes().iter().copied().find(|statement| {
            statement.kind() == SyntaxKind::FunctionDeclaration
                && statement.name().is_some_and(|name| name.text() == "__VLS_template")
        });
        if let Some(body) = template.and_then(|template| template.body()) {
            free_names(body, &mut |free| {
                let name = free.node.text();
                let end = free.node.end().source_offset().unwrap_or_default();
                let start = end - (name.len() as u32).min(end);
                let index = expressions.partition_point(|expression| expression.end < end);
                let is_written = expressions.get(index).is_some_and(|e| e.start <= start);
                let is_own = script.has(name);
                if !is_written || !is_own && GLOBALS.split_ascii_whitespace().any(|g| g == name) {
                    return;
                }
                if is_own {
                    used.push(name.to_string());
                }
                let mut pieces = Vec::new();
                if free.is_shorthand {
                    pieces.push(Piece::Text(format!("{name}: ")));
                }
                let Some((span, features)) = code.source_of(start, end) else {
                    pieces.push(Piece::Text(format!("{CONTEXT}{name}")));
                    edits.push(Edit { start, end, pieces });
                    return;
                };
                if is_own {
                    link(name, span, free.is_shorthand, LINK);
                }
                // A problem with the whole expression starts here.
                pieces.push(Piece::Source {
                    text: CONTEXT.to_string(),
                    span: Span { start: span.start, end: span.start },
                    kind: Kind::ATOM,
                    features: Feature::None,
                });
                pieces.push(Piece::Source {
                    text: name.to_string(),
                    span,
                    kind: Kind::VERBATIM,
                    features: if is_own { features.difference(LINK) } else { features },
                });
                edits.push(Edit { start, end, pieces });
            });
        }
        let mut tag_types = Vec::with_capacity(tags.len());
        for tag in &tags {
            let text = tag.span.text(source);
            let camel = camelize(text);
            let candidates = [text.to_string(), camel.clone(), capitalize(&camel)];
            let own = candidates.iter().find(|name| {
                let first = name.split('.').next().unwrap_or_default();
                script.has(first) && !script.ref_variables.contains(&first)
                    || script.components.contains(name)
            });
            let pieces = if let Some(own) = own {
                tag_types.push(format!("typeof {own}"));
                let is_same = own == text;
                if let Some(close) = tag.close {
                    link(own, close, false, LINK | Feature::Hover);
                }
                vec![Piece::Source {
                    text: own.clone(),
                    span: tag.span,
                    kind: if is_same { Kind::VERBATIM } else { Kind::ALIAS },
                    // The language server writes a new name in the same form.
                    features: Feature::All,
                }]
            } else if capitalize(&camel) == own_name(file_name) {
                tag_types.push("__VLS_Component".to_string());
                vec![Piece::Text("{} as __VLS_Component".to_string())]
            } else {
                // Those that are registered for all, such as the router's, lead to where their package declares them.
                let name = capitalize(&camel);
                globals.push(Piece::Text(
                    "({} as import(\"vue\").GlobalComponents & Record<string, any>)[\"".to_string(),
                ));
                globals.push(Piece::Source {
                    kind: if name == text { Kind::VERBATIM } else { Kind::ALIAS },
                    text: name,
                    span: tag.span,
                    features: Feature::Definition | Feature::TypeDefinition,
                });
                globals.push(Piece::Text("\"], ".to_string()));
                let global =
                    format!("__VLS_Global<{}, {}>", quoted(&capitalize(&camel)), quoted(text));
                let value = Piece::Text(format!("{{}} as {global}"));
                tag_types.push(global);
                vec![value]
            };
            edits.push(Edit { start: tag.start, end: tag.end, pieces });
        }
        let mut ref_types: FxHashMap<&str, String> = FxHashMap::default();
        for element in &refs {
            let mut target = match element.target {
                RefTarget::Native(tag) => format!("__VLS_ElementOf<{}>", quoted(tag)),
                RefTarget::Component(tag) => format!("__VLS_RefOf<{}> | null", tag_types[tag]),
                RefTarget::Unknown => "any".to_string(),
            };
            if element.is_repeated {
                target = format!("({target})[]");
            }
            let all = ref_types.entry(element.name).or_default();
            if !all.is_empty() {
                all.push_str(" | ");
            }
            all.push_str(&target);
        }
        for (name, at) in &script.template_refs {
            if let Some(target) = ref_types.get(name) {
                let pieces = vec![Piece::Text(format!("<{target}>"))];
                edits.push(Edit { start: *at, end: *at, pieces });
            }
        }
        links_text.append(&mut globals);
        links_text.push(Piece::Text("]".to_string()));
        edits.push(Edit { start: links, end: links, pieces: links_text });
        script.used.extend(used);
        script.used.extend(directives);
        script.style_modules = style_modules(&blocks, source);
        let mut declarations = script.declarations();
        declarations.insert(0, Piece::Text("const __VLS_ctx = {} as __VLS_Names;\n".to_string()));
        if has_filters {
            // In version 3 a `|` is an operator, and what follows it a name like others.
            let own = script.filters.as_deref().unwrap_or("{}");
            declarations.insert(0, Piece::Text(format!(
                "const __VLS_filters = {{}} as __VLS_IsVue2 extends true ? {own} & Record<string, any> : __VLS_Names;\n"
            )));
        }
        edits.push(Edit { start: types, end: types, pieces: declarations });
        if let Some(generic) = scripts.generic(source) {
            let (start, end) = script.generic_wrapper(source, generic, &code);
            edits.insert(0, Edit { start: component, end: component, pieces: start });
            edits.push(Edit { start: setup_end, end: setup_end, pieces: end });
        }
        edits.extend(script.edits);
        edits
    });
    Output {
        code: code.edited(edits).without_unused(HELPERS.len()),
        extension,
        is_checked: matches!(lang, "ts" | "tsx") || lang.is_empty(),
        scripts: Vec::new(),
    }
}

/// The name a file's own component has in its template.
fn own_name(file_name: &str) -> String {
    let base = tspath::get_base_file_name(file_name);
    capitalize(&camelize(base.split('.').next().unwrap_or_default()))
}

fn push_script(code: &mut Code, source: &str, script: &Element) -> (u32, u32) {
    let start = code.len();
    code.script(source, script.content, script_kind(script.value(source, "lang")));
    let end = code.len();
    code.push("\n;\n");
    (start, end)
}

/// The names and types of the `<style module>` blocks.
fn style_modules(blocks: &[Element], source: &str) -> Vec<(String, String)> {
    let styles = blocks.iter().filter(|block| block.tag.text(source) == "style");
    styles
        .filter_map(|style| {
            let module = style.attribute(source, "module")?;
            let name = module.value.map_or("", |name| name.text(source));
            // Any other class is a string, too, as in vue-tsc.
            let mut classes = "Record<string, string> & {".to_string();
            let dialect = Dialect::from_extension(style.value(source, "lang").unwrap_or("css"));
            let facts =
                dialect.map(|dialect| css::parse(style.content.text(source), dialect).facts);
            let mut seen = FxHashSet::default();
            for fact in facts.iter().flatten() {
                let is_class = fact.kind == NameKind::Class && fact.role == Role::Definition;
                if is_class && seen.insert(&fact.name) {
                    let _ = write!(classes, " {}: string;", quoted(&fact.name));
                }
            }
            classes.push_str(" }");
            Some((if name.is_empty() { "$style" } else { name }.to_string(), classes))
        })
        .collect()
}

/// `color: v-bind(name)`
fn style_expressions(generator: &mut Generator, style: &Element) {
    const CALL: &str = "v-bind(";
    let source = generator.source;
    let content = style.content.text(source);
    let mut pos = 0;
    while let Some(found) = memmem::find(&content.as_bytes()[pos..], CALL.as_bytes()) {
        let start = pos + found + CALL.len();
        let mut depth = 1;
        let length = content[start..].find(|c| {
            depth += match c {
                '(' => 1,
                ')' => -1,
                _ => 0,
            };
            depth == 0
        });
        let Some(length) = length else {
            break;
        };
        let base = style.content.start as usize;
        let mut span = Span::new(base + start, base + start + length).trimmed(source);
        let text = span.text(source);
        if text.len() > 1 && text.starts_with(['"', '\'']) && text.ends_with(&text[..1]) {
            span = Span { start: span.start + 1, end: span.end - 1 };
        }
        generator.expression(span);
        generator.code.push(";\n");
        pos = start + length;
    }
}

/// Whether text can be a property name without quotes.
fn property_key(name: &str) -> String {
    if is_identifier(name) { name.to_string() } else { quoted(name) }
}
