//! What TypeScript's project knows about the document: its components, and what it can import.

use std::sync::{Arc, Mutex};

use rustc_hash::{FxHashMap, FxHashSet};
use tsrs_ast::SymbolFlags;
use tsrs_core::context::Context;
use tsrs_core::json::{self, Value};
use tsrs_core::tspath;
use tsrs_ls::LanguageService;
use tsrs_ls::autoimport::Export;
use tsrs_ls::importable::Importable;
use tsrs_lsproto as lsproto;
use web_index::Index;
use web_syntax::markup::Language;

use crate::angular;
use crate::component::{self, Interface};

/// How many exports one answer holds: more are a sign that the user has not typed enough yet.
const MAX_EXPORTS: usize = 200;

/// The document of a request in the program that has it.
pub struct Project<'a> {
    pub ctx: &'a Context,
    pub ls: &'a LanguageService,
    pub uri: &'a lsproto::DocumentUri,
}

/// What has been read from the packages of the workspace, and from its Angular files.
#[derive(Default)]
pub struct Libraries {
    /// The name of a package and of those it depends on.
    packages: Mutex<FxHashMap<Box<str>, Arc<str>>>,
    pub angular: angular::Cache,
}

/// The names of the packages in these lists of a manifest.
pub fn dependencies(package_json: &str, lists: &[&str]) -> Vec<String> {
    let Ok(Value::Object(manifest)) = json::unmarshal(package_json) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for list in lists {
        if let Some(Value::Object(members)) = manifest.get(list) {
            names.extend(members.iter().map(|(name, _)| name.to_string()));
        }
    }
    names
}

/// The packages whose components a template can use mention one of these, in their name or their dependencies.
fn frameworks(language: Language) -> &'static [&'static str] {
    match language {
        Language::Vue => &["vue"],
        Language::Svelte => &["svelte"],
        Language::Astro => &["astro", "react", "vue", "svelte", "solid-js"],
        Language::Html => &[],
    }
}

/// The frameworks themselves: `vocabulary` has their components.
fn is_framework(package: &str) -> bool {
    matches!(
        package.trim_start_matches("@types/"),
        "vue" | "vue-router" | "svelte" | "astro" | "react" | "react-dom" | "preact" | "solid-js"
    ) || package.starts_with("@vue/")
}

impl Libraries {
    /// Whether the package that exports from the file is made for the framework.
    fn is_for(&self, index: &Index, export: &Export, language: Language) -> bool {
        let package = &*export.package_name;
        let known = self.packages.lock().unwrap().get(package).cloned();
        let related = known.unwrap_or_else(|| {
            // An ambient module has no file name of its own.
            let mut directory = tspath::get_directory_path(export.path.as_str());
            let related: Arc<str> = loop {
                let path = tspath::combine_paths(&directory, &["package.json"]);
                if let Some(text) = index.text(&path)
                    && text.contains(&format!("\"{package}\""))
                {
                    let mut names = dependencies(&text, &["dependencies", "peerDependencies"]);
                    names.push(package.to_string());
                    break names.join(" ").into();
                }
                let parent = tspath::get_directory_path(&directory);
                if parent == directory {
                    break package.into();
                }
                directory = parent;
            };
            self.packages.lock().unwrap().insert(package.into(), Arc::clone(&related));
            related
        });
        frameworks(language).iter().any(|framework| related.contains(framework))
    }
}

/// `@scope/name/part` is of `@scope/name`; a relative path is all there is.
fn package_of(specifier: &str) -> &str {
    let slashes = match specifier.chars().next() {
        Some('.') => return specifier,
        Some('@') => 1,
        _ => 0,
    };
    specifier.match_indices('/').nth(slashes).map_or(specifier, |(at, _)| &specifier[..at])
}

/// `ElButton`, but neither `buttonProps` nor `CHANGE_EVENT`.
fn is_component_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_uppercase())
        && (name.len() == 1 || name.contains(|c: char| c.is_ascii_lowercase()))
}

impl Project<'_> {
    pub fn interface(&self, position: lsproto::Position) -> Option<Interface> {
        component::interface(self.ctx, self.ls, self.uri, position)
    }

    /// The text of a file of the program, with the edits that are not saved.
    pub fn text(&self, path: &str) -> Option<&'static str> {
        let (program, _) = self.ls.get_program_and_file(self.uri);
        Some(program.get_source_file(path)?.text())
    }

    /// The components of packages that a tag can use, and whether there are more.
    pub fn components(
        &self,
        libraries: &Libraries,
        index: &Index,
        language: Language,
        typed: &str,
    ) -> Result<(Vec<Importable>, bool), lsproto::Error> {
        let is_wanted = |export: &Export| {
            let is_value = export.flags.intersects(SymbolFlags::Value)
                && !export.flags.intersects(SymbolFlags::Enum)
                || export.flags == SymbolFlags::Alias;
            if !is_value || export.is_type_only || !is_component_name(export.name()) {
                return false;
            }
            if export.package_name.is_empty() {
                let file = &export.module_file_name;
                return language == Language::Astro
                    && tspath::file_extension_is_one_of(file, &[".tsx", ".jsx"]);
            }
            !is_framework(&export.package_name) && libraries.is_for(index, export, language)
        };
        let query = typed.replace('-', "");
        let (mut found, is_cut) = self.ls.importable_exports(
            self.ctx,
            self.uri,
            &[&query],
            false,
            MAX_EXPORTS,
            &is_wanted,
        )?;
        // A package can have the same component under several paths: the shortest is the public one.
        found.sort_by(|a, b| {
            let key = |export: &Importable| export.module_specifier.len();
            a.name.cmp(&b.name).then(key(a).cmp(&key(b)))
        });
        let mut seen = FxHashSet::default();
        found.retain(|export| {
            seen.insert((export.name.clone(), package_of(&export.module_specifier).to_string()))
        });
        Ok((found, is_cut))
    }

    /// The components that Vue has without an import: libraries that are installed as a whole declare theirs.
    pub fn global_components(&self) -> Vec<String> {
        let (program, file) = self.ls.get_program_and_file(self.uri);
        let mut modules = program
            .source_files()
            .iter()
            .filter(|file| file.file_name().contains("/node_modules/vue/"))
            .filter_map(|file| file.symbol())
            .peekable();
        if modules.peek().is_none() {
            return Vec::new();
        }
        let mut checker = program.get_type_checker_for_file(self.ctx, file);
        let components = modules.find_map(|module| {
            let module = checker.get_merged_symbol(module);
            checker.try_get_member_in_module_exports("GlobalComponents", module)
        });
        let Some(components) = components else {
            return Vec::new();
        };
        let components = checker.get_merged_symbol(components);
        let declared = checker.get_declared_type_of_symbol(components);
        let properties = checker.get_apparent_properties(declared);
        properties.iter().map(|property| property.name().to_string()).collect()
    }
}
