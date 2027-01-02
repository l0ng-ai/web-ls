//! The components, directives and modules of Angular: those of the project from their decorators, those of packages
//! from the declarations the Angular compiler writes into their types.

use std::sync::{Arc, Mutex};

use rustc_hash::{FxHashMap, FxHashSet};
use tsrs_core::json::{self, Value};
use tsrs_core::tspath;
use tsrs_ls::autoimport::Export;
use tsrs_ls::lsconv::file_name_to_document_uri;
use tsrs_lsproto::{self as lsproto, Json};
use web_index::is_plain_script;
use web_syntax::markup::{self, Language};
use web_syntax::{Span, script};

use crate::Workspace;
use crate::document::Document;
use crate::imports::{Imports, append, imports, quote_of, relative_path};
use crate::project::{Project, dependencies};
use crate::tailwind::lists::without_comments;

pub mod rename;

/// The command of an item that also edits another file.
pub const EDIT_COMMAND: &str = "web-ls.edit";

/// One alternative of a selector: `button[mat-button]`.
#[derive(Debug, PartialEq, Eq)]
pub struct Selector {
    pub tag: Option<String>,
    pub attributes: Vec<String>,
}

/// Where a class can be imported from.
#[derive(Debug)]
enum Origin {
    File(Box<str>),
    Package(Box<str>),
}

/// A component or a directive.
#[derive(Debug)]
pub struct Declaration {
    class: String,
    pub selectors: Vec<Selector>,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    /// Whether it renders the element it is on as a template: `*name`.
    pub is_structural: bool,
    /// Whether a component can import it without a module. None if the version of Angular decides.
    is_standalone: Option<bool>,
    is_component: bool,
    /// The name of a pipe. Pipes have no selectors.
    pub pipe: Option<String>,
    /// The `imports` of a component.
    imports: Vec<String>,
    origin: Origin,
    /// Whether other files can import it.
    is_exported: bool,
    /// Where it is declared.
    file: Box<str>,
}

/// An `NgModule`.
#[derive(Debug)]
struct Module {
    class: String,
    declarations: Vec<String>,
    imports: Vec<String>,
    exports: Vec<String>,
}

#[derive(Default, Debug)]
struct Facts {
    declarations: Vec<Arc<Declaration>>,
    /// The files that components name in `templateUrl`.
    templates: Vec<(String, Arc<Declaration>)>,
    modules: Vec<Module>,
}

/// The packages of a project, as long as its manifests are the same.
struct Installed {
    manifests: String,
    facts: Arc<Facts>,
    /// None if the version of Angular is not known.
    is_standalone_by_default: Option<bool>,
}

#[derive(Default)]
pub struct Cache {
    /// The TypeScript files of the project; those without declarations have none.
    scripts: Mutex<FxHashMap<Box<str>, Option<Arc<Facts>>>>,
    /// The components of template files. None until they are asked for, and after a script changed.
    templates: Mutex<Option<FxHashMap<String, Arc<Declaration>>>>,
    installed: Mutex<FxHashMap<Box<str>, Arc<Installed>>>,
}

impl Cache {
    pub fn file_changed(&self, path: &str) {
        if is_plain_script(path) {
            self.scripts.lock().unwrap().remove(path);
            *self.templates.lock().unwrap() = None;
        }
    }
}

/// The text up to the bracket that closes the one before it. Strings can hold anything.
fn balanced(text: &str) -> Option<&str> {
    let mut depth = 0;
    let mut quote = None;
    let mut is_escaped = false;
    for (i, c) in text.char_indices() {
        if let Some(open) = quote {
            // A string ends with its line, so an apostrophe in a comment does no harm beyond it.
            if !is_escaped && c == open || c == '\n' && open != '`' {
                quote = None;
            }
            is_escaped = c == '\\' && !is_escaped;
            continue;
        }
        match c {
            '"' | '\'' | '`' => quote = Some(c),
            '(' | '[' | '{' | '<' => depth += 1,
            '>' if text[..i].ends_with('=') => {}
            ')' | ']' | '}' | '>' if depth == 0 => return Some(&text[..i]),
            ')' | ']' | '}' | '>' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// The parts between separators that are not in brackets or strings.
fn split(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut depth = 0;
    let mut quote = None;
    for (i, c) in text.char_indices() {
        match (quote, c) {
            (Some(open), _) if c == open => quote = None,
            (None, '"' | '\'' | '`') => quote = Some(c),
            (None, '(' | '[' | '{' | '<') => depth += 1,
            (None, ')' | ']' | '}' | '>') => depth -= 1,
            (None, _) if c == separator && depth == 0 => {
                parts.push(text[start..i].trim());
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(text[start..].trim());
    parts.retain(|part| !part.is_empty());
    parts
}

/// The content of the string that the text starts with.
fn string(text: &str) -> Option<&str> {
    let quote = text.chars().next().filter(|c| matches!(c, '"' | '\'' | '`'))?;
    text[1..].split(quote).next()
}

/// The identifier the text starts with.
fn identifier(text: &str) -> &str {
    let is_name = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    &text[..text.find(|c| !is_name(c)).unwrap_or(text.len())]
}

fn selectors(text: &str) -> Vec<Selector> {
    split(text, ',')
        .into_iter()
        .filter_map(|part| {
            // What it does not match does not matter for what the user can write.
            let mut wanted = String::new();
            let mut rest = part;
            while let Some((before, after)) = rest.split_once(":not(") {
                wanted.push_str(before);
                rest = after.split_once(')')?.1;
            }
            wanted.push_str(rest);
            let start = wanted.find(['[', '.', ':']).unwrap_or(wanted.len());
            let (tag, conditions) = wanted.split_at(start);
            // `.name`: the class is an attribute's value, which nobody looks for.
            if conditions.starts_with(['.', ':']) {
                return None;
            }
            let attributes = conditions
                .split('[')
                .skip(1)
                .filter_map(|attribute| attribute.split([']', '=']).next())
                .map(|name| name.replace('\\', ""))
                .collect();
            Some(Selector { tag: (!tag.is_empty()).then(|| tag.to_string()), attributes })
        })
        .collect()
}

/// `{ "a": { "alias": "b"; "required": false; }; "c": "d"; }` has `b` and `d`.
fn public_names(map: &str) -> Vec<String> {
    let Some(members) = map.trim().strip_prefix('{').and_then(balanced) else {
        return Vec::new();
    };
    split(members, ';')
        .into_iter()
        .filter_map(|member| {
            let value = member[string(member)?.len() + 2..].trim_start_matches([':', ' ']);
            let value = value.split_once("\"alias\": ").map_or(value, |(_, alias)| alias);
            string(value).map(str::to_string)
        })
        .collect()
}

/// `[typeof i1.A, typeof B]` has `A` and `B`.
fn type_names(list: &str) -> Vec<String> {
    let Some(items) = list.trim().strip_prefix('[').and_then(balanced) else {
        return Vec::new();
    };
    let items = split(items, ',').into_iter();
    items.filter_map(|item| Some(item.rsplit(['.', ' ']).next()?.to_string())).collect()
}

/// What the types of a package declare.
fn declared_in_types(text: &str, package: &str, file: &str, facts: &mut Facts) {
    for marker in ["ɵɵComponentDeclaration<", "ɵɵDirectiveDeclaration<"] {
        for (at, _) in text.match_indices(marker) {
            let Some(arguments) = balanced(&text[at + marker.len()..]) else {
                continue;
            };
            let arguments = split(arguments, ',');
            let [class, selector, _, inputs, outputs, rest @ ..] = &*arguments else {
                continue;
            };
            let class = identifier(class);
            let Some(selector) = string(selector).filter(|_| !class.starts_with('ɵ')) else {
                continue;
            };
            let start = text[..at].rfind(&format!("class {class}")).unwrap_or(at);
            facts.declarations.push(Arc::new(Declaration {
                class: class.to_string(),
                selectors: selectors(selector),
                inputs: public_names(inputs),
                outputs: public_names(outputs),
                // Its constructor takes the template, or it says how the template is typed.
                is_structural: marker.contains("Directive")
                    && (text[start..at].contains("static ngTemplate")
                        || text[start..at].split("constructor(").skip(1).any(|rest| {
                            balanced(rest).is_some_and(|own| own.contains("TemplateRef<"))
                        })),
                is_standalone: Some(rest.get(2) == Some(&"true")),
                is_component: false,
                pipe: None,
                imports: Vec::new(),
                origin: Origin::Package(package.into()),
                is_exported: true,
                file: file.into(),
            }));
        }
    }
    let marker = "ɵɵPipeDeclaration<";
    for (at, _) in text.match_indices(marker) {
        let Some(arguments) = balanced(&text[at + marker.len()..]) else {
            continue;
        };
        let arguments = split(arguments, ',');
        if let [class, name, rest @ ..] = &*arguments
            && let Some(name) = string(name)
        {
            facts.declarations.push(Arc::new(pipe(
                identifier(class),
                name,
                Some(rest.first() == Some(&"true")),
                Origin::Package(package.into()),
                file,
            )));
        }
    }
    let marker = "ɵɵNgModuleDeclaration<";
    for (at, _) in text.match_indices(marker) {
        let Some(arguments) = balanced(&text[at + marker.len()..]) else {
            continue;
        };
        if let [class, _, _, exports] = &*split(arguments, ',') {
            facts.modules.push(Module {
                class: identifier(class).to_string(),
                declarations: Vec::new(),
                imports: Vec::new(),
                exports: type_names(exports),
            });
        }
    }
}

fn pipe(
    class: &str,
    name: &str,
    is_standalone: Option<bool>,
    origin: Origin,
    file: &str,
) -> Declaration {
    Declaration {
        class: class.to_string(),
        selectors: Vec::new(),
        inputs: Vec::new(),
        outputs: Vec::new(),
        is_structural: false,
        is_standalone,
        is_component: false,
        pipe: Some(name.to_string()),
        imports: Vec::new(),
        origin,
        is_exported: true,
        file: file.into(),
    }
}

/// Whether the text at an offset is in a comment, which starts after a space, a bracket or a comma: `https://` and
/// `image/*` are none.
pub fn is_commented(text: &str, at: usize) -> bool {
    let before = &text[..at];
    let is_start = |before: &str| {
        !before.ends_with(|c: char| !c.is_whitespace() && !matches!(c, '{' | '(' | ',' | ';'))
    };
    let line = before.rsplit('\n').next().unwrap_or_default();
    line.match_indices("//").any(|(at, _)| is_start(&line[..at]))
        || before
            .rsplit_once("/*")
            .is_some_and(|(before, comment)| !comment.contains("*/") && is_start(before))
}

/// Where the value of a property of an object literal starts.
fn property(object: &str, name: &str) -> Option<usize> {
    object.match_indices(name).find_map(|(at, _)| {
        let is_start = object[..at]
            .ends_with(|c: char| c.is_whitespace() || matches!(c, '{' | ','))
            && !is_commented(object, at);
        let after = &object[at + name.len()..];
        let value = after.trim_start().strip_prefix(':')?.trim_start();
        is_start.then_some(object.len() - value.len())
    })
}

/// The span of a list of an object literal, without its brackets.
fn list(object: &str, name: &str) -> Option<(usize, usize)> {
    let start = property(object, name)?;
    let items = balanced(object[start..].strip_prefix('[')?)?;
    Some((start + 1, start + 1 + items.len()))
}

/// The names in a list of an object literal. What is not a name, such as `...shared`, stays as it is: nothing has that
/// name, so what it stands for is not known.
fn list_names(object: &str, name: &str) -> Vec<String> {
    let Some((start, end)) = list(object, name) else {
        return property(object, name).map(|at| object[at..].to_string()).into_iter().collect();
    };
    let name_of = |item| Some(identifier(item)).filter(|name| !name.is_empty()).unwrap_or(item);
    split(&object[start..end], ',').into_iter().map(|item| name_of(item).to_string()).collect()
}

/// The names of the members that a class declares: `@Input() name`, `name = input(`.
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

/// The decorators of a script that Angular's classes have, with their object and the text after it.
fn decorated<'a>(text: &'a str, decorator: &'a str) -> impl Iterator<Item = (&'a str, &'a str)> {
    script::find_in_code(text, decorator).into_iter().filter_map(move |at| {
        let rest = &text[at + decorator.len()..];
        let object = balanced(rest)?;
        Some((object, &rest[object.len()..]))
    })
}

fn class_after(text: &str) -> &str {
    text.split_once("class ").map_or("", |(_, rest)| identifier(rest.trim_start()))
}

/// Whether a script exports the class after a decorator, there or in a list.
fn is_exported(text: &str, after: &str) -> bool {
    let class = class_after(after);
    let class_at = script::find_in_code(after, "class ").first().copied();
    class_at.is_some_and(|at| !script::find_in_code(&after[..at], "export").is_empty())
        || script::find_in_code(text, "export").into_iter().any(|at| {
            let rest = text[at + "export".len()..].trim_start();
            if !rest.starts_with(['{', '/']) {
                return false;
            }
            let rest = without_comments(rest, true);
            let list = rest.trim_start().strip_prefix('{');
            let names = list.and_then(|list| list.split('}').next()).unwrap_or_default();
            // Not `Card as Other`: the name to import is that of the class.
            names.split(',').any(|name| name.trim() == class)
        })
}

/// What a script of the project declares.
fn declared_in_script(text: &str, path: &str) -> Facts {
    let mut facts = Facts::default();
    for decorator in ["@Component(", "@Directive("] {
        for (object, after) in decorated(text, decorator) {
            let body = &after[..after.find("\n@").unwrap_or(after.len())];
            let selector = property(object, "selector").and_then(|at| string(&object[at..]));
            let standalone = property(object, "standalone").map(|at| &object[at..]);
            let declaration = Arc::new(Declaration {
                class: class_after(after).to_string(),
                selectors: selector.map_or_else(Vec::new, selectors),
                inputs: members(body, "@Input(", &["input", "model"]),
                outputs: members(body, "@Output(", &["output", "model"]),
                is_structural: decorator.contains("Directive") && body.contains("TemplateRef"),
                is_standalone: standalone.map(|value| value.starts_with("true")),
                is_component: decorator == "@Component(",
                pipe: None,
                imports: list_names(object, "imports"),
                origin: Origin::File(path.into()),
                is_exported: is_exported(text, after),
                file: path.into(),
            });
            let template = property(object, "templateUrl").and_then(|at| string(&object[at..]));
            if let Some(url) = template
                && decorator == "@Component("
            {
                let template = tspath::resolve_path(&tspath::get_directory_path(path), &[url]);
                facts.templates.push((template, Arc::clone(&declaration)));
            }
            facts.declarations.push(declaration);
        }
    }
    if !facts.templates.is_empty() {
        // Who answers for a file depends on this, so it has to be what the program has: a class in a function names none.
        let named = web_mapper::templates(path, text);
        facts.templates.retain(|(template, _)| named.contains(template));
    }
    for (object, after) in decorated(text, "@Pipe(") {
        let standalone = property(object, "standalone").map(|at| &object[at..]);
        if let Some(name) = property(object, "name").and_then(|at| string(&object[at..])) {
            facts.declarations.push(Arc::new(Declaration {
                is_exported: is_exported(text, after),
                ..pipe(
                    class_after(after),
                    name,
                    standalone.map(|value| value.starts_with("true")),
                    Origin::File(path.into()),
                    path,
                )
            }));
        }
    }
    for (object, after) in decorated(text, "@NgModule(") {
        facts.modules.push(Module {
            class: class_after(after).to_string(),
            declarations: list_names(object, "declarations"),
            imports: list_names(object, "imports"),
            exports: list_names(object, "exports"),
        });
    }
    facts
}

/// The files that the `types` of a package name.
fn type_files(manifest: &Value, files: &mut Vec<String>) {
    let Value::Object(members) = manifest else {
        return;
    };
    for (key, value) in members {
        match value {
            Value::String(path) if matches!(key, "types" | "typings") => {
                if !path.contains('*') {
                    files.push(path.clone());
                }
            }
            Value::Object(_) => type_files(value, files),
            _ => {}
        }
    }
}

/// What a template can use, and what it could use after an import.
#[derive(Default)]
pub struct Scope {
    pub available: Vec<Arc<Declaration>>,
    pub importable: Vec<Arc<Declaration>>,
    /// The script of the component, and its class.
    component: String,
    /// The class of the component.
    class: String,
    /// Whether all that the component imports is known. Otherwise more can be available.
    pub is_complete: bool,
}

fn is_test(path: &str) -> bool {
    path.ends_with(".spec.ts")
}

impl Workspace {
    /// What the scripts of the project declare, without those of tests.
    fn scripts(&self) -> Vec<Arc<Facts>> {
        self.scripts_that(|path| !is_test(path))
    }

    /// And with the file itself, if that is a test.
    fn scripts_for(&self, file: &str) -> Vec<Arc<Facts>> {
        self.scripts_that(|path| !is_test(path) || path == file)
    }

    /// The scripts that declare modules, without those of tests.
    fn scripts_with_modules(&self) -> Vec<Box<str>> {
        self.scripts();
        let known = self.libraries.angular.scripts.lock().unwrap();
        let has_module = |facts: &Option<Arc<Facts>>| {
            facts.as_ref().is_some_and(|facts| !facts.modules.is_empty())
        };
        let found = known.iter().filter(|(path, facts)| !is_test(path) && has_module(facts));
        found.map(|(path, _)| path.clone()).collect()
    }

    fn scripts_that(&self, is_wanted: impl Fn(&str) -> bool) -> Vec<Arc<Facts>> {
        let read = |path: &str| {
            let text = self.index.text(path)?;
            let is_angular =
                ["@Component(", "@Directive(", "@NgModule(", "@Pipe("].iter().any(|decorator| {
                    memchr::memmem::find(text.as_bytes(), decorator.as_bytes()).is_some()
                });
            is_angular.then(|| Arc::new(declared_in_script(&text, path)))
        };
        let paths = self.index.plain_scripts();
        let mut known = self.libraries.angular.scripts.lock().unwrap();
        paths
            .into_iter()
            .filter(|path| is_wanted(path))
            .filter_map(|path| known.entry(path).or_insert_with_key(|path| read(path)).clone())
            .collect()
    }

    /// Whether a manifest above the file lists Angular.
    pub(crate) fn uses_angular(&self, path: &str) -> bool {
        path.rmatch_indices('/').any(|(at, _)| {
            let manifest = self.index.text(&format!("{}/package.json", &path[..at]));
            manifest.is_some_and(|text| text.contains("\"@angular/core\""))
        })
    }

    /// The component that names the file in `templateUrl`. Of several it is the one with the name of the template, as
    /// in the program (`web_mapper::angular_types`).
    pub(crate) fn component_of(&self, template: &str) -> Option<Arc<Declaration>> {
        if !self.uses_angular(template) {
            return None;
        }
        // The component can be in any script, and this decides who answers for the file.
        self.index.wait_until_scanned();
        let mut known = self.libraries.angular.templates.lock().unwrap();
        let components = known.get_or_insert_with(|| {
            let mut components: FxHashMap<String, Arc<Declaration>> = FxHashMap::default();
            for (template, declaration) in self.scripts().iter().flat_map(|facts| &facts.templates) {
                let is_own = |declaration: &Declaration| matches!(&declaration.origin, Origin::File(path) if path.strip_suffix(".ts") == template.strip_suffix(".html"));
                if components.get(template).is_none_or(|known| !is_own(known) && is_own(declaration)) {
                    components.insert(template.clone(), Arc::clone(declaration));
                }
            }
            components
        });
        components.get(template).cloned()
    }

    /// Reads the types of the packages that a directory's manifests list, unless they are known.
    fn installed(&self, from: &str) -> Arc<Installed> {
        let mut directories = vec![tspath::get_directory_path(from)];
        loop {
            let parent = tspath::get_directory_path(directories.last().expect("it is not empty"));
            if directories.last() == Some(&parent) {
                break;
            }
            directories.push(parent);
        }
        let read = |directory: &str, name: &str| {
            self.index.text(&tspath::combine_paths(directory, &[name, "package.json"]))
        };
        let mut manifests = String::new();
        let mut names = Vec::new();
        let mut owner = None;
        for directory in &directories {
            if let Some(text) = read(directory, "") {
                owner.get_or_insert(&**directory);
                names.extend(dependencies(&text, &["dependencies", "devDependencies"]));
                manifests.push_str(&text);
            }
        }
        let owner = owner.unwrap_or_default();
        let known = &self.libraries.angular.installed;
        if let Some(found) = known.lock().unwrap().get(owner)
            && found.manifests == manifests
        {
            return Arc::clone(found);
        }
        let mut facts = Facts::default();
        let mut is_standalone_by_default = None;
        names.sort_unstable();
        names.dedup();
        for name in names {
            let package = directories.iter().find_map(|directory| {
                let directory = tspath::combine_paths(directory, &["node_modules", &name]);
                Some((read(&directory, "")?, directory))
            });
            let Some((manifest, directory)) = package else {
                continue;
            };
            let Ok(manifest_value) = json::unmarshal(&manifest) else {
                continue;
            };
            if name == "@angular/core"
                && let Value::Object(members) = &manifest_value
                && let Some(Value::String(version)) = members.get("version")
            {
                let major = version.split('.').next().and_then(|major| major.parse::<u32>().ok());
                is_standalone_by_default = major.map(|major| major >= 19);
            }
            if !manifest.contains("\"@angular/core\"") {
                continue;
            }
            let mut files = Vec::new();
            type_files(&manifest_value, &mut files);
            let mut queue: Vec<String> =
                files.iter().map(|file| tspath::resolve_path(&directory, &[file])).collect();
            let mut seen: FxHashSet<String> = queue.iter().cloned().collect();
            while let Some(file) = queue.pop() {
                let Some(text) = self.index.text(&file) else {
                    continue;
                };
                declared_in_types(&text, &name, &file, &mut facts);
                // The parts that entry points share.
                let directory = tspath::get_directory_path(&file);
                for (at, _) in text.match_indices("from '.").chain(text.match_indices("from \".")) {
                    let Some(specifier) = string(&text[at + "from ".len()..]) else {
                        continue;
                    };
                    let path = tspath::resolve_path(&directory, &[specifier]);
                    let path = path.strip_suffix(".js").unwrap_or(&path);
                    for path in [format!("{path}.d.ts"), format!("{path}/index.d.ts")] {
                        if seen.insert(path.clone()) {
                            queue.push(path);
                        }
                    }
                }
            }
        }
        let installed =
            Arc::new(Installed { manifests, facts: Arc::new(facts), is_standalone_by_default });
        known.lock().unwrap().insert(owner.into(), Arc::clone(&installed));
        installed
    }

    /// What the component of a template has in its scope, and what it could import.
    pub(crate) fn angular_scope(&self, document: &Document, offset: u32) -> Scope {
        let template = &*document.path;
        let component =
            format!("{}.ts", template.trim_end_matches(".html").trim_end_matches(".ts"));
        // A script can have several components; the template is in the decorator before the class.
        let source = self.index.text(&component);
        let class = if let Some((_, text)) = &document.inline {
            let starts = script::find_in_code(text, "@Component(");
            let start = starts.into_iter().rfind(|at| *at <= offset as usize).unwrap_or_default();
            decorated(&text[start..], "@Component(").next().map(|(_, after)| class_after(after))
        } else {
            let name = template.rsplit('/').next().unwrap_or_default();
            source.as_deref().and_then(|script| {
                decorated(script, "@Component(")
                    .find(|(object, _)| {
                        let url = property(object, "templateUrl");
                        url.and_then(|at| string(&object[at..]))
                            .is_some_and(|url| url.rsplit('/').next() == Some(name))
                    })
                    .map(|(_, after)| class_after(after))
            })
        };
        let scripts = self.scripts_for(template);
        let installed = self.installed(template);
        let all = || scripts.iter().chain(std::iter::once(&installed.facts));
        let is_own = |declaration: &&Arc<Declaration>| {
            matches!(&declaration.origin, Origin::File(path) if **path == *component)
                && declaration.pipe.is_none()
                && class.is_none_or(|class| class == declaration.class)
        };
        // A template file belongs to the component that names it, wherever that is.
        let named = if document.inline.is_none() { self.component_of(template) } else { None };
        let own = named
            .or_else(|| scripts.iter().flat_map(|facts| &facts.declarations).find(is_own).cloned());
        let Some(own) = own else {
            return Scope::default();
        };
        // Each function of a test can have its own `class Host`.
        let is_same =
            |other: &&Arc<Declaration>| other.class == own.class && other.file == own.file;
        let declarations = scripts.iter().flat_map(|facts| &facts.declarations);
        if is_test(template) && declarations.filter(is_same).count() > 1 {
            return Scope::default();
        }
        let Origin::File(component) = &own.origin else {
            return Scope::default();
        };
        let is_standalone = |declaration: &Declaration| {
            let by_default = installed.is_standalone_by_default.unwrap_or(true);
            declaration.is_standalone.unwrap_or(by_default)
        };

        // Modules in different files can have the same name. What any of them exports can be available.
        let mut modules: FxHashMap<&str, Vec<&Module>> = FxHashMap::default();
        for module in all().flat_map(|facts| &facts.modules) {
            modules.entry(&module.class).or_default().push(module);
        }
        // The component of a test is not the one of the name that a module of another script declares.
        let own_scripts;
        let owners = if is_test(template) {
            own_scripts = self.scripts_that(|path| path == template);
            &own_scripts
        } else {
            &scripts
        };
        let owner = owners
            .iter()
            .flat_map(|facts| &facts.modules)
            .find(|module| module.declarations.contains(&own.class));
        let mut queue: Vec<&str> = match owner {
            Some(module) => {
                module.declarations.iter().chain(&module.imports).map(String::as_str).collect()
            }
            None => own.imports.iter().map(String::as_str).collect(),
        };
        let mut names: FxHashSet<&str> = queue.iter().copied().collect();
        while let Some(name) = queue.pop() {
            for exported in
                modules.get(name).into_iter().flatten().flat_map(|module| &module.exports)
            {
                if names.insert(exported) {
                    queue.push(exported);
                }
            }
        }

        let is_known = |name: &&str| {
            modules.contains_key(*name)
                || all().any(|facts| facts.declarations.iter().any(|own| own.class == **name))
        };
        // Without a module that declares it a component that is not standalone is not known yet.
        let is_certain = owner.is_some()
            || own.is_standalone == Some(true)
            || installed.is_standalone_by_default == Some(true) && own.is_standalone.is_none();
        let is_complete = is_certain && names.iter().all(is_known);
        let mut scope = Scope {
            component: component.to_string(),
            class: own.class.clone(),
            is_complete,
            ..Default::default()
        };
        let can_import = owner.is_none() && is_standalone(&own);
        for declaration in all().flat_map(|facts| &facts.declarations) {
            if names.contains(declaration.class.as_str()) {
                scope.available.push(Arc::clone(declaration));
            } else if can_import
                && is_standalone(declaration)
                && !Arc::ptr_eq(declaration, &own)
                && (declaration.is_exported || *declaration.file == **component)
            {
                scope.importable.push(Arc::clone(declaration));
            }
        }
        scope
    }

    /// The commands that import declarations into the component of the template, by class. There is none for a class
    /// that its package does not export.
    pub(crate) fn angular_imports(
        &self,
        project: &Project,
        scope: &Scope,
        wanted: &[&Declaration],
    ) -> Result<FxHashMap<String, lsproto::Command>, lsproto::Error> {
        let mut commands = FxHashMap::default();
        let text = project.text(&scope.component).map(std::borrow::Cow::Borrowed);
        let Some(text) = text else {
            return Ok(commands);
        };
        let Some(document) = self.document_with_text(&scope.component, (*text).into()) else {
            return Ok(commands);
        };
        let mut specifiers: FxHashMap<&str, String> = FxHashMap::default();
        let mut packages: FxHashMap<&str, &str> = FxHashMap::default();
        let directory = tspath::get_directory_path(&scope.component);
        for declaration in wanted {
            match &declaration.origin {
                Origin::File(path) => {
                    let path = path.strip_suffix(".ts").unwrap_or(path);
                    specifiers.insert(&declaration.class, relative_path(&directory, path));
                }
                Origin::Package(package) => {
                    packages.insert(&declaration.class, package);
                }
            }
        }
        if !packages.is_empty() {
            let mut names: Vec<&str> = packages.keys().copied().collect();
            names.sort_unstable();
            let is_wanted = |export: &Export| {
                packages.get(export.name()).is_some_and(|package| **package == *export.package_name)
            };
            let (found, _) = project.ls.importable_exports(
                project.ctx,
                project.uri,
                &names,
                true,
                usize::MAX,
                &is_wanted,
            )?;
            for export in found {
                if let Some((class, _)) = packages.get_key_value(&*export.name) {
                    specifiers.entry(class).or_insert(export.module_specifier);
                }
            }
        }

        // `imports` of the decorator.
        let decorator = "@Component(";
        let own = script::find_in_code(&text, decorator).into_iter().find_map(|at| {
            let object = at + decorator.len();
            let content = balanced(&text[object..])?;
            (class_after(&text[object + content.len()..]) == scope.class)
                .then_some((object, content))
        });
        let Some((object, content)) = own else {
            return Ok(commands);
        };
        let registered = list(content, "imports");
        let bound = imports(&text);
        let importer = Imports::new(&text, quote_of(&text));
        for declaration in wanted {
            let class = &*declaration.class;
            let Some(specifier) = specifiers.get(class) else {
                continue;
            };
            let registration = if let Some((start, end)) = registered {
                let Some((at, text)) = append(content, start, end, class) else {
                    continue;
                };
                (object + at, text)
            } else {
                let Some(brace) = content.find('{') else {
                    continue;
                };
                let after = &content[brace + 1..];
                let space = &after[..after.len() - after.trim_start().len()];
                let space = if space.is_empty() { " " } else { space };
                (object + brace + 1, format!("{space}imports: [{class}],"))
            };
            let mut insertions = vec![registration];
            let is_here =
                matches!(&declaration.origin, Origin::File(path) if **path == *scope.component);
            // A decorator cannot use a class that comes after it.
            if is_here
                && !text[..object]
                    .match_indices("class ")
                    .any(|(at, word)| identifier(&text[at + word.len()..]) == class)
            {
                continue;
            }
            if !is_here && !bound.iter().any(|(name, _)| *name == class) {
                insertions.push(importer.add(class, specifier, true));
            }
            let edits: Vec<lsproto::TextEdit> = insertions
                .into_iter()
                .map(|(at, new_text)| lsproto::TextEdit {
                    range: document.range(Span::new(at, at)),
                    new_text,
                })
                .collect();
            let uri = file_name_to_document_uri(&scope.component);
            let edit = lsproto::WorkspaceEdit {
                changes: Some(std::iter::once((uri, edits)).collect()),
                ..Default::default()
            };
            commands.insert(
                class.to_string(),
                lsproto::Command {
                    title: format!("Import {class} from {specifier}"),
                    command: EDIT_COMMAND.to_string(),
                    arguments: Some(vec![edit.to_json()]),
                    ..Default::default()
                },
            );
        }
        Ok(commands)
    }
}

/// What the components of a document can use. All but scripts have one component.
struct Scopes<'a> {
    workspace: &'a Workspace,
    document: &'a Document,
    known: FxHashMap<Option<u32>, Scope>,
}

impl<'a> Scopes<'a> {
    fn new(workspace: &'a Workspace, document: &'a Document) -> Self {
        Scopes { workspace, document, known: FxHashMap::default() }
    }

    /// Where the template starts. None for a template file, which has one component.
    fn template(&self, offset: u32) -> Option<u32> {
        let inline = self.document.inline.as_ref();
        inline.and_then(|(inline, _)| inline.at(offset)).map(|part| part.start)
    }

    fn at(&mut self, offset: u32) -> &Scope {
        let template = self.template(offset);
        self.known
            .entry(template)
            .or_insert_with(|| self.workspace.angular_scope(self.document, offset))
    }
}

/// The names of the pipes in the expressions of a template.
fn pipes(document: &Document) -> Vec<Span> {
    let text = &*document.text;
    let mut expressions = Vec::new();
    let mut pos = 0;
    while let Some(open) = text[pos..].find("{{").map(|at| pos + at + 2) {
        let end = text[open..].find("}}").map_or(text.len(), |at| open + at);
        expressions.push(Span::new(open, end));
        pos = end;
    }
    let tree = markup::parse(text, Language::Html);
    for attribute in tree.elements.iter().flat_map(|element| &element.attributes) {
        if attribute.name.text(text).starts_with(['[', '*'])
            && let Some(value) = attribute.value
        {
            expressions.push(value);
        }
    }
    pipes_in(text, &expressions)
}

fn pipes_in(text: &str, expressions: &[Span]) -> Vec<Span> {
    let names = expressions.iter().flat_map(|own| {
        web_mapper::pipe_names(text, web_mapper::Span { start: own.start, end: own.end })
    });
    names.map(|name| Span { start: name.start, end: name.end }).collect()
}

impl Workspace {
    /// The class of the pipe at the offset.
    pub(crate) fn pipe_definition(
        &self,
        document: &Document,
        offset: u32,
    ) -> Option<lsproto::Location> {
        if document.language != Some(Language::Html) || !self.is_angular(document) {
            return None;
        }
        let name = pipes(document).into_iter().find(|name| name.touches(offset))?;
        let scope = self.angular_scope(document, offset);
        let declaration = scope
            .available
            .iter()
            .chain(&scope.importable)
            .find(|own| own.pipe.as_deref() == Some(name.text(&document.text)))?;
        self.class_location(declaration)
    }

    /// The class in a package that an element or an attribute of a template is for: `<router-outlet>`, `[ngClass]`.
    /// Those of the project are the language service's to find.
    pub(crate) fn library_definition(
        &self,
        document: &Document,
        offset: u32,
    ) -> Option<lsproto::Location> {
        if document.language != Some(Language::Html) || !self.is_angular(document) {
            return None;
        }
        let text = &*document.text;
        let bare = |name: Span| -> &str {
            let name = name.text(text).trim_matches(['[', ']', '(', ')', '*']);
            name.split('.').next().unwrap_or_default()
        };
        let tree = markup::parse(text, Language::Html);
        let element = tree.elements.iter().find(|element| {
            element.open.touches(offset) || element.close.is_some_and(|close| close.touches(offset))
        })?;
        let is_tag =
            element.tag.touches(offset) || element.close.is_some_and(|close| close.touches(offset));
        let attribute =
            element.attributes.iter().map(|own| own.name).find(|own| own.touches(offset));
        let tag = element.tag.text(text);
        let names: Vec<&str> = element.attributes.iter().map(|own| bare(own.name)).collect();
        let is_on_element = |own: &Declaration| {
            own.selectors.iter().any(|selector| {
                selector.tag.as_deref().is_none_or(|own| own == tag)
                    && selector.attributes.iter().all(|own| names.contains(&own.as_str()))
            })
        };
        if !is_tag && attribute.is_none() || is_tag && !tag.contains('-') {
            return None;
        }
        let scope = self.angular_scope(document, offset);
        let mut packaged =
            scope.available.iter().filter(|own| matches!(own.origin, Origin::Package(_)));
        let found = match attribute.map(bare) {
            Some(name) if !is_tag => {
                let on_element: Vec<_> = packaged.filter(|own| is_on_element(own)).collect();
                let is_selector = |own: &&&Arc<Declaration>| {
                    own.selectors
                        .iter()
                        .any(|selector| selector.attributes.iter().any(|a| a == name))
                };
                let is_member = |own: &&&Arc<Declaration>| {
                    own.inputs.iter().chain(&own.outputs).any(|a| a == name)
                };
                on_element
                    .iter()
                    .find(is_selector)
                    .or_else(|| on_element.iter().find(is_member))
                    .copied()
            }
            _ => packaged.find(|own| {
                own.selectors.iter().any(|selector| selector.tag.as_deref() == Some(tag))
            }),
        }?;
        self.class_location(found)
    }

    fn class_location(&self, declaration: &Declaration) -> Option<lsproto::Location> {
        let text = self.index.text(&declaration.file)?;
        let class = format!("class {}", declaration.class);
        let at = text.match_indices(&class).map(|(at, _)| at).find(|at| {
            !text[at + class.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_')
        })? + "class ".len();
        let file = self.other_document(&declaration.file, text);
        Some(file.location(Span::new(at, at + declaration.class.len())))
    }

    /// The component, directive or pipe that the element or the name at the offset of a template is for, and its class.
    pub(crate) fn template_target(
        &self,
        document: &Document,
        offset: u32,
    ) -> Option<(Arc<Declaration>, lsproto::Location)> {
        let text = &*document.text;
        let is_pipe = pipes(document).into_iter().find(|name| name.touches(offset));
        let tree = markup::parse(text, Language::Html);
        let is_tag = tree.elements.iter().find(|element| {
            element.tag.touches(offset) || element.close.is_some_and(|close| close.touches(offset))
        });
        let is_wanted = |own: &&Arc<Declaration>| match (is_pipe, is_tag) {
            (Some(name), _) => own.pipe.as_deref() == Some(name.text(text)),
            (None, Some(element)) => {
                let tag = element.tag.text(text);
                own.selectors.iter().any(|selector| selector.tag.as_deref() == Some(tag))
            }
            _ => false,
        };
        if is_pipe.is_none() && is_tag.is_none_or(|element| !element.tag.text(text).contains('-')) {
            return None;
        }
        let scope = self.angular_scope(document, offset);
        let declaration = scope.available.iter().find(is_wanted)?;
        Some((Arc::clone(declaration), self.class_location(declaration)?))
    }

    /// The component, directive or pipe that the word at the offset of a script names: its class, or an import of it.
    pub(crate) fn script_target(
        &self,
        path: &str,
        text: &str,
        word: &str,
    ) -> Option<Arc<Declaration>> {
        if !word.starts_with(|c: char| c.is_ascii_uppercase()) {
            return None;
        }
        let is_imported = imports(text).iter().any(|(name, _)| *name == word);
        self.scripts()
            .iter()
            .flat_map(|facts| &facts.declarations)
            .find(|own| own.class == word && (*own.file == *path || is_imported))
            .cloned()
    }

    /// Where templates use the component, directive or pipe.
    pub(crate) fn template_uses(&self, declaration: &Declaration) -> Vec<lsproto::Location> {
        let mut names: Vec<&str> = declaration.pipe.as_deref().into_iter().collect();
        for selector in &declaration.selectors {
            names.extend(selector.tag.as_deref().filter(|tag| tag.contains('-')));
            if selector.tag.as_deref().is_none_or(|tag| !tag.contains('-')) {
                names.extend(selector.attributes.first().map(String::as_str));
            }
        }
        let is_used = |text: &str| {
            names
                .iter()
                .any(|name| memchr::memmem::find(text.as_bytes(), name.as_bytes()).is_some())
        };
        let mut found = Vec::new();
        let templates = self.index.files_with_extension(".html");
        let templates = templates.iter().filter_map(|path| {
            let text = self.index.text(path).filter(|text| is_used(text))?;
            self.document_with_text(path, text).filter(|document| self.is_angular(document))
        });
        let scripts = self.scripts();
        let inline = scripts
            .iter()
            .flat_map(|facts| &facts.declarations)
            .filter(|own| own.is_component)
            .map(|own| &*own.file)
            .collect::<std::collections::BTreeSet<&str>>()
            .into_iter()
            .filter_map(|path| {
                let text = self.index.text(path).filter(|text| is_used(text))?;
                self.inline_document(path, text)
            });
        for document in templates.chain(inline) {
            let text = &*document.text;
            let mut uses: Vec<Span> = Vec::new();
            if declaration.pipe.is_some() {
                uses.extend(
                    pipes(&document).iter().filter(|name| names.contains(&name.text(text))),
                );
            } else {
                for element in &markup::parse(text, Language::Html).elements {
                    if names.contains(&element.tag.text(text)) {
                        uses.push(element.tag);
                        uses.extend(element.close);
                        continue;
                    }
                    let is_name = |span: &Span| {
                        names.contains(&span.text(text).trim_matches(['[', ']', '(', ')', '*']))
                    };
                    uses.extend(element.attributes.iter().map(|own| own.name).find(is_name));
                }
            }
            let mut scopes = Scopes::new(self, &document);
            uses.retain(|span| {
                let available = &scopes.at(span.start).available;
                available
                    .iter()
                    .any(|own| own.class == declaration.class && own.file == declaration.file)
            });
            found.extend(uses.into_iter().map(|span| document.location(span)));
        }
        found
    }

    /// The template or the styles that a path in the decorator of a component names.
    pub(crate) fn component_file(
        &self,
        document: &Document,
        offset: u32,
    ) -> Option<lsproto::Location> {
        let text = &*document.text;
        let before = &text[..offset as usize];
        let line = &before[before.rfind('\n').map_or(0, |at| at + 1)..];
        let quote = line.rfind(['"', '\'', '`'])?;
        let mark = line[quote..].chars().next()?;
        let start = offset as usize - (line.len() - quote) + 1;
        let end = start + text[start..].find(mark)?;
        let property = before[..start - 1].trim_end_matches(|c: char| {
            c.is_whitespace()
                || matches!(c, '[' | ',' | '"' | '\'' | '`' | '.' | '/' | '-')
                || c.is_ascii_alphanumeric()
        });
        let names = &before[..property.len()];
        let is_path = ["templateUrl", "styleUrl", "styleUrls"]
            .iter()
            .any(|name| names.strip_suffix(':').is_some_and(|own| own.trim_end().ends_with(name)));
        if !is_path || !text.contains("@Component") {
            return None;
        }
        let directory = tspath::get_directory_path(&document.path);
        let path = tspath::resolve_path(&directory, &[&text[start..end]]);
        self.index.text(&path)?;
        Some(lsproto::Location {
            uri: file_name_to_document_uri(&path),
            range: lsproto::Range::default(),
        })
    }

    /// The pipes that the component of the template does not import.
    pub(crate) fn missing_pipes(&self, document: &Document) -> Vec<lsproto::Diagnostic> {
        if !self.is_angular(document) {
            return Vec::new();
        }
        let text = &*document.text;
        let mut result = Vec::new();
        let mut scopes = Scopes::new(self, document);
        for name in pipes(document) {
            let scope = scopes.at(name.start);
            let own = name.text(text);
            let is_available =
                scope.available.iter().any(|declaration| declaration.pipe.as_deref() == Some(own));
            // Without Angular's types nothing is known.
            let is_known = scope.is_complete;
            if is_available || !is_known {
                continue;
            }
            result.push(lsproto::Diagnostic {
                range: document.range(name),
                severity: Some(lsproto::DiagnosticSeverity::ERROR),
                code: Some(lsproto::IntegerOrString { integer: Some(8004), ..Default::default() }),
                source: Some("angular".to_string()),
                message: lsproto::StringOrMarkupContent {
                    string: Some(format!("No pipe found with name '{own}'.")),
                    ..Default::default()
                },
                ..Default::default()
            });
        }
        result
    }
}

impl Declaration {
    pub fn class(&self) -> &str {
        &self.class
    }

    /// Where it comes from, to show with it.
    pub fn origin(&self) -> &str {
        match &self.origin {
            Origin::File(path) => path.rsplit('/').next().unwrap_or(path),
            Origin::Package(package) => package,
        }
    }
}

impl Selector {
    pub fn can_be_on(&self, tag: &str) -> bool {
        self.tag.as_deref().is_none_or(|own| own == tag)
    }

    /// The attribute that an element needs for the selector to match.
    pub fn missing_attribute(&self, written: &FxHashSet<&str>) -> Option<&str> {
        self.attributes.iter().map(String::as_str).find(|name| !written.contains(name))
    }
}
