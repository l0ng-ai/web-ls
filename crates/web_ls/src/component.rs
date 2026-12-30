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
use crate::imports::{Imports, Insertion, imports, quote_of, relative_path, statement};
use crate::project::Project;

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
    pub import: Import,
    /// What it is imported from.
    pub detail: String,
}

/// What it takes to use a component.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Import {
    /// The script has it, or the whole project does.
    Present,
    Default,
    Named,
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
    /// The components a template in the document can use, and whether typing on gives others.
    pub(crate) fn components(
        &self,
        document: &Document,
        language: Language,
        project: Option<&Project>,
        typed: &str,
    ) -> Result<(Vec<Component>, bool), lsproto::Error> {
        let mut components: BTreeMap<String, Component> = BTreeMap::new();
        let scripts = scripts(document, language);
        for script in &scripts.all {
            for (name, specifier) in imports(script.text(&document.text)) {
                if name.starts_with(|c: char| c.is_ascii_uppercase()) {
                    let detail = specifier.to_string();
                    let component =
                        Component { name: name.to_string(), import: Import::Present, detail };
                    components.insert(name.to_string(), component);
                }
            }
        }
        if language == Language::Vue {
            let registered = self.registered_components(&document.path);
            let global = project.map_or_else(Vec::new, Project::global_components);
            for (names, detail) in [(registered, "components.d.ts"), (global, "GlobalComponents")] {
                for name in names {
                    components.entry(name.clone()).or_insert(Component {
                        name,
                        import: Import::Present,
                        detail: detail.to_string(),
                    });
                }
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
                import: Import::Default,
                detail,
            });
        }
        let Some(project) = project else {
            return Ok((components.into_values().collect(), false));
        };
        // Packages export too much to list all of it.
        if typed.is_empty() {
            return Ok((components.into_values().collect(), true));
        }
        let (exports, is_cut) =
            project.components(&self.libraries, &self.index, language, typed)?;
        let exports: Vec<Component> = exports
            .into_iter()
            .filter(|export| {
                components.get(&export.name).is_none_or(|known| known.import != Import::Present)
            })
            .map(|export| Component {
                name: export.name,
                import: if export.is_default { Import::Default } else { Import::Named },
                detail: export.module_specifier,
            })
            .collect();
        Ok((components.into_values().chain(exports).collect(), is_cut))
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

/// Adds components to the script of a document.
pub struct Importer<'a> {
    document: &'a Document,
    language: Language,
    /// Its script and where that starts. None if there is no script yet.
    imports: Option<(usize, Imports<'a>)>,
    quote: char,
    /// Where to register a component whose script does not do it by itself.
    registry: Option<usize>,
}

impl<'a> Importer<'a> {
    pub fn new(document: &'a Document, language: Language) -> Importer<'a> {
        let text = &*document.text;
        let quote = quote_of(text);
        let scripts = scripts(document, language);
        let imports = scripts
            .main
            .map(|script| (script.start as usize, Imports::new(script.text(text), quote)));
        let registry = scripts.main.filter(|_| !scripts.is_setup).and_then(|script| {
            const REGISTRY: &str = "components: {";
            let at = script.text(text).find(REGISTRY)?;
            Some(script.start as usize + at + REGISTRY.len())
        });
        Importer { document, language, imports, quote, registry }
    }

    /// The edits that import the component, if it is not imported yet.
    pub fn edits(&self, component: &Component) -> Option<Vec<lsproto::TextEdit>> {
        let is_named = match component.import {
            Import::Present => return None,
            Import::Default => false,
            Import::Named => true,
        };
        let edit = |(offset, new_text): Insertion| lsproto::TextEdit {
            range: self.document.range(Span::new(offset, offset)),
            new_text,
        };
        let (name, specifier) = (&*component.name, &*component.detail);
        let insertion = if let Some((start, imports)) = &self.imports {
            let (at, text) = imports.add(name, specifier, is_named);
            (start + at, text)
        } else {
            let statement = statement(name, specifier, is_named, self.quote);
            let block = match self.language {
                Language::Astro => format!("---\n{statement};\n---\n\n"),
                Language::Vue => {
                    format!("<script setup lang=\"ts\">\n{statement};\n</script>\n\n")
                }
                _ => format!("<script lang=\"ts\">\n\t{statement};\n</script>\n\n"),
            };
            (0, block)
        };
        let mut edits = vec![edit(insertion)];
        edits.extend(self.registry.map(|at| edit((at, format!(" {name},")))));
        Some(edits)
    }
}
