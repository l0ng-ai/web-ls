//! The components, directives and modules of Angular: those of the project from their decorators, those of packages
//! from the declarations the Angular compiler writes into their types.

use std::sync::{Arc, Mutex};

use rustc_hash::{FxHashMap, FxHashSet};
use tsrs_core::json::{self, Value};
use tsrs_core::tspath;
use tsrs_ls::autoimport::Export;
use tsrs_ls::lsconv::file_name_to_document_uri;
use tsrs_lsproto::{self as lsproto, Json};
use web_syntax::Span;

use crate::Workspace;
use crate::imports::{Imports, append, imports, quote_of, relative_path};
use crate::project::{Project, dependencies};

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
    /// The `imports` of a component.
    imports: Vec<String>,
    origin: Origin,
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
    modules: Vec<Module>,
}

/// The packages of a project, as long as its manifests are the same.
struct Installed {
    manifests: String,
    facts: Arc<Facts>,
    is_standalone_by_default: bool,
}

#[derive(Default)]
pub struct Cache {
    /// The TypeScript files of the project; those without declarations have none.
    scripts: Mutex<FxHashMap<Box<str>, Option<Arc<Facts>>>>,
    installed: Mutex<FxHashMap<Box<str>, Arc<Installed>>>,
}

impl Cache {
    pub fn file_changed(&self, path: &str) {
        self.scripts.lock().unwrap().remove(path);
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
fn declared_in_types(text: &str, package: &str, facts: &mut Facts) {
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
                imports: Vec::new(),
                origin: Origin::Package(package.into()),
            }));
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

/// Where the value of a property of an object literal starts.
fn property(object: &str, name: &str) -> Option<usize> {
    object.match_indices(name).find_map(|(at, _)| {
        let is_start =
            object[..at].ends_with(|c: char| c.is_whitespace() || matches!(c, '{' | ','));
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

fn list_names(object: &str, name: &str) -> Vec<String> {
    let Some((start, end)) = list(object, name) else {
        return Vec::new();
    };
    let items = split(&object[start..end], ',').into_iter();
    items.map(|item| identifier(item).to_string()).filter(|name| !name.is_empty()).collect()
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
    text.match_indices(decorator).filter_map(move |(at, _)| {
        let rest = &text[at + decorator.len()..];
        let object = balanced(rest)?;
        Some((object, &rest[object.len()..]))
    })
}

fn class_after(text: &str) -> &str {
    text.split_once("class ").map_or("", |(_, rest)| identifier(rest.trim_start()))
}

/// What a script of the project declares.
fn declared_in_script(text: &str, path: &str) -> Facts {
    let mut facts = Facts::default();
    for decorator in ["@Component(", "@Directive("] {
        for (object, after) in decorated(text, decorator) {
            let body = &after[..after.find("\n@").unwrap_or(after.len())];
            let selector = property(object, "selector").and_then(|at| string(&object[at..]));
            let standalone = property(object, "standalone").map(|at| &object[at..]);
            facts.declarations.push(Arc::new(Declaration {
                class: class_after(after).to_string(),
                selectors: selector.map_or_else(Vec::new, selectors),
                inputs: members(body, "@Input(", &["input", "model"]),
                outputs: members(body, "@Output(", &["output", "model"]),
                is_structural: decorator.contains("Directive") && body.contains("TemplateRef"),
                is_standalone: standalone.map(|value| value.starts_with("true")),
                imports: list_names(object, "imports"),
                origin: Origin::File(path.into()),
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
    component: String,
}

impl Workspace {
    fn scripts(&self) -> Vec<Arc<Facts>> {
        let read = |path: &str| {
            let text = self.index.text(path)?;
            let is_angular = ["@Component(", "@Directive(", "@NgModule("].iter().any(|decorator| {
                memchr::memmem::find(text.as_bytes(), decorator.as_bytes()).is_some()
            });
            is_angular.then(|| Arc::new(declared_in_script(&text, path)))
        };
        let paths = self.index.plain_scripts();
        let mut known = self.libraries.angular.scripts.lock().unwrap();
        paths
            .into_iter()
            .filter(|path| !path.ends_with(".spec.ts"))
            .filter_map(|path| known.entry(path).or_insert_with_key(|path| read(path)).clone())
            .collect()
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
        let mut is_standalone_by_default = true;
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
                is_standalone_by_default = major.is_none_or(|major| major >= 19);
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
                declared_in_types(&text, &name, &mut facts);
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
    pub(crate) fn angular_scope(&self, template: &str) -> Scope {
        let component = format!("{}.ts", template.trim_end_matches(".html"));
        let scripts = self.scripts();
        let installed = self.installed(template);
        let all = || scripts.iter().chain(std::iter::once(&installed.facts));
        let is_own = |declaration: &&Arc<Declaration>| matches!(&declaration.origin, Origin::File(path) if **path == *component);
        let own = scripts.iter().flat_map(|facts| &facts.declarations).find(is_own);
        let Some(own) = own else {
            return Scope::default();
        };
        let is_standalone = |declaration: &Declaration| {
            declaration.is_standalone.unwrap_or(installed.is_standalone_by_default)
        };

        let modules: FxHashMap<&str, &Module> = all()
            .flat_map(|facts| &facts.modules)
            .map(|module| (module.class.as_str(), module))
            .collect();
        let owner = scripts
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
            for exported in modules.get(name).into_iter().flat_map(|module| &module.exports) {
                if names.insert(exported) {
                    queue.push(exported);
                }
            }
        }

        let mut scope = Scope { component, ..Default::default() };
        let can_import = owner.is_none() && is_standalone(own);
        for declaration in all().flat_map(|facts| &facts.declarations) {
            if names.contains(declaration.class.as_str()) {
                scope.available.push(Arc::clone(declaration));
            } else if can_import && is_standalone(declaration) && !Arc::ptr_eq(declaration, own) {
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
        let Some(object) = text.find(decorator).map(|at| at + decorator.len()) else {
            return Ok(commands);
        };
        let Some(content) = balanced(&text[object..]) else {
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
            if !bound.iter().any(|(name, _)| *name == class) {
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
