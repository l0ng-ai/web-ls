//! The utility classes of Tailwind CSS: where a document has them and what they generate.
//!
//! `lists` finds the classes and `class` says what one is. Completion and hover ask these two.

mod class;
mod design;
mod family;
pub mod lists;
mod table;
mod theme_path;
mod value;

use std::borrow::Cow;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use rustc_hash::{FxHashMap, FxHashSet};
use tsrs_core::tspath;
use web_syntax::Span;

use self::design::{Design, Package};
use self::table::table;
use crate::Workspace;
use crate::document::Document;

/// The steps of the spacing scale that completion offers.
const SPACING_STEPS: &str = "0 0.5 1 1.5 2 2.5 3 3.5 4 5 6 7 8 9 10 11 12 14 16 20 24 28 32 36 40 44 48 52 56 60 64 72 80 96";

/// What the packages make, until a stylesheet changes.
#[derive(Default)]
pub struct Designs {
    /// The package with Tailwind that a directory is of, until a `package.json` changes.
    directories: Mutex<(u32, FxHashMap<Box<str>, Option<Arc<str>>>)>,
    packages: Mutex<((u32, u32), FxHashMap<Arc<str>, Option<Arc<Package>>>)>,
}

pub struct Utility {
    pub name: String,
    pub css: String,
}

/// The variants that completion offers.
fn variants(design: &Design) -> Vec<String> {
    let table = table();
    let mut names = Vec::new();
    for name in &table.variant_names {
        let variant = &table.variants[name];
        if variant.kinds.contains('s') {
            names.push((*name).to_string());
        }
        names.extend(
            variant
                .values
                .split_ascii_whitespace()
                .map(|value| format!("{name}{}{value}", variant.dash)),
        );
        let namespace = [('b', "--breakpoint"), ('c', "--container")];
        for (_, namespace) in
            namespace.into_iter().filter(|(kind, _)| variant.kinds.contains(*kind))
        {
            if !variant.kinds.contains('w') {
                names.extend(
                    design
                        .theme
                        .names(namespace)
                        .map(|(value, _)| format!("{name}{}{value}", variant.dash)),
                );
            }
        }
    }
    names.extend(design.theme.names("--breakpoint").map(|(name, _)| name.to_string()));
    names.extend(design.variants.keys().map(ToString::to_string));
    names.sort_unstable();
    names.dedup();
    // The table has the breakpoints that Tailwind itself has.
    names.retain(|name| class::compounds(name, design).is_some());
    names
}

/// The classes that continue `typed`. A short word, or none, has only groups, whose values follow once their dash is
/// typed.
fn complete(typed: &str, design: &Design) -> Vec<Utility> {
    if typed.len() > lists::MAX_CLASS {
        return Vec::new();
    }
    if let Some(prefix) = &design.prefix
        && !typed.strip_prefix(&**prefix).is_some_and(|rest| rest.starts_with(':'))
    {
        let name = format!("{prefix}:");
        let is_shown = name.starts_with(typed);
        return is_shown.then_some(Utility { name, css: String::new() }).into_iter().collect();
    }
    let typed_variants =
        typed.len() - value::segment(typed, b':').last().map_or(0, |class| class.len());
    let class = typed[typed_variants..].trim_start_matches('!');
    let lead = &typed[..typed.len() - class.len()];
    let mut result = Vec::new();
    let mut added = FxHashSet::default();
    let mut add = |name: &str, css: String| {
        let whole = format!("{lead}{name}");
        if added.insert(name.to_string()) && !design.blocked.contains(&*whole) {
            result.push(Utility { name: whole, css });
        }
    };
    let css_of =
        |name: &str| class::generate(name, design).map(|found| class::show(&found, design));
    // Two that Tailwind offers are not in the table by their name.
    let own = design.utilities.keys().map(|name| &**name).chain(["container", "shadow"]);
    let mut names: Vec<&str> = own.filter(|name| name.starts_with(class)).collect();
    names.sort_unstable();
    let is_shown = |name: &&&str| name.starts_with(class) && !table().classes[**name].is_hidden;
    names.extend(table().names.iter().filter(is_shown));
    for name in names {
        if let Some(css) = css_of(name) {
            add(name, css);
        }
    }
    if !class.starts_with('-') {
        let variants = variants(design);
        for variant in variants.iter().filter(|variant| variant.starts_with(class)) {
            add(&format!("{variant}:"), String::new());
        }
        // `group-hover:`, `not-first:`
        for prefix in ["not-", "in-", "has-", "group-", "peer-"] {
            if prefix.starts_with(class) {
                add(prefix, String::new());
            }
            let Some(state) = class.strip_prefix(prefix) else {
                continue;
            };
            let fits = |variant: &&String| {
                variant.starts_with(state)
                    && class::compounds(variant, design)
                        .is_some_and(|others| others.contains(&prefix[..1]))
            };
            for variant in variants.iter().filter(fits) {
                add(&format!("{prefix}{variant}:"), String::new());
            }
        }
    }
    let mut families: Vec<_> = design.families.iter().collect();
    families.sort_unstable_by_key(|(root, _)| *root);
    for (root, family) in families {
        if class.strip_prefix(&**root).is_some_and(|rest| rest.starts_with('-')) {
            let names = family::names(family, "--value(", design);
            for name in names.into_iter().map(|value| format!("{root}-{value}")) {
                if name.starts_with(class)
                    && let Some(css) = css_of(&name)
                {
                    add(&name, css);
                }
            }
        } else if root.starts_with(class) {
            add(&format!("{root}-"), String::new());
        }
    }
    // The opacity of a color or the line height of a text size.
    if let Some((plain, _)) = class.split_once('/')
        && !class.contains(['[', '('])
    {
        let steps = (0..=20).map(|step| (step * 5).to_string());
        let heights = design.theme.names("--leading").map(|(name, _)| name.to_string());
        let own = design.families.iter().filter(|(root, _)| {
            plain.strip_prefix(&***root).is_some_and(|rest| rest.starts_with('-'))
        });
        let mut own: Vec<_> =
            own.flat_map(|(_, family)| family::names(family, "--modifier(", design)).collect();
        own.sort_unstable();
        let heights = heights.chain(own.into_iter().map(str::to_string));
        let name_of = |modifier: String| format!("{plain}/{modifier}");
        let has_opacity = class::generate(&name_of("50".to_string()), design)
            .and_then(|found| found.source)
            .is_some_and(|utility| utility.has_flag('o'));
        let names: Vec<String> =
            if has_opacity { steps.map(name_of).collect() } else { heights.map(name_of).collect() };
        for name in names.into_iter().filter(|name| name.starts_with(class)) {
            if let Some(css) = css_of(&name) {
                add(&name, css);
            }
        }
    }
    for root in &table().roots {
        let utilities = &table().utilities[root];
        if class.strip_prefix(root).is_some_and(|rest| rest.starts_with('-')) {
            for utility in utilities.iter().filter(|utility| !utility.flags.contains(['o', 'l'])) {
                let named = utility
                    .namespaces()
                    .flat_map(|namespace| design.theme.names(namespace.trim_end_matches('+')));
                let values =
                    named.map(|(name, _)| name).chain(utility.values.split_ascii_whitespace());
                for name in values
                    .map(|value| format!("{root}-{value}"))
                    .filter(|name| name.starts_with(class))
                {
                    if let Some(css) = css_of(&name) {
                        add(&name, css);
                    }
                }
            }
        } else if root.starts_with(class) {
            let css = utilities
                .iter()
                .find(|utility| !utility.kinds.contains("none"))
                .map_or("", |own| own.declarations);
            add(&format!("{root}-"), format!("{};", css.replace("$1", "…").replace('$', "…")));
        }
    }
    result
}

/// The CSS of one class. None if it is not a utility.
fn css_of(class: &str, design: &Design) -> Option<String> {
    let parts = class::parse(class, design)?;
    let generated =
        class::generate(parts.base, design).filter(|_| !design.blocked.contains(class))?;
    let declarations = class::show(&generated, design);
    if declarations.is_empty() || !class::has_variants(&parts, design) {
        return None;
    }
    let mut result = String::new();
    let mut indentation = String::new();
    for variant in &parts.variants {
        let _ = writeln!(result, "{indentation}@variant {variant} {{");
        indentation.push_str("  ");
    }
    for declaration in declarations.split_inclusive("; ") {
        let mut declaration = Cow::Borrowed(declaration.trim_end());
        let mark = if parts.is_important { " !important" } else { "" };
        if declaration.ends_with('}') {
            declaration = Cow::Owned(declaration.replace(';', &format!("{mark}; ")));
        } else if let Some(own) = declaration.strip_suffix(';').filter(|_| parts.is_important) {
            declaration = Cow::Owned(format!("{own}{mark};"));
        }
        let _ = writeln!(result, "{indentation}{declaration}");
    }
    while !indentation.is_empty() {
        indentation.truncate(indentation.len() - 2);
        let _ = writeln!(result, "{indentation}}}");
    }
    Some(result)
}

impl Workspace {
    /// The package of the file, or one around it, that has Tailwind.
    fn tailwind_package(&self, path: &str) -> Option<Arc<Package>> {
        let packages_version = self.index.packages_version();
        let start = tspath::get_directory_path(path);
        let directory = {
            let mut known = self.designs.directories.lock().unwrap();
            if known.0 != packages_version {
                *known = (packages_version, FxHashMap::default());
            }
            let found = known.1.get(&*start).cloned();
            found.unwrap_or_else(|| {
                let found = self.directory_with_tailwind(start.clone());
                known.1.insert(start.into(), found.clone());
                found
            })
        }?;
        let version = (packages_version, self.index.styles_version());
        let mut known = self.designs.packages.lock().unwrap();
        if known.0 != version {
            *known = (version, FxHashMap::default());
        }
        let package = known
            .1
            .entry(directory)
            .or_insert_with_key(|directory| Package::read(&self.index, directory).map(Arc::new));
        package.clone()
    }

    fn directory_with_tailwind(&self, mut directory: String) -> Option<Arc<str>> {
        loop {
            let manifest = tspath::combine_paths(&directory, &["package.json"]);
            if self.index.text(&manifest).is_some_and(|text| text.contains("\"tailwindcss\"")) {
                return Some(directory.into());
            }
            let parent = tspath::get_directory_path(&directory);
            if parent == directory {
                return None;
            }
            directory = parent;
        }
    }

    /// What Tailwind generates for the file. None without Tailwind.
    fn design(&self, path: &str) -> Option<Arc<Design>> {
        self.tailwind_package(path)?.design(&self.index, path)
    }

    pub(crate) fn uses_tailwind(&self, path: &str) -> bool {
        self.design(path).is_some()
    }

    /// The classes that continue `typed`. None without Tailwind.
    pub(crate) fn utilities(&self, path: &str, typed: &str) -> Option<Vec<Utility>> {
        Some(complete(typed, &*self.design(path)?))
    }

    /// The utility at the offset and its CSS.
    pub(crate) fn utility_at(&self, document: &Document, offset: u32) -> Option<(Span, String)> {
        let design = self.design(&document.path)?;
        let list = lists::at(document, offset)?;
        let (span, class) = lists::words(&document.text, list)
            .into_iter()
            .find(|(span, _)| span.touches(offset))?;
        Some((span, css_of(class, &design)?))
    }
}
