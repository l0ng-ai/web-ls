//! The theme, utilities and variants of a project: Tailwind's own with those that its stylesheets add.

use std::collections::BTreeMap;
use std::iter;
use std::ops::Bound;
use std::sync::{Arc, OnceLock};

use rustc_hash::{FxHashMap, FxHashSet};
use tsrs_core::{json, tspath};
use tsrs_lsproto::Value;
use web_index::Index;
use web_syntax::css::{self, Dialect, NodeKind, Stylesheet};

use super::table::table;

/// How deep stylesheets can import each other.
const MAX_DEPTH: u32 = 8;

/// Namespaces that others start with; a name in one of those is not in the first.
const NESTED: &[(&str, &[&str])] = &[
    ("--font", &["--font-weight", "--font-size"]),
    ("--inset", &["--inset-shadow", "--inset-ring"]),
    (
        "--text",
        &[
            "--text-color",
            "--text-decoration-color",
            "--text-decoration-thickness",
            "--text-indent",
            "--text-shadow",
            "--text-underline-offset",
        ],
    ),
    ("--grid-column", &["--grid-column-start", "--grid-column-end"]),
    ("--grid-row", &["--grid-row-start", "--grid-row-end"]),
];

fn is_nested(name: &str, namespace: &str) -> bool {
    NESTED.iter().filter(|(outer, _)| *outer == namespace).flat_map(|(_, inner)| *inner).any(
        |inner| {
            name.strip_prefix(inner).is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
        },
    )
}

struct Variable {
    value: Box<str>,
    /// Classes have the value in place of the variable.
    is_inline: bool,
    /// Another definition replaces it, wherever it is.
    is_default: bool,
}

#[derive(Default)]
pub struct Theme {
    variables: BTreeMap<Box<str>, Variable>,
}

impl Theme {
    fn add(&mut self, name: &str, value: &str, is_inline: bool, is_default: bool) {
        if name == "--*" {
            self.variables.clear();
            return;
        }
        if let Some(namespace) = name.strip_suffix("-*") {
            self.variables
                .retain(|name, _| !name.starts_with(namespace) || is_nested(name, namespace));
            return;
        }
        if is_default && self.variables.get(name).is_some_and(|variable| !variable.is_default) {
            return;
        }
        if value == "initial" {
            self.variables.remove(name);
        } else if !super::value::is_deep(value) {
            self.variables
                .insert(name.into(), Variable { value: value.into(), is_inline, is_default });
        }
    }

    pub fn value(&self, name: &str) -> Option<&str> {
        self.variables.get(name).map(|variable| &*variable.value)
    }

    pub fn is_inline(&self, name: &str) -> bool {
        self.variables.get(name).is_some_and(|variable| variable.is_inline)
    }

    /// The variable for a value of a class.
    pub fn find(&self, namespace: &str, name: &str) -> Option<&str> {
        let variable = format!("{namespace}-{name}");
        let found = self.variables.get_key_value(&*variable).or_else(|| {
            // `--spacing-1_5` was how to write `--spacing-1\.5`.
            name.contains('.')
                .then(|| self.variables.get_key_value(&*variable.replace('.', "_")))?
        });
        found.map(|(name, _)| &**name).filter(|name| !is_nested(name, namespace))
    }

    /// The names in a namespace, with their variables.
    pub fn names(&self, namespace: &str) -> impl Iterator<Item = (&str, &str)> {
        let prefix = format!("{namespace}-");
        self.variables
            .range::<str, _>((Bound::Included(&*prefix), Bound::Unbounded))
            .map(|(variable, _)| &**variable)
            .map_while(move |variable| Some((variable.strip_prefix(&*prefix)?, variable)))
            .filter(move |(name, variable)| !name.contains("--") && !is_nested(variable, namespace))
    }

    pub fn variables(&self) -> impl Iterator<Item = &str> {
        self.variables.keys().map(|name| &**name)
    }
}

/// A utility that a stylesheet defines.
pub struct Own {
    pub declarations: Box<str>,
}

pub struct Design {
    pub theme: Theme,
    pub utilities: FxHashMap<Box<str>, Own>,
    /// The ones for all values of some kind, by what is before the dash: `@utility tab-*`.
    pub families: FxHashMap<Box<str>, Own>,
    /// The variants that a stylesheet defines, each with its rule if that is one selector.
    pub variants: BTreeMap<Box<str>, Box<str>>,
    /// Classes that are not generated: `@source not inline("…")`.
    pub blocked: FxHashSet<Box<str>>,
    pub prefix: Option<Box<str>>,
}

struct Reader<'a> {
    index: &'a Index,
    design: Design,
    seen: FxHashSet<String>,
    /// `@tailwind base` is of version 3.
    is_old: bool,
}

/// The text between the quotes at the start.
fn quoted(text: &str) -> Option<&str> {
    let quote = text.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    text[1..].split(quote).next()
}

/// How many names one pattern can stand for.
const MAX_EXPANDED: usize = 10_000;

/// The names that `{hover:,}p-{1..4}` stands for.
fn expand(pattern: &str) -> Vec<String> {
    let Some((before, rest)) = pattern.split_once('{') else {
        return vec![pattern.to_string()];
    };
    let mut open = 1;
    let end = rest.bytes().position(|b| {
        open += i32::from(b == b'{') - i32::from(b == b'}');
        open == 0
    });
    let Some((inner, after)) = end.map(|end| (&rest[..end], &rest[end + 1..])) else {
        return Vec::new();
    };
    let numbers: Option<Vec<i64>> = inner.split("..").map(|part| part.parse().ok()).collect();
    let parts = match numbers.as_deref() {
        Some([from, to, step @ ..]) if step.len() < 2 && step != [0] => {
            let step = step.first().map_or(1, |step| step.unsigned_abs());
            let (low, high) = (*from.min(to), *from.max(to));
            let count = (low.abs_diff(high) / step).min(MAX_EXPANDED as u64) as i64;
            let step = if from > to { -(step as i64) } else { step as i64 };
            (0..=count).map(|i| (from + i * step).to_string()).collect()
        }
        _ => super::value::segment(inner, b',').into_iter().flat_map(expand).collect::<Vec<_>>(),
    };
    let tails = expand(after);
    let names = tails.iter().flat_map(|tail| parts.iter().map(move |part| (part, tail)));
    names.map(|(part, tail)| format!("{before}{part}{tail}")).take(MAX_EXPANDED).collect()
}

/// The argument of a function in an at-rule's prelude: `prefix(tw)`.
fn argument<'t>(text: &'t str, name: &str) -> Option<&'t str> {
    let start = text.find(&format!("{name}("))? + name.len() + 1;
    text[start..].split(')').next().map(str::trim)
}

impl Reader<'_> {
    fn read(&mut self, path: &str, is_inline: bool, depth: u32) {
        if depth > MAX_DEPTH || !self.seen.insert(path.to_string()) {
            return;
        }
        let Some(text) = self.index.text(path) else {
            return;
        };
        let extension = path.rsplit('.').next().unwrap_or_default();
        let dialect = Dialect::from_extension(extension).unwrap_or(Dialect::Css);
        let sheet = css::parse(&text, dialect);
        for (i, node) in sheet.nodes.iter().enumerate() {
            if node.kind != NodeKind::AtRule {
                continue;
            }
            let prelude = node.value.text(&text).trim();
            match node.name.text(&text) {
                "@import" | "@reference" | "@use" | "@forward" => {
                    if let Some(specifier) = quoted(prelude) {
                        self.import(path, specifier, prelude, is_inline, depth);
                    }
                }
                "@theme" => self.theme(&sheet, &text, i, is_inline),
                "@utility" => self.utility(&sheet, &text, i),
                "@custom-variant" => {
                    let name = prelude.split([' ', '(', '{']).next().unwrap_or_default();
                    let rule = prelude[name.len()..]
                        .trim()
                        .strip_prefix('(')
                        .and_then(|rest| rest.strip_suffix(')'));
                    // Of one with a block it is enough to know that it is not a selector.
                    let is_condition = sheet.nodes.iter().any(|node| {
                        node.parent == Some(i as u32)
                            && node.kind == NodeKind::AtRule
                            && node.name.text(&text) != "@slot"
                    });
                    let rule = rule.unwrap_or(if is_condition { "@" } else { "" });
                    self.design.variants.insert(name.into(), rule.trim().into());
                }
                "@tailwind" if matches!(prelude, "base" | "components" | "preflight") => {
                    self.is_old = true;
                }
                "@source" => {
                    let blocked = prelude
                        .strip_prefix("not")
                        .and_then(|rest| rest.trim_start().strip_prefix("inline("))
                        .and_then(quoted);
                    let names = blocked.into_iter().flat_map(str::split_ascii_whitespace);
                    self.design.blocked.extend(names.flat_map(expand).map(Box::from));
                }
                _ => {}
            }
        }
    }

    fn import(&mut self, from: &str, specifier: &str, prelude: &str, is_inline: bool, depth: u32) {
        if let Some(prefix) = argument(prelude, "prefix") {
            self.design.prefix = Some(prefix.into());
        }
        if let Some(part) = specifier
            .strip_prefix("tailwindcss")
            .filter(|part| part.is_empty() || part.starts_with('/'))
        {
            if matches!(part, "" | "/index.css" | "/index" | "/theme" | "/theme.css") {
                let is_inline = is_inline
                    || argument(prelude, "theme").is_some_and(|options| options.contains("inline"));
                for (name, value) in &table().theme {
                    self.design.theme.add(name, value, is_inline, true);
                }
            }
            return;
        }
        let is_inline = is_inline
            || argument(prelude, "theme").is_some_and(|options| options.contains("inline"));
        let found = self.index.resolve(from, specifier).map(|path| path.to_string());
        if let Some(path) = found.or_else(|| self.resolve(from, specifier)) {
            self.read(&path, is_inline, depth + 1);
        }
    }

    /// The stylesheet that a specifier names, also in an installed package.
    fn resolve(&self, from: &str, specifier: &str) -> Option<String> {
        let mut directory = tspath::get_directory_path(from);
        let read = |path: String| self.index.text(&path).map(|_| path);
        if specifier.starts_with('.') {
            let path = tspath::resolve_path(&directory, &[specifier]);
            return read(path.clone()).or_else(|| read(format!("{path}.css")));
        }
        let scope = usize::from(specifier.starts_with('@'));
        let end = specifier.match_indices('/').nth(scope).map_or(specifier.len(), |(i, _)| i);
        let (package, rest) = specifier.split_at(end);
        loop {
            let root = tspath::combine_paths(&directory, &["node_modules", package]);
            if let Some(manifest) =
                self.index.text(&tspath::combine_paths(&root, &["package.json"]))
            {
                let target = style_of(&manifest, rest)
                    .unwrap_or_else(|| rest.trim_start_matches('/').to_string());
                let path = tspath::resolve_path(&root, &[&target]);
                return read(path.clone()).or_else(|| read(format!("{path}.css")));
            }
            let parent = tspath::get_directory_path(&directory);
            if parent == directory {
                return None;
            }
            directory = parent;
        }
    }

    fn theme(&mut self, sheet: &Stylesheet, text: &str, block: usize, is_inline: bool) {
        let options = sheet.nodes[block].value.text(text);
        let is_inline = is_inline || super::value::has_word(options, "inline");
        let is_default = super::value::has_word(options, "default");
        if let Some(prefix) = argument(options, "prefix") {
            self.design.prefix = Some(prefix.into());
        }
        for node in sheet.nodes.iter().filter(|node| node.parent == Some(block as u32)) {
            if node.kind == NodeKind::Declaration {
                let name = node.name.text(text).replace('\\', "");
                self.design.theme.add(&name, node.value.text(text).trim(), is_inline, is_default);
            }
        }
    }

    fn utility(&mut self, sheet: &Stylesheet, text: &str, block: usize) {
        let name = sheet.nodes[block].value.text(text).trim();
        let mut declarations = String::new();
        for node in sheet.nodes.iter().filter(|node| node.parent == Some(block as u32)) {
            if node.kind == NodeKind::Declaration {
                let (name, value) = (node.name.text(text), node.value.text(text).trim());
                if !declarations.is_empty() {
                    declarations.push_str("; ");
                }
                declarations.push_str(name);
                declarations.push_str(": ");
                declarations.push_str(value);
            } else {
                // Shown as it is written, on one line.
                if !declarations.is_empty() {
                    declarations.push_str("; ");
                }
                let written = node.range.text(text).trim_end_matches(';');
                let words: Vec<&str> = written.split_ascii_whitespace().collect();
                declarations.push_str(&words.join(" ").replace("; ", ";"));
            }
        }
        // Tailwind refuses one that is empty.
        if declarations.is_empty() || super::value::is_deep(&declarations) {
            return;
        }
        let own = Own { declarations: declarations.into() };
        if let Some(root) = name.strip_suffix("-*") {
            self.design.families.insert(root.into(), own);
        } else {
            // What is defined twice has the declarations of both.
            let before = self.design.utilities.remove(name);
            let before = before.map_or_else(String::new, |own| format!("{}; ", own.declarations));
            let declarations = (before + &own.declarations).into();
            self.design.utilities.insert(name.into(), Own { declarations });
        }
    }
}

/// The stylesheet that a package has for a path in it.
fn style_of(manifest: &str, path: &str) -> Option<String> {
    let Value::Object(manifest) = json::unmarshal(manifest).ok()? else {
        return None;
    };
    let target = |value: &Value| -> Option<String> {
        match value {
            Value::String(path) => Some(path.clone()),
            Value::Object(conditions) => {
                ["style", "default"].iter().find_map(|name| match conditions.get(name)? {
                    Value::String(path) => Some(path.clone()),
                    _ => None,
                })
            }
            _ => None,
        }
    };
    let exported = match manifest.get("exports") {
        Some(Value::Object(exports)) => exports.get(&format!(".{path}")).and_then(target),
        _ => None,
    };
    exported.or_else(|| if path.is_empty() { manifest.get("style").and_then(target) } else { None })
}

/// Whether a package has Tailwind before version 4, whose theme is a script.
fn has_old_version(index: &Index, package: &str) -> bool {
    let manifest = index.text(&tspath::combine_paths(package, &["package.json"]));
    let Some(Ok(Value::Object(fields))) = manifest.map(|text| json::unmarshal(&text)) else {
        return false;
    };
    let range =
        ["dependencies", "devDependencies"].iter().find_map(|field| match fields.get(field)? {
            Value::Object(list) => match list.get("tailwindcss")? {
                Value::String(range) => Some(range.as_str()),
                _ => None,
            },
            _ => None,
        });
    let major = range.map(|range| range.trim_start_matches(|c: char| !c.is_ascii_digit()));
    if major
        .and_then(|range| range.split('.').next())
        .is_some_and(|major| matches!(major, "1" | "2" | "3"))
    {
        return true;
    }
    let mut directory = package.to_string();
    loop {
        let file = tspath::combine_paths(&directory, &["node_modules/tailwindcss/package.json"]);
        if let Some(text) = index.text(&file) {
            let Ok(Value::Object(fields)) = json::unmarshal(&text) else {
                return false;
            };
            let Some(Value::String(version)) = fields.get("version") else {
                return false;
            };
            let major = version.split('.').next().and_then(|major| major.parse::<u32>().ok());
            return major.is_some_and(|major| major < 4);
        }
        let parent = tspath::get_directory_path(&directory);
        if parent == directory {
            return false;
        }
        directory = parent;
    }
}

/// What a stylesheet imports, as it is written.
fn imports(index: &Index, path: &str) -> Vec<String> {
    let text = index.text(path).unwrap_or_default();
    let extension = path.rsplit('.').next().unwrap_or_default();
    let sheet = css::parse(&text, Dialect::from_extension(extension).unwrap_or(Dialect::Css));
    let rules = sheet
        .nodes
        .iter()
        .filter(|node| node.kind == NodeKind::AtRule && node.name.text(&text) == "@import");
    rules.filter_map(|node| Some(quoted(node.value.text(&text).trim())?.to_string())).collect()
}

/// A stylesheet, and those it imports at any depth.
type Entry = (Arc<str>, FxHashSet<Arc<str>>);

/// The stylesheets that import one of `loaders`, at any depth, and that no other imports.
fn entries(index: &Index, directory: &str, loaders: Vec<Arc<str>>) -> Vec<Entry> {
    let sheets: FxHashMap<Arc<str>, Vec<Arc<str>>> = index
        .importing_styles(directory)
        .into_iter()
        .map(|path| {
            let files = imports(index, &path);
            let files = files.iter().filter_map(|specifier| index.resolve(&path, specifier));
            (Arc::clone(&path), files.collect())
        })
        .collect();
    // All that `next` leads to, and those of them where it ends.
    let follow = |start: Vec<Arc<str>>, next: &dyn Fn(&Arc<str>) -> Vec<Arc<str>>| {
        let (mut ends, mut seen, mut queue) = (Vec::new(), FxHashSet::default(), start);
        while let Some(path) = queue.pop() {
            if seen.insert(Arc::clone(&path)) {
                let more = next(&path);
                if more.is_empty() {
                    ends.push(path);
                }
                queue.extend(more);
            }
        }
        (ends, seen)
    };
    let (mut found, _) = follow(loaders.clone(), &|path| {
        let importers = sheets.iter().filter(|(own, files)| *own != path && files.contains(path));
        importers.map(|(own, _)| Arc::clone(own)).collect()
    });
    // They can import each other.
    if found.is_empty() {
        found = loaders;
    }
    let imported = |path: &Arc<str>| {
        follow(vec![Arc::clone(path)], &|path| sheets.get(path).cloned().unwrap_or_default()).1
    };
    found.into_iter().map(|path| (Arc::clone(&path), imported(&path))).collect()
}

/// What the stylesheets of a package make: each one that loads Tailwind is for what it imports and the files around it.
pub struct Package {
    /// The stylesheets that load Tailwind, themselves or with what they import, and that no other imports. If there is
    /// none, all that have to do with Tailwind.
    files: Vec<Entry>,
    loads_tailwind: bool,
    /// For each file. If none loads Tailwind there is one for all together.
    designs: Vec<OnceLock<Option<Arc<Design>>>>,
}

impl Package {
    /// None if it has version 3 of Tailwind.
    pub fn read(index: &Index, directory: &str) -> Option<Package> {
        if has_old_version(index, directory) {
            return None;
        }
        let loads = |path: &Arc<str>| {
            let names = imports(index, path);
            names.iter().any(|name| name == "tailwindcss" || name.starts_with("tailwindcss/"))
        };
        let (loaders, others): (Vec<_>, Vec<_>) =
            index.tailwind_files(directory).into_iter().partition(loads);
        let loads_tailwind = !loaders.is_empty();
        let mut files = if loads_tailwind {
            entries(index, directory, loaders)
        } else {
            others.into_iter().map(|path| (path, FxHashSet::default())).collect()
        };
        files.sort_by_cached_key(|(path, _)| (path.matches('/').count(), Arc::clone(path)));
        let count = if loads_tailwind { files.len() } else { 1 };
        let designs = iter::repeat_with(OnceLock::new).take(count).collect();
        Some(Package { files, loads_tailwind, designs })
    }

    /// What is made for a file. Of several stylesheets it is the one in the nearest directory above.
    pub fn design(&self, index: &Index, path: &str) -> Option<Arc<Design>> {
        let entries = if self.loads_tailwind { &*self.files } else { &[] };
        let around = |entry: &str| {
            let directory = tspath::get_directory_path(entry);
            path.strip_prefix(&*directory)
                .is_some_and(|rest| rest.starts_with('/'))
                .then_some(directory.len())
        };
        let own = entries
            .iter()
            .position(|(entry, _)| **entry == *path)
            .or_else(|| entries.iter().position(|(_, imported)| imported.contains(path)));
        let own = own.or_else(|| {
            let lengths =
                entries.iter().enumerate().filter_map(|(i, (entry, _))| Some((i, around(entry)?)));
            // The first of the longest.
            lengths.rev().max_by_key(|(_, length)| *length).map(|(i, _)| i)
        });
        let i = own.unwrap_or_default();
        self.designs[i]
            .get_or_init(|| self.make(index, entries.get(i).map(|(path, _)| path)).map(Arc::new))
            .clone()
    }

    fn make(&self, index: &Index, main: Option<&Arc<str>>) -> Option<Design> {
        let mut reader = Reader {
            index,
            design: Design {
                theme: Theme::default(),
                utilities: FxHashMap::default(),
                families: FxHashMap::default(),
                variants: BTreeMap::default(),
                blocked: FxHashSet::default(),
                prefix: None,
            },
            seen: FxHashSet::default(),
            is_old: false,
        };
        if let Some(main) = main {
            reader.read(main, false, 0);
        } else {
            for (name, value) in &table().theme {
                reader.design.theme.add(name, value, false, true);
            }
            for (path, _) in &self.files {
                reader.read(path, false, 0);
            }
            if reader.is_old {
                return None;
            }
        }
        Some(reader.design)
    }
}
