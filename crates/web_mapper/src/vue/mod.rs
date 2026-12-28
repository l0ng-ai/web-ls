//! Vue components.
//!
//! The generated module has the template first, as a function that is never called, then the component's type, then the
//! scripts as they are. Statements the parser cannot make sense of while a script is being written so leave the
//! template alone.
//!
//! A name in the template appears twice: as a property of the component, whose type has references unwrapped, and in a
//! list that uses the script's variable itself. Features that need a type look at the first, features that look for
//! the declaration or other uses at the second.

mod markup;
mod script;
mod template;

use std::fmt::Write as _;

use memchr::memmem;
use tsrs_ast::{self as ast, Kind as SyntaxKind, SourceFileParseOptions};
use tsrs_core::arena::Region;
use tsrs_core::{ScriptKind, tspath};
use tsrs_spanmap::{Feature, Kind};

use crate::code::{Code, Edit, LINK, Piece, Span};
use crate::expression::{camelize, capitalize, is_identifier, quoted};
use crate::scope::free_names;
use markup::Generator;
use script::{Blocks, Script};
use template::Element;

pub struct Output {
    pub code: Code,
    pub extension: &'static str,
    /// Whether the component is written in TypeScript, so that its types are checked.
    pub is_checked: bool,
}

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
declare function __VLS_use<T>(component: T): __VLS_Any<T> extends true ? (props: Record<string, any>) => any : T extends new (...args: any) => infer I ? (props: (I extends { $props: infer P } ? P : {}) & Record<string, unknown>) => I : T extends (...args: any) => any ? T : (props: Record<string, any>) => any;
declare function __VLS_slot<T, K extends string>(component: T, name: K): T extends { $slots: infer S } ? K extends keyof S ? NonNullable<S[K]> extends (props: infer P, ...args: any) => any ? P : any : any : any;
type __VLS_Each<T> = __VLS_Any<T> extends true ? any : T extends number ? [number, number] : T extends Iterable<infer U> ? [U, number] : [T[keyof T], Extract<keyof T, string>, number];
declare function __VLS_each<T>(source: T): __VLS_Each<NonNullable<T>>[];
type __VLS_Global<K extends string, L extends string> = K extends keyof import(\"vue\").GlobalComponents ? import(\"vue\").GlobalComponents[K] : L extends keyof import(\"vue\").GlobalComponents ? import(\"vue\").GlobalComponents[L] : any;
type __VLS_EmitsOf<T> = T extends (...args: any) => any ? {} : import(\"vue\").ShortEmitsToObject<T>;
type __VLS_PublicProps = import(\"vue\").VNodeProps & import(\"vue\").AllowedComponentProps & import(\"vue\").ComponentCustomProps;
type __VLS_Instance<P, E extends import(\"vue\").EmitsOptions> = import(\"vue\").ComponentPublicInstance<P, {}, {}, {}, {}, E, __VLS_PublicProps & import(\"vue\").EmitsToProps<E>>;
";

pub fn generate(file_name: &str, source: &str) -> Output {
    let blocks = template::parse(source);
    let block = |name: &str| blocks.iter().find(|block| block.tag.text(source) == name);
    let scripts = Blocks::find(&blocks, source);
    let lang = scripts.lang(source);

    let mut generator = Generator::new(source);
    generator.code.push(HELPERS);
    generator.code.push("function __VLS_template() {\n");
    if let Some(template) = block("template") {
        generator.nodes(&template.children);
    }
    for style in blocks.iter().filter(|block| block.tag.text(source) == "style") {
        style_expressions(&mut generator, style);
    }
    let links = generator.code.len();
    generator.code.push(";\n");
    generator.code.push("return {} as {");
    for slot in &generator.slots {
        let name = quoted(&slot.name);
        let _ = write!(generator.code.text, " {name}?: (props: typeof {}) => any;", slot.variable);
    }
    generator.code.push(" };\n}\n");
    let types = generator.code.len();

    let setup = scripts.setup.map(|script| push_script(&mut generator.code, source, script));
    let setup_end = generator.code.len();
    let normal = scripts.normal.map(|script| push_script(&mut generator.code, source, script));

    let extension = if matches!(lang, "tsx" | "jsx") { ".tsx" } else { ".ts" };
    let script_kind = if extension == ".tsx" { ScriptKind::TSX } else { ScriptKind::TS };
    let virtual_name = format!("{file_name}{extension}");
    let Generator { mut code, expressions, tags, .. } = generator;

    // The tree is only needed here: it is freed with the region.
    let region = Region::new(code.text.len() * 8);
    let edits = {
        let _scope = region.enter();
        let file = tsrs_parser::parse_source_file(
            SourceFileParseOptions {
                path: tspath::to_path(&virtual_name, "/", true),
                file_name: virtual_name,
                ..Default::default()
            },
            &code.text,
            script_kind,
        );
        let text_index = file.text_index.get();
        region.on_free(Box::new(move || ast::unregister_source_text(text_index)));

        let mut script =
            Script::analyze(file, &code, normal, setup, scripts.generic(source).is_some());
        let mut edits = Vec::new();
        let mut links_text: Vec<Piece> = vec![Piece::Text("[".to_string())];
        let mut link = |text: &str, span: Span, is_shorthand: bool| {
            // In the same form, so that renaming adds the key.
            let (open, close) = if is_shorthand { ("{ ", " }, ") } else { ("", ", ") };
            links_text.push(Piece::Text(open.to_string()));
            links_text.push(Piece::Source {
                text: text.to_string(),
                span,
                kind: Kind::VERBATIM,
                features: LINK,
            });
            links_text.push(Piece::Text(close.to_string()));
        };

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
                    link(name, span, free.is_shorthand);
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
        for tag in &tags {
            let text = tag.span.text(source);
            let camel = camelize(text);
            let candidates = [text.to_string(), camel.clone(), capitalize(&camel)];
            let own = candidates.iter().find(|name| {
                script.has(name.split('.').next().unwrap_or_default())
                    || script.components.contains(name)
            });
            let pieces = if let Some(own) = own {
                let is_same = own == text;
                if is_same && let Some(close) = tag.close {
                    link(text, close, false);
                }
                vec![Piece::Source {
                    text: own.clone(),
                    span: tag.span,
                    kind: if is_same { Kind::VERBATIM } else { Kind::ALIAS },
                    features: if is_same {
                        Feature::All
                    } else {
                        Feature::All.difference(Feature::Rename)
                    },
                }]
            } else if capitalize(&camel) == own_name(file_name) {
                vec![Piece::Text("{} as __VLS_Component".to_string())]
            } else {
                vec![
                    Piece::Text("{} as __VLS_Global<".to_string()),
                    Piece::Text(quoted(&capitalize(&camel))),
                    Piece::Text(format!(", {}>", quoted(text))),
                ]
            };
            edits.push(Edit { start: tag.start, end: tag.end, pieces });
        }
        links_text.push(Piece::Text("]".to_string()));
        edits.push(Edit { start: links, end: links, pieces: links_text });
        let mut declarations = script.declarations();
        declarations.insert(0, Piece::Text("const __VLS_ctx = {} as __VLS_Context;\n".to_string()));
        edits.push(Edit { start: types, end: types, pieces: declarations });
        if let Some(generic) = scripts.generic(source) {
            let (start, end) = script.generic_wrapper(source, generic, &code);
            edits.insert(
                0,
                Edit { start: HELPERS.len() as u32, end: HELPERS.len() as u32, pieces: start },
            );
            edits.push(Edit { start: setup_end, end: setup_end, pieces: end });
        }
        edits.extend(script.edits);
        edits
    };
    drop(region);
    code = code.edited(edits);
    if code.is_empty() {
        code.push("export {};\n");
    }
    Output { code, extension, is_checked: matches!(lang, "ts" | "tsx") || lang.is_empty() }
}

/// The name a file's own component has in its template.
fn own_name(file_name: &str) -> String {
    let base = tspath::get_base_file_name(file_name);
    capitalize(&camelize(base.split('.').next().unwrap_or_default()))
}

fn push_script(code: &mut Code, source: &str, script: &Element) -> (u32, u32) {
    let start = code.len();
    code.copy(source, script.content, Feature::All);
    let end = code.len();
    code.push("\n;\n");
    (start, end)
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
