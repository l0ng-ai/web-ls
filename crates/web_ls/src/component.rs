//! The components a template can use: which there are, how they get imported, and what they accept.

use std::collections::BTreeMap;

use tsrs_ast::{self as ast, Kind};
use tsrs_checker::{ContextFlags, SignatureKind};
use tsrs_core::context::Context;
use tsrs_core::tspath;
use tsrs_ls::{LanguageService, get_symbol_documentation_comment};
use tsrs_lsproto as lsproto;
use tsrs_spanmap::Feature;
use web_syntax::Span;
use web_syntax::markup::{self, Language};

use crate::Workspace;
use crate::document::Document;

/// A property of a component.
pub struct Property {
    pub name: String,
    pub is_optional: bool,
    pub type_text: String,
    pub documentation: String,
}

/// What the type of a component says.
#[derive(Default)]
pub struct Interface {
    pub properties: Vec<Property>,
    pub slots: Vec<String>,
}

/// Properties the framework adds to every component.
fn is_internal(name: &str) -> bool {
    name.starts_with("onVnode") || matches!(name, "key" | "ref" | "ref_for" | "ref_key")
}

/// The properties and slots of the component whose tag is at `position`, from the call that the generated code has for
/// it: `__VLS_use(Tag)(properties)`.
pub fn interface(
    ctx: &Context,
    ls: &LanguageService,
    uri: &lsproto::DocumentUri,
    position: lsproto::Position,
) -> Option<Interface> {
    let (program, file) = ls.get_program_and_file(uri);
    let positions =
        ls.converters().from_lsp_position_for_source_file(file, position, Feature::Hover);
    let (script, call) = positions.iter().find_map(|found| {
        let token = tsrs_astnav::get_token_at_position(found.script, found.position);
        let call = ast::find_ancestor(token, |node| {
            node.kind() == Kind::CallExpression
                && node.as_call_expression().expression.kind() == Kind::Identifier
                && node.as_call_expression().expression.text() == "__VLS_use"
        })?;
        Some((found.script, call.parent().filter(|node| node.kind() == Kind::CallExpression)?))
    })?;
    let argument = *call.as_call_expression().arguments.nodes().last()?;
    let mut checker = program.get_type_checker_for_file(ctx, script);
    let mut interface = Interface::default();
    if let Some(accepted) = checker.get_contextual_type(argument, ContextFlags::None) {
        for symbol in checker.get_apparent_properties(accepted) {
            let name = symbol.name().to_string();
            if is_internal(&name) || name.starts_with("__") {
                continue;
            }
            let own = checker.get_type_of_symbol(symbol);
            let own = checker.get_non_nullable_type(own);
            interface.properties.push(Property {
                is_optional: symbol.flags().intersects(ast::SymbolFlags::Optional),
                type_text: checker.type_to_string_exported(own),
                documentation: get_symbol_documentation_comment(&mut checker, Some(symbol)),
                name,
            });
        }
    }
    let instance = checker.get_type_at_location(call);
    if let Some(slots) = checker.get_type_of_property_of_type_exported(instance, "$slots") {
        for symbol in checker.get_apparent_properties(slots) {
            let own = checker.get_type_of_symbol(symbol);
            let own = checker.get_non_nullable_type(own);
            // Methods of a class or an array are no slots.
            if !checker.get_signatures_of_type_exported(own, SignatureKind::Call).is_empty() {
                interface.slots.push(symbol.name().to_string());
            }
        }
    }
    Some(interface)
}

/// A component that can be the name of a tag.
pub struct Component {
    pub name: String,
    /// The file it is in and the specifier for it, if it is not imported yet.
    pub file: Option<String>,
    pub detail: String,
}

/// `user-card.vue`, `UserCard.vue` and `UserCard/index.vue` are `UserCard`.
fn name_of_file(path: &str) -> Option<String> {
    let (directory, file) = path.rsplit_once('/')?;
    let stem = file.rsplit_once('.')?.0;
    let stem = if stem == "index" { directory.rsplit('/').next()? } else { stem };
    let name: String = stem
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut characters = part.chars();
            let first = characters.next().into_iter().flat_map(char::to_uppercase);
            first.chain(characters).collect::<String>()
        })
        .collect();
    name.starts_with(|c: char| c.is_ascii_alphabetic()).then_some(name)
}

/// The names that import declarations bind, with what they import from.
fn imports(script: &str) -> Vec<(&str, &str)> {
    let mut found = Vec::new();
    let mut rest = script;
    while let Some(at) = rest.find("import") {
        let is_start = rest[..at].trim_end_matches([' ', '\t']).ends_with(['\n', ';', '>'])
            || rest[..at].trim().is_empty();
        rest = &rest[at + "import".len()..];
        if !is_start || !rest.starts_with([' ', '{', '*']) {
            continue;
        }
        let Some((clause, after)) = rest.split_once(" from ").or_else(|| rest.split_once("}from"))
        else {
            break;
        };
        // Another statement: `import "./a.css"`.
        if clause.contains([';', '"', '\'', '(']) {
            continue;
        }
        let after = after.trim_start();
        let Some(quote) = after.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
            continue;
        };
        let specifier = after[1..].split(quote).next().unwrap_or_default();
        for name in clause.split([',', '{', '}']) {
            let name = name.rsplit(" as ").next().unwrap_or(name).trim();
            if !name.is_empty() && !clause.trim_start().starts_with("type ") {
                found.push((name.trim_start_matches("type "), specifier));
            }
        }
        rest = after;
    }
    found
}

/// The scripts of a component file, and the one new imports go to.
struct Scripts {
    all: Vec<Span>,
    main: Option<Span>,
    /// Whether the names of the script are in the template without being registered.
    is_setup: bool,
}

fn scripts(document: &Document, language: Language) -> Scripts {
    let text = &*document.text;
    if language == Language::Astro {
        let end = text.strip_prefix("---").and_then(|rest| rest.find("\n---")).map(|end| end + 4);
        let main = end.map(|end| Span::new(3, end));
        return Scripts { all: main.into_iter().collect(), main, is_setup: true };
    }
    let tree = markup::parse(text, language);
    let mut scripts =
        Scripts { all: Vec::new(), main: None, is_setup: language == Language::Svelte };
    for element in &tree.elements {
        let Some(close) = element.close.filter(|_| element.tag.text(text) == "script") else {
            continue;
        };
        let content = Span { start: element.open.end, end: close.start - 2 };
        scripts.all.push(content);
        let has = |name: &str| {
            element.attributes.iter().any(|attribute| attribute.name.text(text) == name)
        };
        let is_setup = match language {
            Language::Svelte => !has("module") && !has("context"),
            _ => has("setup"),
        };
        if is_setup || scripts.main.is_none() {
            scripts.main = Some(content);
            scripts.is_setup |= is_setup;
        }
    }
    scripts
}

impl Workspace {
    /// The components a template in the document can use. Those that are not imported come with their file.
    pub(crate) fn components(&self, document: &Document, language: Language) -> Vec<Component> {
        let mut components: BTreeMap<String, Component> = BTreeMap::new();
        let scripts = scripts(document, language);
        for script in &scripts.all {
            for (name, specifier) in imports(script.text(&document.text)) {
                if name.starts_with(|c: char| c.is_ascii_uppercase()) {
                    let detail = specifier.to_string();
                    let component = Component { name: name.to_string(), file: None, detail };
                    components.insert(name.to_string(), component);
                }
            }
        }
        if language == Language::Vue {
            for name in self.registered_components(&document.path) {
                components.entry(name.clone()).or_insert(Component {
                    name,
                    file: None,
                    detail: "components.d.ts".to_string(),
                });
            }
        }
        let extensions: &[&str] = match language {
            Language::Vue => &[".vue"],
            Language::Svelte => &[".svelte"],
            Language::Astro => &[".astro", ".vue", ".svelte"],
            Language::Html => &[],
        };
        for path in extensions.iter().flat_map(|own| self.index.files_with_extension(own)) {
            let is_route = path.rsplit('/').next().is_some_and(|name| name.starts_with('+'));
            if *path == *document.path || is_route {
                continue;
            }
            let Some(name) = name_of_file(&path) else {
                continue;
            };
            let detail = specifier(document, &path);
            components.entry(name.clone()).or_insert(Component {
                name,
                file: Some(path.to_string()),
                detail,
            });
        }
        components.into_values().collect()
    }

    /// The components that a build tool registers for the whole project, which it lists in a declaration file.
    fn registered_components(&self, path: &str) -> Vec<String> {
        let mut directory = tspath::get_directory_path(path);
        loop {
            for name in ["components.d.ts", "src/components.d.ts", ".nuxt/components.d.ts"] {
                let file = tspath::combine_paths(&directory, &[name]);
                let Some(text) = self.index.text(&file) else {
                    continue;
                };
                return text
                    .lines()
                    .filter(|line| line.contains("typeof import("))
                    .filter_map(|line| {
                        let name = line.split(':').next()?.trim().trim_matches(['\'', '"']);
                        let name = name.rsplit(' ').next()?;
                        name.starts_with(|c: char| c.is_ascii_uppercase()).then(|| name.to_string())
                    })
                    .collect();
            }
            let parent = tspath::get_directory_path(&directory);
            if parent == directory {
                return Vec::new();
            }
            directory = parent;
        }
    }
}

/// How the document imports the file: like its other imports if they start at the source directory, otherwise
/// relative to it.
fn specifier(document: &Document, path: &str) -> String {
    let directory = tspath::get_directory_path(&document.path);
    let relative = relative_path(&directory, path);
    if relative.starts_with("../")
        && document.text.contains("from ")
        && let Some((_, rest)) = path.split_once("/src/")
        && ["\"@/", "'@/"].iter().any(|alias| document.text.contains(alias))
    {
        return format!("@/{rest}");
    }
    relative
}

fn relative_path(directory: &str, path: &str) -> String {
    let from: Vec<&str> = directory.split('/').filter(|part| !part.is_empty()).collect();
    let to: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    let shared = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let up = "../".repeat(from.len() - shared);
    format!("{}{}", if up.is_empty() { "./" } else { &up }, to[shared..].join("/"))
}

/// Where and how the imports of a document are written, found once for all the components it can import.
pub struct Importer<'a> {
    document: &'a Document,
    language: Language,
    quote: char,
    place: Place,
    /// Where to register a component whose script does not do it by itself.
    registry: Option<usize>,
}

enum Place {
    /// There is no script yet.
    NewScript,
    /// An offset with what surrounds the statement there.
    At { offset: usize, before: String, after: &'static str },
}

impl<'a> Importer<'a> {
    pub fn new(document: &'a Document, language: Language) -> Importer<'a> {
        let text = &*document.text;
        let quote = if text.contains("from \"") || !text.contains("from '") { '"' } else { '\'' };
        let scripts = scripts(document, language);
        let mut importer =
            Importer { document, language, quote, place: Place::NewScript, registry: None };
        let Some(script) = scripts.main else {
            return importer;
        };
        let content = script.text(text);
        let start = script.start as usize;
        // After the last import, in the form of that one.
        let mut last = None;
        let mut offset = 0;
        let mut is_open = false;
        for line in content.split_inclusive('\n') {
            let trimmed = line.trim();
            is_open |= trimmed.starts_with("import ") || trimmed.starts_with("import{");
            offset += line.len();
            if is_open && trimmed.trim_end_matches(';').ends_with(['"', '\'']) {
                last = Some((offset, line));
                is_open = false;
            }
        }
        let first = content.lines().find(|line| !line.trim().is_empty()).unwrap_or_default();
        let model = last.map_or(first, |(_, line)| line);
        let indent = &model[..model.len() - model.trim_start().len()];
        let has_semicolon = last.is_none_or(|(_, line)| line.trim_end().ends_with(';'));
        let (offset, is_new_line) = match last {
            Some((offset, line)) => (start + offset, line.ends_with('\n')),
            None if content.starts_with('\n') => (start + 1, true),
            None => (start, false),
        };
        let line_break = if is_new_line { "" } else { "\n" };
        importer.place = Place::At {
            offset,
            before: format!("{line_break}{indent}"),
            after: match (has_semicolon, is_new_line || last.is_none()) {
                (true, true) => ";\n",
                (true, false) => ";",
                (false, true) => "\n",
                (false, false) => "",
            },
        };
        if !scripts.is_setup {
            const REGISTRY: &str = "components: {";
            importer.registry = content.find(REGISTRY).map(|at| start + at + REGISTRY.len());
        }
        importer
    }

    /// The edits that import the component, if it is not imported yet.
    pub fn edits(&self, component: &Component) -> Option<Vec<lsproto::TextEdit>> {
        component.file.as_ref()?;
        let edit = |offset: usize, new_text: String| lsproto::TextEdit {
            range: self.document.range(Span::new(offset, offset)),
            new_text,
        };
        let (name, quote) = (&component.name, self.quote);
        let statement = format!("import {name} from {quote}{}{quote}", component.detail);
        let mut edits = vec![match &self.place {
            Place::NewScript => {
                let block = match self.language {
                    Language::Astro => format!("---\n{statement};\n---\n\n"),
                    Language::Vue => {
                        format!("<script setup lang=\"ts\">\n{statement};\n</script>\n\n")
                    }
                    _ => format!("<script lang=\"ts\">\n\t{statement};\n</script>\n\n"),
                };
                edit(0, block)
            }
            Place::At { offset, before, after } => {
                edit(*offset, format!("{before}{statement}{after}"))
            }
        }];
        edits.extend(self.registry.map(|at| edit(at, format!(" {name},"))));
        Some(edits)
    }
}

/// A component or directive of an Angular project.
pub struct Declaration {
    /// The parts of its selector, such as `app-user` or `[appHighlight]`.
    pub selectors: Vec<String>,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    /// Whether it renders the element it is on as a template: `*name`.
    pub is_structural: bool,
}

/// The names of the members that `starts` declare: `@Input() name`, `name = input(`.
fn members(text: &str, decorator: &str, functions: &[&str]) -> Vec<String> {
    let is_name = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    let mut names = Vec::new();
    for (at, _) in text.match_indices(decorator) {
        let rest = &text[at + decorator.len()..];
        let Some((_, rest)) = rest.split_once(')') else {
            continue;
        };
        let mut words = rest.split(|c: char| !is_name(c)).filter(|word| !word.is_empty());
        let name =
            words.find(|word| !matches!(*word, "set" | "get" | "public" | "readonly" | "override"));
        names.extend(name.map(str::to_string));
    }
    for function in functions {
        for (at, _) in text.match_indices(function) {
            let rest = &text[at + function.len()..];
            let before = text[..at].trim_end();
            if rest.starts_with(['(', '<', '.'])
                && let Some(before) = before.strip_suffix('=')
            {
                let before = before.trim_end();
                let start = before.trim_end_matches(is_name).len();
                names.push(before[start..].to_string());
            }
        }
    }
    names
}

impl Workspace {
    /// What the component of an Angular template has in its `imports`.
    pub(crate) fn declarations(&self, template: &str) -> Vec<Declaration> {
        let component = format!("{}.ts", template.trim_end_matches(".html"));
        let Some(text) = self.index.text(&component) else {
            return Vec::new();
        };
        let directory = tspath::get_directory_path(&component);
        imports(&text)
            .into_iter()
            .filter(|(_, specifier)| specifier.starts_with('.'))
            .filter_map(|(name, specifier)| {
                let path = tspath::resolve_path(&directory, &[specifier]);
                let source = [format!("{path}.ts"), format!("{path}/index.ts")]
                    .into_iter()
                    .find_map(|path| self.index.text(&path))?;
                let class = source.find(&format!("class {name}"))?;
                let decorator = ["@Component", "@Directive"]
                    .iter()
                    .filter_map(|decorator| source[..class].rfind(decorator))
                    .max()?;
                let (_, selector) = source[decorator..class].split_once("selector")?;
                let quote = selector.find(['"', '\'', '`'])?;
                let selector = &selector[quote + 1..];
                let selector = &selector[..selector.find(['"', '\'', '`'])?];
                let body = &source[class..];
                let body = &body[..body[1..].find("\n@").map_or(body.len(), |end| end + 1)];
                Some(Declaration {
                    selectors: selector.split(',').map(|part| part.trim().to_string()).collect(),
                    is_structural: body.contains("TemplateRef"),
                    inputs: members(body, "@Input(", &["input", "model"]),
                    outputs: members(body, "@Output(", &["output", "model"]),
                })
            })
            .collect()
    }
}
