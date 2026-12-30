//! Which files define and use the names that stylesheets, markup and scripts share.
//!
//! The index keeps names and offsets, not texts or trees. A query rereads the few files its answer lies in, and
//! reindexes one whose text has changed, so an edit made from an answer never uses stale offsets.

mod script;

use std::collections::VecDeque;
use std::hash::Hasher;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};

use rustc_hash::{FxHashMap, FxHashSet, FxHasher};
use tsrs_core::tspath;
use tsrs_vfs::{Entries, FS};
use web_syntax::css::{self, Dialect};
use web_syntax::{Fact, NameKind, Role, Span, html};

pub use script::{
    ScriptFacts, collect as collect_script, css_module_binding, is_css_module, is_plain_script,
    is_relevant,
};

/// Larger files are bundles, not sources.
const MAX_FILE_SIZE: usize = 1 << 20;

const SKIPPED_DIRECTORIES: [&str; 6] =
    ["node_modules", "bower_components", "dist", "build", "out", "coverage"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Style(Dialect),
    /// HTML, Vue, Svelte and Astro.
    Markup,
    Script,
}

impl FileKind {
    pub fn from_path(path: &str) -> Option<FileKind> {
        let name = &path[path.rfind('/').map_or(0, |i| i + 1)..];
        let extension = &name[name.rfind('.')? + 1..];
        match extension {
            "html" | "htm" | "vue" | "svelte" | "astro" => Some(FileKind::Markup),
            "ts" | "mts" | "cts" if name.contains(".d.") => None,
            "ts" | "tsx" | "js" | "jsx" | "mts" | "cts" | "mjs" | "cjs" => Some(FileKind::Script),
            _ => Dialect::from_extension(extension).map(FileKind::Style),
        }
    }
}

#[derive(Debug)]
struct Import {
    specifier: Box<str>,
    loads: bool,
}

#[derive(Debug)]
pub struct FileFacts {
    pub path: Arc<str>,
    pub kind: FileKind,
    pub facts: Vec<Fact>,
    imports: Vec<Import>,
    /// The classes the file defines are visible only in it, or to scripts that import it.
    local_classes: bool,
    hash: u64,
}

impl FileFacts {
    fn new(path: Arc<str>, kind: FileKind, text: &str) -> FileFacts {
        let mut local_classes = false;
        let (facts, imports) = match kind {
            FileKind::Style(dialect) => {
                local_classes = is_css_module(&path);
                let sheet = css::parse(text, dialect);
                let imports = sheet
                    .imports
                    .into_iter()
                    .map(|import| Import { specifier: import.specifier, loads: import.loads })
                    .collect();
                (sheet.facts, imports)
            }
            FileKind::Markup => {
                let document = html::parse(text);
                local_classes = path.ends_with(".svelte")
                    || path.ends_with(".astro")
                    || document.styles.iter().any(|style| style.scoped);
                (document.facts, loaded(document.imports))
            }
            FileKind::Script => {
                let ScriptFacts { facts, imports } = script::scan(&path, text);
                (facts, loaded(imports))
            }
        };
        FileFacts { path, kind, facts, imports, local_classes, hash: hash(text) }
    }

    fn defines_class(&self, name: &str) -> bool {
        self.facts.iter().any(|fact| {
            fact.kind == NameKind::Class && fact.role == Role::Definition && *fact.name == *name
        })
    }
}

fn loaded(specifiers: Vec<Box<str>>) -> Vec<Import> {
    specifiers.into_iter().map(|specifier| Import { specifier, loads: true }).collect()
}

fn hash(text: &str) -> u64 {
    let mut hasher = FxHasher::default();
    hasher.write(text.as_bytes());
    hasher.write_usize(text.len());
    hasher.finish()
}

/// Where a name is visible.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    Workspace,
    /// The classes of one file: a CSS Module or a component with scoped styles.
    File(Arc<str>),
    /// Stylesheets connected by `@use`, `@forward` and `@import` with this one.
    Connected(Arc<str>),
}

/// A name and where it is visible.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Name {
    pub kind: NameKind,
    pub text: Box<str>,
    pub scope: Scope,
}

/// A file's part of a query's answer. The spans are offsets in `text`.
pub struct Occurrences {
    pub path: Arc<str>,
    pub text: Arc<str>,
    pub facts: Vec<Fact>,
}

struct Overlay {
    text: Arc<str>,
    /// Whether `files` lags behind `text`.
    stale: bool,
}

/// Scripts not read yet. Without a stylesheet or markup their class names connect to nothing, and those without JSX
/// need a CSS Module.
#[derive(Default)]
struct Postponed {
    scripts: Vec<Box<str>>,
    has_styles: bool,
    has_modules: bool,
}

impl Postponed {
    /// Notes a file that is not a script.
    fn found(&mut self, path: &str) {
        self.has_styles = true;
        self.has_modules |= is_css_module(path);
    }

    fn take_ready(&mut self) -> Vec<Box<str>> {
        if !self.has_styles {
            return Vec::new();
        }
        let has_modules = self.has_modules;
        self.scripts.extract_if(.., |path| has_modules || !is_plain_script(path)).collect()
    }
}

#[derive(Default)]
struct State {
    files: FxHashMap<Arc<str>, Arc<FileFacts>>,
    /// The files that mention a name.
    names: FxHashMap<(NameKind, Box<str>), Vec<Arc<str>>>,
}

impl State {
    fn remove(&mut self, path: &str) {
        let Some(facts) = self.files.remove(path) else {
            return;
        };
        for fact in &facts.facts {
            let key = (fact.kind, fact.name.clone());
            if let Some(paths) = self.names.get_mut(&key) {
                paths.retain(|p| **p != *path);
                if paths.is_empty() {
                    self.names.remove(&key);
                }
            }
        }
    }

    fn insert(&mut self, facts: FileFacts) {
        self.remove(&facts.path);
        for fact in &facts.facts {
            let paths = self.names.entry((fact.kind, fact.name.clone())).or_default();
            // A file's names are inserted together, so a repeated one is at the end.
            if paths.last().is_none_or(|last| *last != facts.path) {
                paths.push(Arc::clone(&facts.path));
            }
        }
        self.files.insert(Arc::clone(&facts.path), Arc::new(facts));
    }
}

pub struct Index {
    fs: Arc<dyn FS>,
    state: RwLock<State>,
    overlays: Mutex<FxHashMap<Box<str>, Overlay>>,
    /// Files changed on disk since the last query.
    changed: Mutex<FxHashSet<Box<str>>>,
    postponed: Mutex<Postponed>,
    scanned: (Mutex<bool>, Condvar),
    closed: AtomicBool,
}

impl Index {
    pub fn new(fs: Arc<dyn FS>) -> Index {
        Index {
            fs,
            state: RwLock::default(),
            overlays: Mutex::default(),
            changed: Mutex::default(),
            postponed: Mutex::default(),
            scanned: (Mutex::new(false), Condvar::new()),
            closed: AtomicBool::new(false),
        }
    }

    /// Indexes the files under `roots`. Runs once, on a thread of its own.
    pub fn scan(&self, roots: &[String]) {
        let mut queue: VecDeque<String> = roots.iter().cloned().collect();
        let mut seen = FxHashSet::default();
        while let Some(directory) = queue.pop_front() {
            if !seen.insert(directory.clone()) {
                continue;
            }
            let entries = self.fs.get_accessible_entries(&directory);
            for name in &entries.files {
                // Relaxed: only asks the scan to stop early; no other data depends on it.
                if self.closed.load(Ordering::Relaxed) {
                    break;
                }
                let path = tspath::combine_paths(&directory, &[name]);
                let Some(kind) = FileKind::from_path(name) else {
                    continue;
                };
                if self.overlays.lock().unwrap().contains_key(path.as_str()) {
                    continue;
                }
                if kind == FileKind::Script {
                    self.postponed.lock().unwrap().scripts.push(path.into());
                } else {
                    self.postponed.lock().unwrap().found(&path);
                    self.update(&path);
                }
            }
            queue.extend(
                entries
                    .directories
                    .iter()
                    .filter(|name| {
                        !name.starts_with('.')
                            && !SKIPPED_DIRECTORIES.contains(&name.as_str())
                            && !entries.symlinks.as_ref().is_some_and(|links| links.contains(*name))
                    })
                    .map(|name| tspath::combine_paths(&directory, &[name])),
            );
        }
        self.read_postponed();
        self.finish_scan();
        // The thread ends here, and nothing else would return what it read the files into.
        tsrs_core::memsplit::heap_collect(true);
    }

    fn read_postponed(&self) {
        let ready = self.postponed.lock().unwrap().take_ready();
        for path in ready {
            // Relaxed: see `scan`.
            if self.closed.load(Ordering::Relaxed) {
                break;
            }
            if !self.overlays.lock().unwrap().contains_key(&path) {
                self.update(&path);
            }
        }
    }

    fn finish_scan(&self) {
        *self.scanned.0.lock().unwrap() = true;
        self.scanned.1.notify_all();
    }

    /// Waits for `scan`: an answer that has to be complete needs every file.
    pub fn wait_until_scanned(&self) {
        let mut done = self.scanned.0.lock().unwrap();
        while !*done {
            done = self.scanned.1.wait(done).unwrap();
        }
    }

    pub fn close(&self) {
        // Relaxed: see `scan`.
        self.closed.store(true, Ordering::Relaxed);
        self.finish_scan();
    }

    /// The text of an open document replaces the file's.
    pub fn set_overlay(&self, path: &str, text: Arc<str>) {
        self.note(path);
        self.overlays.lock().unwrap().insert(path.into(), Overlay { text, stale: true });
    }

    pub fn remove_overlay(&self, path: &str) {
        self.overlays.lock().unwrap().remove(path);
        self.file_changed(path);
    }

    pub fn overlay(&self, path: &str) -> Option<Arc<str>> {
        self.overlays.lock().unwrap().get(path).map(|overlay| Arc::clone(&overlay.text))
    }

    pub fn file_changed(&self, path: &str) {
        if FileKind::from_path(path).is_some()
            && !path.split('/').any(|part| SKIPPED_DIRECTORIES.contains(&part))
        {
            self.note(path);
            self.changed.lock().unwrap().insert(path.into());
        }
    }

    fn note(&self, path: &str) {
        if FileKind::from_path(path).is_some_and(|kind| kind != FileKind::Script) {
            self.postponed.lock().unwrap().found(path);
        }
    }

    pub fn entries(&self, directory: &str) -> Entries {
        self.fs.get_accessible_entries(directory)
    }

    pub fn text(&self, path: &str) -> Option<Arc<str>> {
        self.overlay(path).or_else(|| self.fs.read_file(path).map(Arc::from))
    }

    /// Brings the index up to date with edits. Every query starts with it.
    fn refresh(&self) {
        let mut paths: Vec<Box<str>> = self.changed.lock().unwrap().drain().collect();
        #[expect(clippy::iter_over_hash_type, reason = "the files are indexed independently")]
        for (path, overlay) in self.overlays.lock().unwrap().iter_mut() {
            if std::mem::take(&mut overlay.stale) {
                paths.push(path.clone());
            }
        }
        for path in paths {
            self.update(&path);
        }
        self.read_postponed();
    }

    fn update(&self, path: &str) {
        let Some(kind) = FileKind::from_path(path) else {
            return;
        };
        let text = self.text(path).filter(|text| text.len() <= MAX_FILE_SIZE);
        let facts = text.map(|text| FileFacts::new(Arc::from(path), kind, &text));
        let mut state = self.state.write().unwrap();
        match facts {
            Some(facts) => state.insert(facts),
            None => state.remove(path),
        }
    }

    pub fn file(&self, path: &str) -> Option<Arc<FileFacts>> {
        self.refresh();
        let file = self.state.read().unwrap().files.get(path).cloned();
        if file.is_some() {
            return file;
        }
        self.update(path);
        self.state.read().unwrap().files.get(path).cloned()
    }

    /// The name at `offset`, with the span it is written in and whether the span is exactly the name.
    pub fn name_at(&self, path: &str, offset: u32) -> Option<(Name, Fact)> {
        let file = self.file(path)?;
        let fact = file
            .facts
            .iter()
            .filter(|fact| fact.span.touches(offset))
            .min_by_key(|fact| fact.span.end - fact.span.start)?;
        Some((self.name_of(&file, fact)?, fact.clone()))
    }

    fn name_of(&self, file: &FileFacts, fact: &Fact) -> Option<Name> {
        let scope = match fact.kind {
            NameKind::Class => match fact.import {
                Some(import) => Scope::File(self.resolve(&file.path, import_of(file, import)?)?),
                None if file.local_classes && file.defines_class(&fact.name) => {
                    Scope::File(Arc::clone(&file.path))
                }
                None => Scope::Workspace,
            },
            NameKind::Id | NameKind::CustomProperty | NameKind::Keyframes => Scope::Workspace,
            NameKind::Variable | NameKind::Placeholder | NameKind::Mixin | NameKind::Function => {
                Scope::Connected(Arc::clone(&file.path))
            }
        };
        Some(Name { kind: fact.kind, text: fact.name.clone(), scope })
    }

    /// Every place that defines or uses `name`, by file.
    pub fn occurrences(&self, name: &Name) -> Vec<Occurrences> {
        self.refresh();
        // A file can change on disk without a notification. Its new facts can only add or drop that file, so one
        // more pass is enough unless files keep changing.
        for _ in 0..3 {
            let mut changed = false;
            let result = self
                .matching_facts(name)
                .into_iter()
                .filter_map(|(file, facts)| {
                    let text = self.text(&file.path);
                    if text.as_ref().is_none_or(|text| hash(text) != file.hash) {
                        self.update(&file.path);
                        changed = true;
                    }
                    Some(Occurrences { path: Arc::clone(&file.path), text: text?, facts })
                })
                .collect();
            if !changed {
                return result;
            }
        }
        Vec::new()
    }

    fn matching_facts(&self, name: &Name) -> Vec<(Arc<FileFacts>, Vec<Fact>)> {
        let mut files: Vec<Arc<FileFacts>> = {
            let state = self.state.read().unwrap();
            let key = (name.kind, name.text.clone());
            state
                .names
                .get(&key)
                .into_iter()
                .flatten()
                .filter_map(|path| state.files.get(path).cloned())
                .collect()
        };
        if let Scope::Connected(path) = &name.scope {
            let connected = self.connected(path);
            files.retain(|file| connected.contains(&file.path));
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        files
            .into_iter()
            .filter_map(|file| {
                let local = file.local_classes && file.defines_class(&name.text);
                let facts: Vec<Fact> = file
                    .facts
                    .iter()
                    .filter(|fact| (fact.kind, &fact.name) == (name.kind, &name.text))
                    .filter(|fact| match (&name.scope, fact.import) {
                        (_, _) if name.kind != NameKind::Class => true,
                        (Scope::File(target), Some(import)) => import_of(&file, import)
                            .and_then(|specifier| self.resolve(&file.path, specifier))
                            .is_some_and(|path| path == *target),
                        (Scope::File(target), None) => file.path == *target,
                        (_, Some(_)) => false,
                        (_, None) => !local,
                    })
                    .cloned()
                    .collect();
                (!facts.is_empty()).then_some((file, facts))
            })
            .collect()
    }

    /// The stylesheets that load, or are loaded by, `path`, directly or not.
    fn connected(&self, path: &Arc<str>) -> FxHashSet<Arc<str>> {
        let files: Vec<Arc<FileFacts>> = {
            let state = self.state.read().unwrap();
            state.files.values().filter(|f| f.kind != FileKind::Script).cloned().collect()
        };
        let mut edges: FxHashMap<Arc<str>, Vec<Arc<str>>> = FxHashMap::default();
        for file in &files {
            for import in file.imports.iter().filter(|import| import.loads) {
                if let Some(target) = self.resolve(&file.path, &import.specifier) {
                    edges.entry(Arc::clone(&file.path)).or_default().push(Arc::clone(&target));
                    edges.entry(target).or_default().push(Arc::clone(&file.path));
                }
            }
        }
        let mut connected = FxHashSet::default();
        let mut stack = vec![Arc::clone(path)];
        while let Some(path) = stack.pop() {
            if connected.insert(Arc::clone(&path)) {
                stack.extend(edges.remove(&path).into_iter().flatten());
            }
        }
        connected
    }

    /// The indexed stylesheet a specifier in `from` refers to.
    pub fn resolve(&self, from: &str, specifier: &str) -> Option<Arc<str>> {
        let state = self.state.read().unwrap();
        let find = |path: &str| {
            candidates(path).into_iter().find_map(|path| {
                state.files.get_key_value(path.as_str()).map(|(path, _)| Arc::clone(path))
            })
        };
        let directory = tspath::get_directory_path(from);
        let found = find(&tspath::resolve_path(&directory, &[specifier]));
        if found.is_some() || specifier.starts_with('.') || specifier.starts_with('/') {
            return found;
        }
        // `@/styles/a.module.css`: the alias is configured in one of several tools. Accept the file the rest of the
        // path names if there is only one.
        let (_, rest) = specifier.split_once('/')?;
        let suffix = format!("/{rest}");
        let mut matches = state.files.keys().filter(|path| path.ends_with(&suffix));
        let only = matches.next()?;
        matches.next().is_none().then(|| Arc::clone(only))
    }

    /// The names of a kind that markup and scripts use, whether a stylesheet has them or not.
    pub fn used_names(&self, kind: NameKind) -> Vec<Box<str>> {
        self.refresh();
        let state = self.state.read().unwrap();
        let mut names: Vec<Box<str>> = state
            .files
            .values()
            .flat_map(|file| &file.facts)
            .filter(|fact| fact.kind == kind && fact.role == Role::Use && fact.import.is_none())
            .map(|fact| fact.name.clone())
            .collect();
        drop(state);
        names.sort_unstable();
        names.dedup();
        names
    }

    /// The TypeScript files without JSX, whether the index has read them or not.
    pub fn plain_scripts(&self) -> Vec<Box<str>> {
        self.refresh();
        let mut paths = self.postponed.lock().unwrap().scripts.clone();
        let state = self.state.read().unwrap();
        paths.extend(state.files.keys().map(|path| Box::from(&**path)));
        drop(state);
        paths.retain(|path| is_plain_script(path));
        paths.sort_unstable();
        paths.dedup();
        paths
    }

    /// The indexed files with an extension, such as `.vue`.
    pub fn files_with_extension(&self, extension: &str) -> Vec<Arc<str>> {
        self.refresh();
        let state = self.state.read().unwrap();
        let mut paths: Vec<Arc<str>> =
            state.files.keys().filter(|path| path.ends_with(extension)).cloned().collect();
        drop(state);
        paths.sort_unstable();
        paths
    }

    /// Definitions of a kind, by name, for completion. Classes that only one file can see are left out.
    pub fn defined_names(&self, kind: NameKind, visible_from: &Arc<str>) -> Vec<Box<str>> {
        self.refresh();
        let connected = matches!(
            kind,
            NameKind::Variable | NameKind::Placeholder | NameKind::Mixin | NameKind::Function
        )
        .then(|| self.connected(visible_from));
        let state = self.state.read().unwrap();
        let mut names: Vec<Box<str>> = state
            .files
            .values()
            .filter(|file| {
                file.path == *visible_from
                    || match &connected {
                        Some(connected) => connected.contains(&file.path),
                        None => kind != NameKind::Class || !file.local_classes,
                    }
            })
            .flat_map(|file| &file.facts)
            .filter(|fact| fact.kind == kind && fact.role == Role::Definition)
            .map(|fact| fact.name.clone())
            .collect();
        drop(state);
        names.sort_unstable();
        names.dedup();
        names
    }
}

fn import_of(file: &FileFacts, import: u32) -> Option<&str> {
    file.imports.get(import as usize).map(|import| &*import.specifier)
}

/// The files a Sass or CSS specifier can name.
fn candidates(path: &str) -> Vec<String> {
    let (directory, name) = path.rsplit_once('/').unwrap_or(("", path));
    let mut paths = vec![path.to_string(), format!("{directory}/_{name}")];
    for extension in ["scss", "less", "css"] {
        paths.push(format!("{path}.{extension}"));
        paths.push(format!("{directory}/_{name}.{extension}"));
        paths.push(format!("{path}/_index.{extension}"));
        paths.push(format!("{path}/index.{extension}"));
    }
    paths
}

/// The part of `text` in `span`'s node, for showing a definition.
pub fn definition_source(text: &str, kind: FileKind, span: Span) -> Option<String> {
    let (sheet, offset, source) = match kind {
        FileKind::Style(dialect) => (css::parse(text, dialect), 0, text),
        FileKind::Markup => {
            let style = html::parse(text)
                .styles
                .into_iter()
                .find(|style| style.content.touches(span.start))?;
            let source = style.content.text(text);
            (css::parse(source, style.dialect), style.content.start, source)
        }
        FileKind::Script => return None,
    };
    let position = span.start.checked_sub(offset)?;
    let node = sheet.nodes.iter().rev().find(|node| node.range.touches(position))?;
    Some(node.range.text(source).to_string())
}
