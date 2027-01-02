//! Renames of the names that Angular's templates use: selectors, inputs, outputs, pipes and `#name`.
//!
//! The language service follows the members of a class, but a template names them through a selector, which is a string.
//! So these names are followed here, from the class to every template of the project. A rename that cannot change all of
//! them is refused: half of one breaks the project.

use std::sync::Arc;

use tsrs_core::collections::OrderedMap;
use tsrs_core::tspath;
use tsrs_lsproto::{self as lsproto, DocumentUri};
use web_index::is_plain_script;
use web_mapper::angular_names::{Class, Member, Written};
use web_syntax::Span;
use web_syntax::css::NodeKind;
use web_syntax::markup::{self, Element, Language};
use web_syntax::script::angular_pattern_end;

use super::{Declaration, Origin, Scope, Scopes, is_test, pipes, pipes_in, split, string};
use crate::declared::words as identifiers;
use crate::document::Document;
use crate::imports::{Imported, imported};
use crate::rename::in_inline_template;
use crate::{Workspace, data};

/// The error is for the user.
type Result<T> = std::result::Result<T, String>;

pub const IN_PACKAGE: &str =
    "You cannot rename elements that are defined in a 'node_modules' folder.";

/// A class of the project and its script.
#[derive(Clone)]
struct Source {
    path: Box<str>,
    text: Arc<str>,
    class: Class,
}

impl Source {
    fn is(&self, other: &Source) -> bool {
        self.path == other.path && self.class.range == other.class.range
    }

    fn is_test(&self) -> bool {
        is_test(&self.path)
    }

    /// Whether other scripts can import it: a test can keep its classes to itself.
    fn is_shared(&self) -> bool {
        let declared = format!("class {}", self.class.name);
        let code = &self.text[self.class.range.clone()];
        let before = code.find(&declared).map_or(code, |at| &code[..at]);
        let mut words = before.split_whitespace().rev();
        !self.is_test()
            || words.find(|word| !matches!(*word, "abstract" | "default")) == Some("export")
    }

    fn is_in(&self, available: &[Arc<Declaration>]) -> bool {
        available.iter().any(|own| {
            own.class == self.class.name
                && matches!(&own.origin, Origin::File(path) if **path == *self.path)
        })
    }

    fn has(&self, name: &str, part: Part) -> bool {
        self.class
            .selector
            .as_ref()
            .is_some_and(|own| !in_selector(&own.text, name, part).is_empty())
    }

    fn show(&self) -> String {
        format!("{} in {}", self.class.name, tspath::get_base_file_name(&self.path))
    }
}

#[expect(clippy::large_enum_variant, reason = "there is one at a time")]
enum Kind {
    Tag,
    Pipe,
    /// What an attribute names: an input, an output, or only a part of the selector.
    Attribute(Source, Option<Member>),
}

/// The name to rename.
pub struct Target {
    name: String,
    kind: Kind,
    /// The class it is of and its file, if the project has several with the name.
    class: Option<(String, Box<str>)>,
    /// Where the user is.
    pub range: lsproto::Range,
}

impl Target {
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The member of a class that has the name. The language service renames it, and `complete_names` the rest.
    pub fn member(&self, workspace: &Workspace) -> Option<lsproto::Location> {
        let Kind::Attribute(source, Some(member)) = &self.kind else {
            return None;
        };
        let start = member.name.start;
        let span = Span::new(start, start + member.name.text.len());
        let document = workspace.other_document(&source.path, Arc::clone(&source.text));
        member.alias.is_none().then(|| document.location(span))
    }
}

#[derive(Default)]
struct Edits(OrderedMap<DocumentUri, Vec<lsproto::TextEdit>>);

impl Edits {
    fn add(&mut self, document: &Document, start: usize, old: &str, new: &str) {
        let range = document.range(Span::new(start, start + old.len()));
        let edits = self.0.entry(document.uri()).or_default();
        if !edits.iter().any(|edit| edit.range == range) {
            edits.push(lsproto::TextEdit { range, new_text: new.to_string() });
        }
    }

    fn has(&self, document: &Document, start: usize) -> bool {
        let start = document.range(Span::new(start, start)).start;
        let edits = self.0.get(&document.uri());
        edits.is_some_and(|edits| edits.iter().any(|edit| edit.range.start == start))
    }

    fn remove(&mut self, document: &Document, start: usize) {
        let start = document.range(Span::new(start, start)).start;
        if let Some(edits) = self.0.get_mut(&document.uri()) {
            edits.retain(|edit| edit.range.start != start);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Tag,
    Attribute,
}

/// The one that is meant, if there is only one.
fn only<'a>(
    available: &'a [Arc<Declaration>],
    is_own: &dyn Fn(&Declaration) -> bool,
) -> Option<&'a Declaration> {
    let mut found = available.iter().filter(|own| is_own(own));
    let first = found.next()?;
    let is_same = |own: &Arc<Declaration>| own.class == first.class && own.file == first.file;
    found.all(is_same).then_some(&**first)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_' | '$')
}

/// Where a selector or markup has the name as a whole word. In an expression `a-b` is two: `identifiers`.
fn words<'a>(text: &'a str, name: &'a str) -> impl Iterator<Item = usize> + 'a {
    text.match_indices(name).map(|(at, _)| at).filter(move |at| {
        !text[..*at].ends_with(is_word) && !text[at + name.len()..].starts_with(is_word)
    })
}

/// Where a selector has the name of an element or an attribute.
fn in_selector(selector: &str, name: &str, part: Part) -> Vec<usize> {
    words(selector, name)
        .filter(|&at| {
            let before = &selector[..at];
            let is_condition = before.rfind('[').is_some_and(|open| !before[open..].contains(']'));
            match part {
                Part::Attribute => before.trim_end().ends_with('['),
                Part::Tag => {
                    !is_condition && !before.ends_with(['.', '#', ':', '@', '%', '/', '"', '\''])
                }
            }
        })
        .collect()
}

/// The element of the selector whose attribute comes next.
fn tag_before(selector: &str) -> &str {
    let start = selector.rfind([' ', ',', '>', '+', '~', '(']).map_or(0, |at| at + 1);
    selector[start..].split(['[', '.', '#', ':']).next().unwrap_or_default()
}

fn in_html(name: &str, tag: &str) -> String {
    format!("'{name}' is also an attribute of HTML for '<{tag}>', which would lose it.")
}

/// Like `in_selector`, for one that is not a class's own: `img[loading]` has an attribute of HTML.
fn in_foreign_selector(selector: &str, name: &str, part: Part) -> Vec<usize> {
    let mut found = in_selector(selector, name, part);
    found.retain(|&at| {
        part == Part::Tag || data::html().attribute(tag_before(&selector[..at]), name).is_none()
    });
    found
}

/// Whether all elements that one of the selectors finds are found by the other, or those of one alternative in each:
/// `app-icon` and `app-icon,[appIcon]`.
fn is_same_element(one: &str, other: &str) -> bool {
    /// A tag, what an element has to have, and what it cannot have.
    type Alternative = (String, Vec<String>, Vec<Simple>);
    type Simple = (String, Vec<String>);
    let read = |part: &str| -> Simple {
        let (tag, conditions) = part.split_at(part.find(['[', '.', ':']).unwrap_or(part.len()));
        let conditions = conditions.replace(['"', '\'', ']', ' '], "").replace('.', "[.");
        let conditions = conditions.split('[').filter(|own| !own.is_empty());
        (tag.trim().trim_end_matches('*').to_string(), conditions.map(str::to_string).collect())
    };
    let parts = |selector: &str| -> Vec<Alternative> {
        let read = |part: &str| {
            let (mut wanted, mut unwanted) = (String::new(), Vec::new());
            let mut rest = part;
            while let Some((before, after)) = rest.split_once(":not(") {
                wanted.push_str(before);
                let (not, after) = after.split_once(')').unwrap_or((after, ""));
                unwanted.push(read(not));
                rest = after;
            }
            wanted.push_str(rest);
            let (tag, conditions) = read(&wanted);
            (tag, conditions, unwanted)
        };
        split(selector, ',').into_iter().map(read).collect()
    };
    let (one, other) = (parts(one), parts(other));
    let has = |own: &Alternative, tag: &str, conditions: &[String]| {
        (tag.is_empty() || own.0 == tag)
            && conditions.iter().all(|wanted| {
                // `[size]` is there in `[size="1"]`, too.
                let is_wanted = |own: &String| {
                    own == wanted
                        || own.strip_prefix(&**wanted).is_some_and(|rest| rest.starts_with('='))
                };
                own.1.iter().any(is_wanted)
            })
    };
    let is_excluded = |own: &Alternative, other: &Alternative| {
        own.2.iter().any(|(tag, conditions)| has(other, tag, conditions))
    };
    let is_in = |own: &Alternative, all: &Alternative| has(own, &all.0, &all.1);
    one.iter().any(|one| {
        other.iter().any(|other| {
            (is_in(one, other) || is_in(other, one))
                && !is_excluded(one, other)
                && !is_excluded(other, one)
        })
    })
}

/// The names of what a script exports where it declares it, and of its classes.
fn exported_names(text: &str) -> Vec<&str> {
    let declared = ["export ", "class "].into_iter().flat_map(|mark| {
        text.match_indices(mark).filter_map(|(at, _)| {
            let is_kind = |word: &&str| {
                matches!(
                    *word,
                    "export"
                        | "default"
                        | "declare"
                        | "abstract"
                        | "async"
                        | "class"
                        | "const"
                        | "enum"
                        | "function"
                        | "interface"
                        | "let"
                        | "type"
                        | "var"
                )
            };
            let mut words = text[at..].split_whitespace().skip_while(is_kind);
            let word = words.next()?;
            let end = word.find(|c: char| !is_word(c) || c == '-').unwrap_or(word.len());
            Some(&word[..end]).filter(|own| !own.is_empty())
        })
    });
    declared.collect()
}

/// Where a script exports what another one declares: `export { Name } from './name'`.
fn passed_on(text: &str) -> Vec<std::ops::Range<usize>> {
    let lists = text.match_indices("export {").filter_map(|(at, _)| {
        let end = at + text[at..].find('}')?;
        text[end + 1..].trim_start().starts_with("from").then_some(at..end)
    });
    lists.collect()
}

/// Whether a class extends one whose name its script gives to several.
fn is_ambiguous(family: &[Source]) -> bool {
    family.iter().skip(1).any(|own| {
        let base = own.class.base.as_deref().unwrap_or_default();
        identifiers(&own.text, &format!("class {base}")).count() > 1
    })
}

fn is_on_same(one: &Source, other: &Source) -> bool {
    let selectors = one.class.selector.as_ref().zip(other.class.selector.as_ref());
    selectors.is_some_and(|(one, other)| is_same_element(&one.text, &other.text))
}

/// What a selector can match: an element, or the template that `*name` makes of it.
struct Host<'a> {
    tag: &'a str,
    /// The names without brackets, with the values of those that have none.
    attributes: Vec<(&'a str, Option<&'a str>)>,
}

impl Host<'_> {
    fn matches(&self, selector: &str) -> bool {
        split(selector, ',').into_iter().any(|part| self.matches_part(part))
    }

    fn matches_part(&self, part: &str) -> bool {
        let mut wanted = String::new();
        let mut rest = part;
        while let Some((before, after)) = rest.split_once(":not(") {
            let Some((excluded, after)) = after.split_once(')') else {
                return false;
            };
            if self.matches(excluded) {
                return false;
            }
            wanted.push_str(before);
            rest = after;
        }
        wanted.push_str(rest);
        let (tag, mut conditions) =
            wanted.split_at(wanted.find(['[', '.', ':']).unwrap_or(wanted.len()));
        if wanted.is_empty() || !matches!(tag, "" | "*") && tag != self.tag {
            return false;
        }
        while !conditions.is_empty() {
            if let Some(after) = conditions.strip_prefix('[') {
                let Some((condition, after)) = after.split_once(']') else {
                    return false;
                };
                let (name, value) = condition.split_once('=').unwrap_or((condition, ""));
                let (name, value) = (name.replace('\\', ""), value.trim_matches(['"', '\'']));
                let has = self.attributes.iter().any(|(own, own_value)| {
                    *own == name && (value.is_empty() || *own_value == Some(value))
                });
                if !has {
                    return false;
                }
                conditions = after;
            } else if let Some(after) = conditions.strip_prefix('.') {
                let (name, after) =
                    after.split_at(after.find(['[', '.', ':']).unwrap_or(after.len()));
                let classes = self.attributes.iter().filter(|(own, _)| *own == "class");
                let mut classes = classes.filter_map(|(_, value)| *value);
                if !classes.any(|value| value.split_whitespace().any(|own| own == name)) {
                    return false;
                }
                conditions = after;
            } else {
                return false;
            }
        }
        true
    }

    /// Whether a class of a package is on it, as far as is known.
    fn can_have(&self, own: &Declaration) -> bool {
        own.selectors.iter().any(|selector| {
            selector.can_be_on(self.tag)
                && selector
                    .attributes
                    .iter()
                    .all(|name| self.attributes.iter().any(|(own, _)| own == name))
        })
    }
}

/// How an attribute names something.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    Static,
    Input,
    Output,
    TwoWay,
    Structural,
}

/// The name in `[name]` and the like, and where it starts.
fn binding(text: &str) -> (Form, usize, &str) {
    let forms = [
        ("[(", ")]", Form::TwoWay),
        ("[", "]", Form::Input),
        ("(", ")", Form::Output),
        ("*", "", Form::Structural),
        ("bindon-", "", Form::TwoWay),
        ("bind-", "", Form::Input),
        ("on-", "", Form::Output),
    ];
    let found = forms.iter().find_map(|(open, close, form)| {
        let name = text.strip_prefix(open)?.strip_suffix(close)?;
        Some((*form, open.len(), name))
    });
    found.unwrap_or((Form::Static, 0, text))
}

struct Binding<'a> {
    form: Form,
    start: usize,
    name: &'a str,
}

fn bindings<'a>(text: &'a str, element: &Element) -> Vec<Binding<'a>> {
    let read = |attribute: &web_syntax::html::Attribute| {
        let (form, start, name) = binding(attribute.name.text(text));
        Binding { form, start: attribute.name.start as usize + start, name }
    };
    element.attributes.iter().map(read).collect()
}

/// What the selectors see for a binding of the element.
fn host<'a>(text: &'a str, element: &Element, own: &Binding<'a>) -> Host<'a> {
    if own.form == Form::Structural {
        return Host { tag: "ng-template", attributes: vec![(own.name, None)] };
    }
    let attributes = element.attributes.iter().filter_map(|attribute| {
        let (form, _, name) = binding(attribute.name.text(text));
        let value = attribute.value.filter(|_| form == Form::Static).map(|value| value.text(text));
        (form != Form::Structural).then_some((name, value))
    });
    Host { tag: element.tag.text(text), attributes: attributes.collect() }
}

/// The parts of the text between a function's quotes: `querySelector("app-card")`.
fn queried(text: &str) -> impl Iterator<Item = (usize, &str)> {
    ["querySelector", "querySelectorAll", "closest", "matches", "By.css"].iter().flat_map(
        move |function| {
            words(text, function).filter_map(move |at| {
                let start = at + function.len();
                let open = start + text[start..].find('(')?;
                let is_call = open == start || text[start..].starts_with('<');
                let quote =
                    open + 1 + (text[open + 1..].len() - text[open + 1..].trim_start().len());
                let content = string(&text[quote..]).filter(|_| is_call)?;
                Some((quote + 1, content))
            })
        },
    )
}

/// Whether a message of the template depends on the name: `{name, plural, =1 {one} other {more}}`. This is not in the
/// translated code.
fn in_message(text: &str, name: &str) -> bool {
    text.match_indices(',').any(|(at, _)| {
        let kind = text[at + 1..].trim_start();
        let kinds = ["plural", "selectordinal", "select"];
        let rest = kinds.iter().find_map(|own| kind.strip_prefix(own));
        rest.is_some_and(|rest| rest.trim_start().starts_with(',')) && {
            let value = &text[text[..at].rfind('{').map_or(at, |open| open + 1)..at];
            identifiers(value, name).any(|at| !value[..at].ends_with('.'))
        }
    })
}

fn message(name: &str) -> String {
    format!(
        "'{name}' is in a message such as '{{{name}, plural, ...}}', where it cannot be renamed."
    )
}

/// Where an expression has the member `name` of its class, and whether that is `{ name }`, which is also a key.
fn members_in(code: &str, name: &str) -> Vec<(usize, bool)> {
    let mut pattern = 0;
    let mut open = Vec::new();
    let mut quote = None;
    let mut found = Vec::new();
    let mut names = identifiers(code, name).peekable();
    for (at, c) in code.char_indices() {
        let is_name = names.next_if_eq(&at).is_some();
        if at < pattern {
            continue;
        }
        if is_name && quote.is_none() {
            let before = code[..at].trim_end();
            let after = code[at + name.len()..].trim_start();
            let object = before
                .strip_suffix('.')
                .filter(|object| !object.ends_with(".."))
                .map(|object| object.trim_end_matches('?'));
            let is_other = object.is_some_and(|object| {
                object
                    .strip_suffix("this")
                    .is_none_or(|before| before.ends_with(|c| is_word(c) && c != '-'))
            });
            let is_pipe = before.ends_with('|') && !before.ends_with("||");
            let is_in_object = open.last() == Some(&'{') && before.ends_with(['{', ',']);
            let is_key = is_in_object && after.starts_with(':');
            if !is_other && !is_key && !is_pipe {
                found.push((at, is_in_object && after.starts_with([',', '}'])));
            }
        }
        match (quote, c) {
            // The character after it is not read.
            (Some(_), '\\') => pattern = at + 2,
            (Some(own), _) if own == c => quote = None,
            (None, '"' | '\'') => quote = Some(c),
            (None, '/') => pattern = angular_pattern_end(code, at).unwrap_or_default(),
            (None, '(' | '[' | '{') => open.push(c),
            (None, ')' | ']' | '}') => {
                open.pop();
            }
            _ => {}
        }
    }
    found
}

/// The conditions of blocks and the values of `@let`, which can have pipes, too.
fn block_expressions(text: &str) -> Vec<Span> {
    let mut found = Vec::new();
    for (at, _) in text.match_indices('@') {
        let word = at
            + 1
            + text[at + 1..].find(|c: char| !c.is_ascii_alphabetic() && c != ' ').unwrap_or(0);
        if text[at..].starts_with("@let ") {
            let end = text[at..].find(';').map_or(text.len(), |end| at + end);
            found.push(Span::new(at, end));
        } else if text[word..].starts_with('(') {
            let mut depth = 0;
            let end = text[word..].find(|c| {
                depth += i32::from(c == '(') - i32::from(c == ')');
                depth == 0
            });
            found.push(Span::new(word, end.map_or(text.len(), |end| word + end)));
        }
    }
    found
}

/// Renames the member `name` of its component in a template. False if a variable of the template can have the name, too.
fn rename_members(
    document: &Document,
    template: Span,
    name: &str,
    new: &str,
    edits: &mut Edits,
) -> bool {
    let text = template.text(&document.text);
    if identifiers(text, name).next().is_none() {
        return true;
    }
    let is_variable = |at: usize| {
        let before = text[..at].trim_end();
        text[..at].ends_with(['#', '-']) && !text[..at].ends_with("bind-")
            || ["let", "as"]
                .iter()
                .any(|word| before.strip_suffix(word).is_some_and(|rest| !rest.ends_with(is_word)))
            || before.ends_with('(') && text[at + name.len()..].trim_start().starts_with("of ")
    };
    let mut expressions = block_expressions(&document.text);
    for (at, mark) in document.text.match_indices("{{") {
        let start = at + mark.len();
        let end = document.text[start..].find("}}").map_or(document.text.len(), |end| start + end);
        expressions.push(Span::new(start, end));
    }
    for attribute in markup::parse(&document.text, Language::Html)
        .elements
        .iter()
        .flat_map(|own| &own.attributes)
    {
        let (form, _, _) = binding(attribute.name.text(&document.text));
        expressions.extend(attribute.value.filter(|_| form != Form::Static));
    }
    expressions.retain(|own| template.touches(own.start) && !own.is_empty());
    let has_name = |own: &&Span| identifiers(own.text(&document.text), name).next().is_some();
    for own in expressions.iter().filter(has_name) {
        let code = own.text(&document.text);
        if code.contains('`') || identifiers(text, name).any(is_variable) {
            return false;
        }
        for (at, is_shorthand) in members_in(code, name) {
            let key = if is_shorthand { format!("{name}: ") } else { String::new() };
            edits.add(document, own.start as usize + at, name, &format!("{key}{new}"));
        }
    }
    true
}

/// How long the expression after `${` is. A `>` in it closes nothing.
fn interpolated(text: &str) -> usize {
    let mut depth = 0;
    let mut quote = None;
    let mut is_escaped = false;
    for (at, c) in text.char_indices() {
        match (quote, c) {
            _ if is_escaped => is_escaped = false,
            (Some(_), '\\') => is_escaped = true,
            (Some(open), _) if c == open => quote = None,
            (None, '"' | '\'' | '`') => quote = Some(c),
            (None, '{') => depth += 1,
            (None, '}') if depth == 0 => return at,
            (None, '}') => depth -= 1,
            _ => {}
        }
    }
    text.len()
}

fn pipe_names(document: &Document) -> Vec<Span> {
    let mut found = pipes(document);
    let mut others = block_expressions(&document.text);
    // Those in `${...}` of a template string.
    for (at, mark) in document.text.match_indices("${") {
        let start = at + mark.len();
        others.push(Span::new(start, start + interpolated(&document.text[start..])));
    }
    found.extend(pipes_in(&document.text, &others));
    found
}

impl Workspace {
    /// The classes in the scripts of the project that mention the name.
    fn classes_with(&self, name: &str) -> Vec<Source> {
        let has = |text: &str, part: &str| {
            memchr::memmem::find(text.as_bytes(), part.as_bytes()).is_some()
        };
        let scripts = self.index.plain_scripts().into_iter();
        scripts
            .filter(|path| !path.ends_with(".d.ts") && !path.contains("/node_modules/"))
            .filter_map(|path| {
                let text = self.index.text(&path)?;
                (has(&text, name) && has(&text, "@angular/core")).then_some((path, text))
            })
            .flat_map(|(path, text)| {
                let classes = web_mapper::angular_classes(&path, &text);
                classes.into_iter().map(move |class| Source {
                    path: path.clone(),
                    text: Arc::clone(&text),
                    class,
                })
            })
            .collect()
    }

    /// The class and those that extend it. An error if it is not known whether one does.
    fn family(&self, source: &Source) -> Result<Vec<Source>> {
        let mut family = vec![source.clone()];
        let mut next = 0;
        while let Some(base) = family.get(next).cloned() {
            next += 1;
            let class = &base.class.name;
            if class.is_empty() {
                continue;
            }
            let others = self.other_names(class);
            let named = others.iter().chain([class]).flat_map(|name| self.classes_with(name));
            for own in named {
                let Some(name) = own.class.base.as_deref() else {
                    continue;
                };
                if family.iter().any(|known| known.is(&own)) {
                    continue;
                }
                match self.declared(&own.path, name) {
                    Some(found) if found.name == *class && found.file == base.path => {
                        family.push(own);
                    }
                    Some(_) => {}
                    None => {
                        let imported = imported(&own.text);
                        let is_one =
                            |name: &str| name == class || others.iter().any(|own| own == name);
                        let is_original = |own: &Imported| own.name == name && is_one(own.original);
                        if is_one(name) || imported.iter().any(is_original) {
                            return Err(format!(
                                "It is not known whether {} extends {}.",
                                own.show(),
                                base.show()
                            ));
                        }
                    }
                }
            }
        }
        Ok(family)
    }

    /// An error if a script has one of the classes under the name of another class. What a component can use is known
    /// by name only, so there it would be the wrong one.
    fn check_disguised<'a>(&self, own: impl IntoIterator<Item = &'a Source>) -> Result<()> {
        for own in own {
            let scripts = self.scripts();
            let installed = self.installed(&own.path);
            let is_class = |name: &str| {
                let mut all = scripts.iter().chain(std::iter::once(&installed.facts));
                all.any(|facts| facts.declarations.iter().any(|own| own.class == name))
            };
            if self.other_names(&own.class.name).iter().any(|name| is_class(name)) {
                return Err(format!(
                    "{} is also imported under the name of another class.",
                    own.show()
                ));
            }
        }
        Ok(())
    }

    /// The templates that mention the name: files, and those in decorators.
    fn templates_with(&self, name: &str) -> Vec<Document> {
        let has = |text: &str| memchr::memmem::find(text.as_bytes(), name.as_bytes()).is_some();
        let files = self.index.files_with_extension(".html").into_iter().filter_map(|path| {
            let text = self.index.text(&path).filter(|text| has(text))?;
            self.document_with_text(&path, text)
        });
        let scripts = self.index.plain_scripts().into_iter().filter_map(|path| {
            let text = self.index.text(&path).filter(|text| has(text))?;
            self.inline_document(&path, text)
        });
        files.chain(scripts).filter(|own| !own.path.contains("/node_modules/")).collect()
    }

    /// What packages declare for the files of a directory.
    fn is_packaged(&self, path: &str, test: impl Fn(&Declaration) -> bool) -> bool {
        self.installed(path).facts.declarations.iter().any(|own| test(own))
    }

    /// What the component of a template has in its scope. That has all classes of a name: the ones that neither the
    /// component nor its module imports are left out here.
    fn available(&self, document: &Document, offset: u32, scope: &Scope) -> Vec<Arc<Declaration>> {
        // A component can use itself.
        let own = if let Some((_, script)) = &document.inline {
            let classes = web_mapper::angular_classes(&document.path, script);
            let class = classes.into_iter().find(|own| own.range.contains(&(offset as usize)));
            class.and_then(|class| {
                let scripts = self.scripts_for(&document.path);
                let mut declarations = scripts.iter().flat_map(|facts| &facts.declarations);
                let is_own = |own: &&Arc<Declaration>| {
                    own.class == class.name && *own.file == *document.path
                };
                declarations.find(is_own).cloned()
            })
        } else {
            self.component_of(&document.path)
        };
        let mut available = self.imported(document, scope, own.as_deref());
        available.extend(own);
        available
    }

    fn imported(
        &self,
        document: &Document,
        scope: &Scope,
        component: Option<&Declaration>,
    ) -> Vec<Arc<Declaration>> {
        let is_twin = |own: &Declaration, other: &Declaration| {
            own.class == other.class && own.file != other.file
        };
        let has_twin = |own: &Declaration| scope.available.iter().any(|other| is_twin(own, other));
        if !scope.available.iter().any(|own| has_twin(own)) {
            return scope.available.clone();
        }
        let listed = component.map_or(&[][..], |own| &own.imports);
        let component = if document.inline.is_some() {
            Some(Box::from(&*document.path))
        } else {
            component.map(|own| own.file.clone())
        };
        let text = component.as_ref().and_then(|path| self.index.text(path));
        let (Some(path), Some(text)) = (component, text) else {
            return scope.available.clone();
        };
        let mut scripts = vec![path.clone()];
        let classes = web_mapper::angular_classes(&path, &text);
        scripts.extend(self.scripts_with_modules().into_iter().filter(|path| {
            let text = self.index.text(path);
            text.is_some_and(|text| {
                classes.iter().any(|class| words(&text, &class.name).next().is_some())
            })
        }));
        let is_imported = |own: &Declaration| {
            // In `imports` of the component, a class of its script hides those of others.
            own.file == path && listed.contains(&own.class)
                || scripts
                    .iter()
                    .any(|path| self.imports_class(path, &own.class, &own.file) == Some(true))
        };
        let is_other = |own: &Declaration| {
            scope.available.iter().any(|other| is_twin(own, other) && is_imported(other))
        };
        let found = scope.available.iter();
        found.filter(|own| !has_twin(own) || is_imported(own) || !is_other(own)).cloned().collect()
    }

    /// The name of Angular at the position. None if it is not one: then the language service or the markup decides.
    pub(crate) fn angular_name(
        &self,
        path: &str,
        position: lsproto::Position,
    ) -> Result<Option<Target>> {
        let Some(text) = self.index.text(path) else {
            return Ok(None);
        };
        self.index.wait_until_scanned();
        if !is_plain_script(path) {
            let document = self.document(path).filter(|document| self.is_angular(document));
            return document.map_or(Ok(None), |document| {
                self.name_in_template(&document, document.offset(position))
            });
        }
        if let Some(document) = self.inline_document(path, Arc::clone(&text)) {
            let offset = document.offset(position);
            let inline = document.inline.as_ref().map(|(inline, _)| inline);
            if inline.is_some_and(|inline| inline.templates.iter().any(|own| own.touches(offset))) {
                return self.name_in_template(&document, offset);
            }
        }
        let document = self.other_document(path, Arc::clone(&text));
        name_in_script(&document, document.offset(position) as usize)
    }

    fn name_in_template(&self, document: &Document, offset: u32) -> Result<Option<Target>> {
        let text = &*document.text;
        let target = |span: Span, kind| Target {
            name: span.text(text).to_string(),
            kind,
            class: None,
            range: document.range(span),
        };
        // The class that the template has it from, if there are several.
        let scoped = |mut target: Target, is_own: &dyn Fn(&Declaration) -> bool| {
            let available = self.available(document, offset, &self.angular_scope(document, offset));
            let own = only(&available, is_own);
            if own.is_some_and(|own| matches!(own.origin, Origin::Package(_))) {
                return Err(IN_PACKAGE.to_string());
            }
            target.class = own.map(|own| (own.class.clone(), own.file.clone()));
            Ok(Some(target))
        };
        if let Some(name) = pipe_names(document).into_iter().find(|name| name.touches(offset)) {
            let is_own = |own: &Declaration| own.pipe.as_deref() == Some(name.text(text));
            let mut owners = self.classes_with(name.text(text)).into_iter();
            let is_known =
                owners.any(|own| own.class.pipe.is_some_and(|pipe| pipe.text == name.text(text)));
            if !is_known {
                let is_packaged = self.is_packaged(&document.path, is_own);
                return if is_packaged { Err(IN_PACKAGE.to_string()) } else { Ok(None) };
            }
            return scoped(target(name, Kind::Pipe), &is_own);
        }
        let tree = markup::parse(text, Language::Html);
        for element in &tree.elements {
            let tag = [Some(element.tag), element.close]
                .into_iter()
                .flatten()
                .find(|name| name.touches(offset));
            if let Some(span) = tag {
                let name = span.text(text);
                let is_own = |own: &Declaration| {
                    own.selectors.iter().any(|selector| selector.tag.as_deref() == Some(name))
                };
                let is_syntax = matches!(name, "ng-container" | "ng-content" | "ng-template");
                if is_syntax || data::html().tag(name).is_some() {
                    return Ok(None);
                }
                if self.classes_with(name).iter().any(|own| own.has(name, Part::Tag)) {
                    return scoped(target(span, Kind::Tag), &is_own);
                }
                if self.is_packaged(&document.path, is_own) {
                    return Err(IN_PACKAGE.to_string());
                }
                return Ok(None);
            }
            let own = bindings(text, element)
                .into_iter()
                .find(|own| Span::new(own.start, own.start + own.name.len()).touches(offset));
            if let Some(own) = own.filter(|own| !own.name.is_empty()) {
                let host = host(text, element, &own);
                let kind = self.attribute_kind(document, offset, &host, &own)?;
                let span = Span::new(own.start, own.start + own.name.len());
                return Ok(kind.map(|kind| target(span, kind)));
            }
        }
        Ok(None)
    }

    /// What an attribute of a template names.
    fn attribute_kind(
        &self,
        document: &Document,
        offset: u32,
        host: &Host,
        own: &Binding,
    ) -> Result<Option<Kind>> {
        let name = own.name;
        let mut found: Vec<(Source, Option<Member>)> = Vec::new();
        let mut inherits: Option<Source> = None;
        let model = name.strip_suffix("Change").filter(|_| own.form == Form::Output);
        for source in self.classes_with(model.unwrap_or(name)) {
            let mut member = source.class.members.iter().find(|member| {
                member.public() == name
                    && if own.form == Form::Output {
                        // That of a model has `Change` after its name.
                        member.is_output && !member.is_model()
                    } else {
                        member.is_input
                    }
            });
            let is_model = |member: &Member| member.is_model() && Some(member.public()) == model;
            let is_change = source.class.members.iter().any(is_model);
            let is_selector = own.form != Form::Output
                && source.has(name, Part::Attribute)
                && data::html().attribute(host.tag, name).is_none();
            if member.is_none() && !is_change && !is_selector {
                continue;
            }
            if is_selector && member.is_none() {
                // An output can be the attribute that the selector finds.
                member = source.class.members.iter().find(|member| member.public() == name);
                if member.is_none() {
                    inherits = Some(source.clone());
                }
            }
            let is_on = |own: &Source| {
                own.class.selector.as_ref().is_some_and(|selector| host.matches(&selector.text))
            };
            if !self.family(&source)?.iter().any(is_on) {
                continue;
            }
            if is_change {
                let model = model.unwrap_or(name);
                return Err(format!("'{name}' belongs to the model '{model}'. Rename that."));
            }
            let member = member.cloned();
            found.push((source, member));
        }
        let scope = self.angular_scope(document, offset);
        let available = self.available(document, offset, &scope);
        let is_packaged = available.iter().any(|package| {
            matches!(package.origin, Origin::Package(_))
                && host.can_have(package)
                && (package.inputs.iter().chain(&package.outputs).any(|own| own == name)
                    || package
                        .selectors
                        .iter()
                        .any(|own| own.attributes.iter().any(|own| own == name)))
        });
        if is_packaged {
            return Err(IN_PACKAGE.to_string());
        }
        // The class of a test only stands in for a real one.
        if !is_test(&document.path) && found.iter().any(|(own, _)| !own.is_test()) {
            found.retain(|(own, _)| !own.is_test());
        }
        let mut families = Vec::new();
        for (own, _) in &found {
            families.push((own.clone(), self.family(own)?));
        }
        let family = |own: &Source| {
            families.iter().find(|(known, _)| known.is(own)).map_or(&[][..], |(_, family)| family)
        };
        let is_available = |(own, _): &(Source, Option<Member>)| {
            family(own).iter().any(|own| {
                let selector = own.class.selector.as_ref();
                selector.is_some_and(|own| host.matches(&own.text)) && own.is_in(&available)
            })
        };
        if scope.is_complete || found.len() > 1 && found.iter().any(is_available) {
            let is_known = !found.is_empty();
            self.check_disguised(found.iter().flat_map(|(own, _)| family(own)))?;
            found.retain(is_available);
            // The translated code does not know what the component imports, so this must not go there.
            if is_known && found.is_empty() {
                return Err("You cannot rename this element.".to_string());
            }
        }
        // A class can declare an input of its base again; the language service renames both.
        found.sort_by_key(|(source, member)| (member.is_none(), source.class.base.is_some()));
        if let [(first, _), (second, _), ..] = &*found
            && !family(first).iter().any(|own| own.is(second))
        {
            return Err(shared(name, &[first, second]));
        }
        let chosen = found.into_iter().next();
        // The selector can have the name of an output of a base class.
        if let Some((source, None)) = &chosen
            && inherits.is_some_and(|own| own.is(source))
        {
            for base in self.classes_with(name) {
                let member = base.class.members.iter().find(|member| member.public() == name);
                if let Some(member) = member
                    && self.family(&base)?.iter().any(|own| own.is(source))
                {
                    let member = Some(member.clone());
                    return Ok(Some(Kind::Attribute(base, member)));
                }
            }
        }
        Ok(chosen.map(|(source, member)| Kind::Attribute(source, member)))
    }

    /// All edits that rename a name the language service does not know.
    pub(crate) fn rename_angular_name(
        &self,
        target: &Target,
        new_name: &str,
    ) -> Result<lsproto::WorkspaceEdit> {
        let is_valid = new_name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && new_name
                .chars()
                .all(|c| is_word(c) && (c != '-' || !matches!(target.kind, Kind::Pipe)));
        if !is_valid {
            return Err(format!("'{new_name}' is not a valid name."));
        }
        let mut edits = Edits::default();
        match &target.kind {
            Kind::Attribute(source, member) => {
                if let Some(alias) = member.as_ref().and_then(|member| member.alias.as_ref()) {
                    let script = self.other_document(&source.path, Arc::clone(&source.text));
                    edits.add(&script, alias.start, &alias.text, new_name);
                }
                self.rename_public(source, member.as_ref(), &target.name, new_name, &mut edits)?;
            }
            Kind::Tag | Kind::Pipe => self.rename_declared(target, new_name, &mut edits)?,
        }
        Ok(lsproto::WorkspaceEdit { changes: Some(edits.0), ..Default::default() })
    }

    /// Renames an element or a pipe: in the decorator, and wherever the project has it.
    fn rename_declared(&self, target: &Target, new: &str, edits: &mut Edits) -> Result<()> {
        let name = &*target.name;
        let is_tag = matches!(target.kind, Kind::Tag);
        let is_named = |own: &Source| {
            if is_tag {
                own.has(name, Part::Tag)
            } else {
                own.class.pipe.as_ref().is_some_and(|pipe| pipe.text == name)
            }
        };
        let is_own = |own: &Declaration| {
            if is_tag {
                own.selectors.iter().any(|selector| selector.tag.as_deref() == Some(name))
            } else {
                own.pipe.as_deref() == Some(name)
            }
        };
        let owners: Vec<Source> =
            self.classes_with(name).into_iter().filter(|own| is_named(own)).collect();
        let mut declared: Vec<&Source> = owners.iter().filter(|own| !own.is_test()).collect();
        if declared.len() > 1 {
            let (in_tests, others): (Vec<&Source>, Vec<&Source>) =
                declared.iter().partition(|own| self.is_of_tests(own));
            // A test can also be all there is.
            declared = if others.is_empty() { in_tests } else { others };
        }
        let is_packaged = declared.first().is_some_and(|own| self.is_packaged(&own.path, is_own));
        // With one class every use is of that one, and a test that declares it again stands in for it.
        let refused = shared(name, &declared);
        let chosen = target.class.as_ref().filter(|_| declared.len() > 1 || is_packaged);
        if chosen.is_none() && (declared.len() > 1 || is_packaged) {
            return Err(refused);
        }
        if chosen.is_some() {
            self.check_disguised(declared.iter().copied())?;
        }
        // Whether a file means the class, from what it imports. An error if that is not known.
        let is_meant = |document: &Document| {
            let Some((class, path)) = chosen else {
                return Ok(true);
            };
            if is_plain_script(&document.path) {
                let imported = declared.iter().find(|own| {
                    self.imports_class(&document.path, &own.class.name, &own.path) == Some(true)
                });
                let imported = imported.ok_or_else(|| refused.clone())?;
                return Ok(imported.class.name == *class && imported.path == *path);
            }
            // Styles are of the component next to them.
            let template = document.path.rsplit_once('.').map(|(stem, _)| format!("{stem}.html"));
            let template = template.and_then(|path| self.document(&path));
            let found = template.and_then(|template| {
                let available = self.available(&template, 0, &self.angular_scope(&template, 0));
                only(&available, &is_own).map(|own| own.class == *class && own.file == *path)
            });
            found.ok_or_else(|| refused.clone())
        };
        let mut meant = Vec::new();
        for own in &owners {
            let script = self.other_document(&own.path, Arc::clone(&own.text));
            let is_chosen = if declared.iter().any(|known| known.is(own)) {
                chosen.is_none_or(|(class, path)| own.class.name == *class && own.path == *path)
            } else {
                is_meant(&script)?
            };
            if !is_chosen {
                continue;
            }
            meant.push(own);
            if is_tag && let Some(selector) = &own.class.selector {
                for at in in_selector(&selector.text, name, Part::Tag) {
                    edits.add(&script, selector.start + at, name, new);
                }
            } else if let Some(pipe) = &own.class.pipe {
                edits.add(&script, pipe.start, name, new);
            }
        }
        if meant.is_empty() {
            return Err(refused);
        }
        let is_use = |scopes: &mut Scopes, document: &Document, at: usize| {
            if chosen.is_none() {
                return Ok(true);
            }
            let available = self.available(document, at as u32, scopes.at(at as u32));
            let found: Vec<_> = available.into_iter().filter(|own| is_own(own)).collect();
            let count = found
                .iter()
                .filter(|own| meant.iter().any(|known| known.is_in(std::slice::from_ref(own))))
                .count();
            match (count, found.len()) {
                // The modules of tests are not known.
                (0, 0) if is_test(&document.path) => is_meant(document),
                (0, 1..) => Ok(false),
                (1.., len) if count == len => Ok(true),
                _ => Err(refused.clone()),
            }
        };
        for document in self.templates_with(name) {
            let text = &*document.text;
            let mut scopes = Scopes::new(self, &document);
            let uses: Vec<usize> = if is_tag {
                tags(text, name).collect()
            } else {
                let names = pipe_names(&document).into_iter();
                names.filter(|own| own.text(text) == name).map(|own| own.start as usize).collect()
            };
            for at in uses {
                if is_use(&mut scopes, &document, at)? {
                    edits.add(&document, at, name, new);
                }
            }
        }
        if is_tag { self.rename_elsewhere(name, new, Part::Tag, &is_meant, edits) } else { Ok(()) }
    }

    /// Renames an element or an attribute in the strings of scripts, such as the templates of tests, and in styles.
    fn rename_elsewhere(
        &self,
        name: &str,
        new: &str,
        part: Part,
        is_meant: &dyn Fn(&Document) -> Result<bool>,
        edits: &mut Edits,
    ) -> Result<()> {
        let mut found: Vec<(Document, Vec<usize>)> = Vec::new();
        for path in self.index.plain_scripts() {
            let text = self.index.text(&path).filter(|text| text.contains(name));
            let Some(text) = text.filter(|_| !path.contains("/node_modules/")) else {
                continue;
            };
            let queried = queried(&text).flat_map(|(start, selector)| {
                in_foreign_selector(selector, name, part).into_iter().map(move |at| start + at)
            });
            let mut uses: Vec<usize> = queried.collect();
            let document = self.inline_document(&path, Arc::clone(&text));
            // Those in templates are known.
            let is_known = |at: usize| {
                let inline = document.as_ref().and_then(|own| own.inline.as_ref());
                inline.is_some_and(|(inline, _)| {
                    inline.templates.iter().any(|own| own.touches(at as u32))
                })
            };
            if part == Part::Tag {
                uses.extend(tags(&text, name).filter(|&at| !is_known(at)));
            }
            if let Some(document) = &document {
                uses.extend(in_styles(document, name, part));
            }
            found.push((self.other_document(&path, text), uses));
        }
        for path in self.index.documents() {
            let text = self.index.text(&path).filter(|text| text.contains(name));
            if let Some(document) = text.and_then(|text| self.document_with_text(&path, text))
                && !path.contains("/node_modules/")
            {
                let uses = in_styles(&document, name, part);
                found.push((document, uses));
            }
        }
        for document in self.templates_with(name) {
            let mut uses = Vec::new();
            for element in &markup::parse(&document.text, Language::Html).elements {
                let is_slot = element.tag.text(&document.text) == "ng-content";
                for own in &element.attributes {
                    let attribute = own.name.text(&document.text);
                    if let Some(value) = own.value
                        && (attribute == "ngProjectAs" || is_slot && attribute == "select")
                    {
                        let selector = value.text(&document.text);
                        let found = in_foreign_selector(selector, name, part).into_iter();
                        uses.extend(found.map(|at| value.start as usize + at));
                    }
                }
            }
            found.push((document, uses));
        }
        for (document, uses) in found {
            if uses.is_empty() || !is_meant(&document)? {
                continue;
            }
            for at in uses {
                edits.add(&document, at, name, new);
            }
        }
        Ok(())
    }

    /// Renames an input, an output or an attribute of the selector in the templates and in selectors.
    fn rename_public(
        &self,
        source: &Source,
        member: Option<&Member>,
        name: &str,
        new: &str,
        edits: &mut Edits,
    ) -> Result<()> {
        let family = self.family(source)?;
        let is_input = member.is_none_or(|own| own.is_input);
        let is_output = member.is_some_and(|own| own.is_output && !own.is_input);
        let is_model = member.is_some_and(Member::is_model);
        for guard in ["ngTemplateGuard_", "ngAcceptInputType_"] {
            if words(&source.text, &format!("{guard}{name}")).next().is_some() {
                return Err(format!("'{name}' is also a part of the name '{guard}{name}'."));
            }
        }
        let others: Vec<Source> = self.classes_with(name);
        let is_related = |own: &Source| family.iter().any(|known| known.is(own));
        if let Some(own) = others.iter().find(|own| {
            own.class.listed.iter().any(|listed| listed == name)
                && (is_related(own) || own.text.contains(&source.class.name))
        }) {
            return Err(format!("'{name}' is also listed in the decorator of {}.", own.show()));
        }
        let is_selector = family.iter().any(|own| own.has(name, Part::Attribute));
        let is_static = is_input || is_selector;
        let has_name = |own: &&Source| {
            own.class.members.iter().any(|member| member.public() == name)
                || own.has(name, Part::Attribute)
        };
        let (in_tests, rivals): (Vec<&Source>, Vec<&Source>) = others
            .iter()
            .filter(|own| !is_related(own))
            .filter(|own| has_name(own) || own.class.listed.iter().any(|listed| listed == name))
            .partition(|own| {
                let is_same = || family.iter().any(|real| is_on_same(own, real));
                !source.is_test() && (own.is_test() || is_same() && self.is_of_tests(own))
            });
        let rivals: Vec<&Source> = rivals.into_iter().filter(has_name).collect();
        let (stands_in, others_in_tests) =
            self.stands_in(name, source, &family, &in_tests, &rivals)?;
        let is_on = |host: &Host, own: &Source| {
            own.class.selector.as_ref().is_some_and(|selector| host.matches(&selector.text))
        };
        // The names after `*name="..."` are inputs without the name: `of` is `nameOf`.
        let is_part = |long: &str, short: &str| {
            long.strip_prefix(short)
                .is_some_and(|rest| rest.starts_with(|c: char| c.is_uppercase()))
        };
        let has_parts =
            family.iter().flat_map(|own| &own.class.members).any(|own| is_part(own.public(), name));
        let two_way = |name: &str| {
            format!("'[({name})]' in a template needs both '{name}' and '{name}Change'.")
        };
        let is_known = self.check_disguised(&family);
        // `(nameChange)` and `[(name)]` have a part of the name.
        let shortest = name.strip_suffix("Change").filter(|_| is_output).unwrap_or(name);
        for document in self.templates_with(shortest) {
            let text = &*document.text;
            let mut scopes = Scopes::new(self, &document);
            let mut known: Option<(Option<u32>, Vec<Arc<Declaration>>)> = None;
            for element in &markup::parse(text, Language::Html).elements {
                for own in bindings(text, element) {
                    let is_same = own.name == name;
                    let result = match own.form {
                        Form::Static if is_same && is_static => Ok(""),
                        Form::Input if is_same && is_input => Ok(""),
                        Form::Output if is_same && is_output => Ok(""),
                        Form::Output
                            if is_model && own.name.strip_suffix("Change") == Some(name) =>
                        {
                            Ok("Change")
                        }
                        Form::TwoWay if is_same && is_model => Ok(""),
                        Form::TwoWay if is_same && is_input => Err(two_way(name)),
                        Form::TwoWay
                            if is_output && name.strip_suffix("Change") == Some(own.name) =>
                        {
                            Err(two_way(own.name))
                        }
                        Form::Structural if is_same && is_input && !has_parts => Ok(""),
                        Form::Structural if is_input && (is_same || is_part(name, own.name)) => {
                            Err(format!(
                                "'*{}' in a template has inputs that start with it.",
                                own.name
                            ))
                        }
                        _ => continue,
                    };
                    let host = host(text, element, &own);
                    let ours = family.iter().chain(stands_in.iter().flatten());
                    let on: Vec<&Source> = ours.filter(|own| is_on(&host, own)).collect();
                    if on.is_empty() {
                        continue;
                    }
                    let scope = scopes.at(own.start as u32);
                    let is_complete = scope.is_complete;
                    // Most elements of a template are in the same one as those before them.
                    let template = scopes.template(own.start as u32);
                    if known.as_ref().is_none_or(|(at, _)| *at != template) {
                        let scope = scopes.at(own.start as u32);
                        known =
                            Some((template, self.available(&document, own.start as u32, scope)));
                    }
                    let available = known.as_ref().map_or(&[][..], |(_, own)| own);
                    let is_ours = on.iter().any(|own| own.is_in(available));
                    if is_complete && !is_ours {
                        is_known.clone()?;
                    }
                    if !is_ours && is_complete {
                        // The translated code does not know what the component imports.
                        edits.remove(&document, own.start);
                        continue;
                    }
                    // The component of the file can be one of a test, whose imports are not known here.
                    let is_open = !is_plain_script(&document.path)
                        && stands_in.iter().flatten().any(|own| is_on(&host, own))
                        && self.component_of(&document.path).is_none();
                    if !is_ours && (is_open || !family.iter().any(|own| is_on(&host, own))) {
                        return Err(shared(name, &[source, on[0]]));
                    }
                    if !is_ours && !edits.has(&document, own.start) {
                        // The element can have an attribute of the name without the class.
                        if data::html().attribute(host.tag, name).is_some() {
                            return Err(format!(
                                "It is not known whether '{name}' in {} belongs to {}.",
                                document.path,
                                source.show()
                            ));
                        }
                    }
                    let rivals = || rivals.iter().chain(&others_in_tests);
                    if let Some(rival) = rivals().find(|own| is_on(&host, own)) {
                        self.check_disguised([source, rival])?;
                        let is_rival =
                            rivals().any(|own| is_on(&host, own) && own.is_in(available));
                        match (is_ours, is_rival) {
                            (true, false) => {}
                            (false, true) => {
                                // The translated code can have the wrong one of two classes with the same name.
                                edits.remove(&document, own.start);
                                continue;
                            }
                            _ => return Err(shared(name, &[source, rival])),
                        }
                    }
                    let suffix = result?;
                    let is_native = data::html().attribute(host.tag, name).is_some();
                    // Without an input it is the element's own property that the binding sets.
                    let is_shared = matches!(own.form, Form::Static) || member.is_none();
                    if is_selector && is_native && is_shared {
                        return Err(in_html(name, host.tag));
                    }
                    let is_shared = |package: &Declaration| {
                        matches!(package.origin, Origin::Package(_))
                            && host.can_have(package)
                            && (package
                                .inputs
                                .iter()
                                .chain(&package.outputs)
                                .any(|own| own == name)
                                || package.selectors.iter().any(|own| {
                                    own.can_be_on(host.tag)
                                        && own.attributes.iter().any(|own| own == name)
                                }))
                    };
                    // Any installed one can be there if the imports are not known. One without an element or an
                    // attribute in its selector tells nothing.
                    let is_named = |package: &Declaration| {
                        let mut selectors = package.selectors.iter();
                        selectors.all(|own| own.tag.is_some() || !own.attributes.is_empty())
                    };
                    let is_packaged = available.iter().any(|own| is_shared(own))
                        || !is_complete
                            && self
                                .is_packaged(&document.path, |own| is_named(own) && is_shared(own));
                    if is_packaged {
                        return Err(format!(
                            "'{name}' also belongs to a package in {}.",
                            document.path
                        ));
                    }
                    edits.add(&document, own.start, own.name, &format!("{new}{suffix}"));
                }
            }
        }
        for own in &family {
            if let Some(selector) = &own.class.selector {
                let script = self.other_document(&own.path, Arc::clone(&own.text));
                for at in in_selector(&selector.text, name, Part::Attribute) {
                    let tag = tag_before(&selector.text[..at]);
                    if !tag.is_empty() && data::html().attribute(tag, name).is_some() {
                        return Err(in_html(name, tag));
                    }
                    edits.add(&script, selector.start + at, name, new);
                }
            }
        }
        if is_selector && data::html().attribute("", name).is_none() {
            let is_meant = |_: &Document| match rivals.first() {
                Some(rival) => Err(shared(name, &[source, rival])),
                None => Ok(true),
            };
            self.rename_elsewhere(name, new, Part::Attribute, &is_meant, edits)?;
        }
        for own in &stands_in {
            self.rename_stand_in(own, source, member, name, new, edits)?;
        }
        Ok(())
    }

    /// Whether only tests use a class: it is in one, or in a script that they share.
    fn is_of_tests(&self, own: &Source) -> bool {
        if own.is_test() {
            return true;
        }
        let mut names: Vec<String> =
            exported_names(&own.text).into_iter().map(str::to_string).collect();
        names.extend(self.other_names(&own.class.name));
        self.only_tests_use(&own.path, &own.text, &names, false)
    }

    /// Whether only tests use what a script exports, directly or through a helper of theirs, such as a module.
    fn only_tests_use(&self, own: &str, text: &str, names: &[String], is_helper: bool) -> bool {
        // A component has a test of its own, too.
        let own_test = own.strip_suffix(".ts").map(|stem| format!("{stem}.spec.ts"));
        // An application can start with one that nothing else names.
        if text.contains("bootstrap") {
            return false;
        }
        let stem = tspath::get_base_file_name(own).trim_end_matches(".ts").to_string();
        let mut is_used = false;
        for path in self.index.plain_scripts() {
            if *path == *own || path.contains("/node_modules/") {
                continue;
            }
            let Some(text) = self.index.text(&path) else {
                continue;
            };
            // A script that only passes it on does not use it.
            let passed_on = passed_on(&text);
            // But a library that passes it on has it for others, and only a test of it here.
            let is_passed_on = |name: &String| {
                identifiers(&text, name).any(|at| passed_on.iter().any(|own| own.contains(&at)))
            };
            let has_all = |line: &str| line.starts_with("export *") && line.contains(&*stem);
            if is_helper && (names.iter().any(is_passed_on) || text.lines().any(has_all)) {
                return false;
            }
            let is_named = |name: &&str| {
                memchr::memmem::find(text.as_bytes(), name.as_bytes()).is_some()
                    && identifiers(&text, name)
                        .any(|at| !passed_on.iter().any(|own| own.contains(&at)))
                    // Another script can have its own class of the name.
                    && self.declared(&path, name).is_none_or(|found| *found.file == *own)
            };
            if names.iter().any(|name| is_named(&&**name)) {
                if !is_test(&path) {
                    let names: Vec<String> =
                        exported_names(&text).into_iter().map(str::to_string).collect();
                    if is_helper || !self.only_tests_use(&path, &text, &names, true) {
                        return false;
                    }
                }
                is_used |= own_test.as_deref() != Some(&*path);
            }
        }
        is_used
    }

    /// Like `family`, for a class that only its own script can have.
    fn family_in_script(own: &Source) -> Vec<Source> {
        let classes = web_mapper::angular_classes(&own.path, &own.text);
        let mut family = vec![own.clone()];
        let mut next = 0;
        while let Some(base) = family.get(next).map(|own| own.class.name.clone()) {
            next += 1;
            for class in &classes {
                let is_known = family.iter().any(|own| own.class.range == class.range);
                if !is_known && !base.is_empty() && class.base.as_ref() == Some(&base) {
                    family.push(Source { class: class.clone(), ..own.clone() });
                }
            }
        }
        family
    }

    /// Which classes of tests are there in place of the class, each with those that extend it, and which are in place
    /// of another class. An error if that is not known.
    fn stands_in<'a>(
        &self,
        name: &str,
        source: &Source,
        family: &[Source],
        in_tests: &[&'a Source],
        rivals: &[&Source],
    ) -> Result<(Vec<Vec<Source>>, Vec<&'a Source>)> {
        let (mut found, mut others) = (Vec::new(), Vec::new());
        for &own in in_tests {
            let mut own_family = Self::family_in_script(own);
            let is_same = |real: &&Source| own_family.iter().any(|own| is_on_same(own, real));
            let Some(real) = family.iter().find(is_same) else {
                continue;
            };
            let imported = self.imports_class(&own.path, &real.class.name, &real.path);
            match imported.or_else(|| (!rivals.iter().any(is_same)).then_some(true)) {
                Some(true) => {
                    if own.is_shared() {
                        own_family = self.family(own)?;
                    }
                    if is_ambiguous(&own_family) {
                        return Err(shared(name, &[source, own]));
                    }
                    found.push(own_family);
                }
                Some(false) => others.push(own),
                None => return Err(shared(name, &[source, own])),
            }
        }
        Ok((found, others))
    }

    /// Renames an input or output of a class that a test has in place of the real one.
    fn rename_stand_in(
        &self,
        family: &[Source],
        source: &Source,
        real: Option<&Member>,
        name: &str,
        new: &str,
        edits: &mut Edits,
    ) -> Result<()> {
        let [own, ..] = family else {
            return Ok(());
        };
        if let Some(own) = family.iter().find(|own| own.class.listed.iter().any(|own| own == name))
        {
            return Err(format!("'{name}' is also listed in the decorator of {}.", own.show()));
        }
        for own in family {
            let script = self.other_document(&own.path, Arc::clone(&own.text));
            if let Some(selector) = &own.class.selector {
                for at in in_selector(&selector.text, name, Part::Attribute) {
                    edits.add(&script, selector.start + at, name, new);
                }
            }
        }
        // The output of a model is not written anywhere, so the real class and the other one have to be alike.
        let change = format!("{name}Change");
        // It can also be in a base class.
        let has_change = family.iter().any(|own| identifiers(&own.text, &change).next().is_some());
        let is_model = real.is_some_and(Member::is_model);
        let mut members = own.class.members.iter().filter(|member| member.public() == name);
        let is_alike = |member: &Member| {
            real.is_none_or(|real| {
                (real.is_input, real.is_output) == (member.is_input, member.is_output)
                    || is_model && member.is_input
            })
        };
        if is_model && has_change
            || !family
                .iter()
                .flat_map(|own| &own.class.members)
                .filter(|member| member.public() == name)
                .all(is_alike)
        {
            return Err(format!(
                "'{name}' is not the same kind of input or output in {} and {}.",
                source.show(),
                own.show()
            ));
        }
        let script = self.other_document(&own.path, Arc::clone(&own.text));
        for alias in members.clone().filter_map(|member| member.alias.as_ref()) {
            edits.add(&script, alias.start, name, new);
        }
        if members.all(|member| member.alias.is_some()) {
            return Ok(());
        }
        let is_start = |c: char| c.is_alphabetic() || matches!(c, '_' | '$');
        if !new.starts_with(is_start) || new.contains('-') {
            return Err(format!("'{new}' cannot be the name of a member of {}.", own.show()));
        }
        let has_new = |own: &Source| {
            let mut names = own.class.names.iter().map(|&start| &own.text[start..]);
            names.any(|rest| identifiers(rest, new).next() == Some(0))
        };
        if let Some(own) = family.iter().find(|own| new != name && has_new(own)) {
            return Err(format!("{} already has '{new}'.", own.show()));
        }
        let unknown = |path: &str| {
            format!(
                "It is not known where {} uses '{name}' of {}.",
                tspath::get_base_file_name(path),
                own.show()
            )
        };
        for own in family {
            self.rename_in_decorator(own, name, new, edits)?;
            let script = self.other_document(&own.path, Arc::clone(&own.text));
            // Also the other half of a pair of accessors.
            for &start in &own.class.names {
                let rest = own.text[start..].strip_prefix(name);
                let mut before = own.text[..start].split_whitespace().rev();
                let is_static = before.find(|word| !matches!(*word, "get" | "set" | "readonly"))
                    == Some("static");
                if !is_static && rest.is_some_and(|rest| !rest.starts_with(is_word)) {
                    edits.add(&script, start, name, new);
                }
            }
            if let Some((document, template)) = self.template_of(own) {
                if in_message(template.text(&document.text), name) {
                    return Err(message(name));
                }
                if !rename_members(&document, template, name, new, edits) {
                    return Err(unknown(&document.path));
                }
            }
        }
        let is_found = |selector: &str| {
            let last = selector.rsplit([' ', '>', '+', '~']).find(|part| !part.is_empty())?;
            let is_own = |own: &Source| {
                own.class.selector.as_ref().is_some_and(|own| is_same_element(&own.text, last))
            };
            if family.iter().any(is_own) {
                return Some(true);
            }
            // A class, an id or another attribute can be on any element.
            (!last.starts_with(['.', '#', ':', '*', '['])).then_some(false)
        };
        let mut paths: Vec<Box<str>> = family.iter().map(|own| own.path.clone()).collect();
        if own.is_shared() {
            // Also the helpers of tests: nothing else uses it.
            let scripts = self.index.plain_scripts().into_iter();
            paths.extend(scripts.filter(|path| !path.contains("/node_modules/")));
        }
        paths.sort_unstable();
        paths.dedup();
        if own.is_shared() && own.text.contains("export default") {
            return Err(unknown(&own.path));
        }
        let mut known: Vec<String> = family.iter().map(|own| own.class.name.clone()).collect();
        if own.is_shared() {
            known.extend(family.iter().flat_map(|own| self.other_names(&own.class.name)));
        }
        for path in paths {
            let has_class = |text: &str| known.iter().any(|name| text.contains(&**name));
            let text = self.index.text(&path).filter(|text| text.contains(name) && has_class(text));
            let Some(text) = text else {
                continue;
            };
            let names = self.names_in(&path, &text, family, &known);
            if names.is_empty() {
                continue;
            }
            let classes: Vec<&str> = names.iter().map(String::as_str).collect();
            let document = self.other_document(&path, Arc::clone(&text));
            let uses = web_mapper::angular_uses(&path, &text, &classes, &is_found, name);
            for at in uses.map_err(|_| unknown(&path))? {
                edits.add(&document, at, name, new);
            }
        }
        Ok(())
    }

    /// The names that a script has for the classes. Also one whose import is not found.
    fn names_in(&self, path: &str, text: &str, family: &[Source], known: &[String]) -> Vec<String> {
        let own = family.iter().filter(|own| *own.path == *path);
        let mut names: Vec<String> = own.map(|own| own.class.name.clone()).collect();
        let is_possible =
            |own: &Imported| own.original == "*" || known.iter().any(|name| name == own.original);
        // A type is enough to have its members.
        let text = text.replace("import type ", "import ");
        for own in imported(&text).into_iter().filter(is_possible) {
            let is_one = |known: &Source| match self.declared(path, own.name) {
                Some(found) => found.name == known.class.name && found.file == known.path,
                None => own.original == known.class.name,
            };
            // `import * as all`: then `all.Name` is one.
            let is_part = |known: &Source| {
                own.original == "*" && text.contains(&format!("{}.{}", own.name, known.class.name))
            };
            if family.iter().any(|known| *known.path != *path && is_one(known)) {
                names.push(own.name.to_string());
            }
            names
                .extend(family.iter().filter(|own| is_part(own)).map(|own| own.class.name.clone()));
        }
        names
    }

    /// The document that has the template of a class, and where that is.
    fn template_of(&self, own: &Source) -> Option<(Document, Span)> {
        if let Some(path) = &own.class.template {
            let document = self.document(path)?;
            let span = Span::new(0, document.text.len());
            return Some((document, span));
        }
        let document = self.inline_document(&own.path, Arc::clone(&own.text))?;
        let (inline, _) = document.inline.as_ref()?;
        let is_own = |part: &&Span| own.class.range.contains(&(part.start as usize));
        let span = *inline.templates.iter().find(is_own)?;
        Some((document, span))
    }

    /// An error if a member is in the `{name, plural, ...}` of a template of its class.
    fn check_messages(&self, source: &Source, name: &str) -> Result<()> {
        let templates: Vec<Document> = self
            .templates_with(name)
            .into_iter()
            .filter(|own| {
                in_message(&own.text, name) || in_message(&own.text, &format!("this.{name}"))
            })
            .collect();
        if templates.is_empty() {
            return Ok(());
        }
        let family = self.family(source)?;
        let is_own = |document: &Document| {
            family.iter().any(|own| {
                *own.path == *document.path
                    || own.class.template.as_deref() == Some(&*document.path)
            })
        };
        if templates.iter().any(is_own) { Err(message(name)) } else { Ok(()) }
    }

    /// Adds what the language service does not know to its rename of a member of a class or of `#name`.
    pub(crate) fn complete_names(&self, edit: &mut lsproto::WorkspaceEdit) -> Result<()> {
        let Some(changes) = &mut edit.changes else {
            return Ok(());
        };
        let known: Vec<(DocumentUri, Vec<lsproto::TextEdit>)> =
            changes.iter().map(|(uri, edits)| (uri.clone(), edits.clone())).collect();
        let mut edits = Edits(std::mem::take(changes));
        for (uri, own) in known {
            let Some(path) = crate::path_of(&uri) else {
                continue;
            };
            let is_script = is_plain_script(&path);
            let Some(text) = self.index.text(&path) else {
                continue;
            };
            let document = self.other_document(&path, Arc::clone(&text));
            // A class without a decorator can be the base of one that has it.
            if !is_script && !matches!(path.rsplit_once('.'), Some((_, "html"))) {
                continue;
            }
            let classes =
                if is_script { web_mapper::angular_classes(&path, &text) } else { Vec::new() };
            for edit in own {
                let span = Span::new(
                    document.offset(edit.range.start) as usize,
                    document.offset(edit.range.end) as usize,
                );
                let start = span.start as usize;
                if text[..start].ends_with('#') {
                    self.rename_queries(&document, span, &edit.new_text, &mut edits)?;
                }
                let name = span.text(&text);
                // `[name]="..."` is a name of the element's class, and all others are of this template.
                let after = text[span.end as usize..].trim_start_matches([']', ')']);
                let is_in_template = !is_script || in_inline_template(&document, edit.range);
                if is_in_template && !after.starts_with('=') && in_message(&text, name) {
                    return Err(message(name));
                }
                if let Some(class) = classes.iter().find(|own| own.names.contains(&start)) {
                    let source = Source {
                        path: path.as_str().into(),
                        text: Arc::clone(&text),
                        class: class.clone(),
                    };
                    self.check_messages(&source, name)?;
                    self.rename_in_host(&source, name, &edit.new_text, &mut edits)?;
                }
                let found = classes.iter().find_map(|class| {
                    let member = class.members.iter().find(|own| own.name.start == start)?;
                    member.alias.is_none().then_some((class, member))
                });
                if let Some((class, member)) = found {
                    let source = Source {
                        path: path.as_str().into(),
                        text: Arc::clone(&text),
                        class: class.clone(),
                    };
                    let name = &member.name.text;
                    self.rename_public(&source, Some(member), name, &edit.new_text, &mut edits)?;
                }
            }
        }
        *changes = edits.0;
        Ok(())
    }

    /// Renames a member in the strings that bind the host element, of its class and those that extend it.
    fn rename_in_host(
        &self,
        source: &Source,
        name: &str,
        new: &str,
        edits: &mut Edits,
    ) -> Result<()> {
        let has_name = |own: &Source| {
            own.class.listed.iter().any(|own| own == name)
                || own
                    .class
                    .host
                    .iter()
                    .any(|own| identifiers(&own.code.text, name).next().is_some())
        };
        let users: Vec<Source> = self.classes_with(name).into_iter().filter(has_name).collect();
        if users.is_empty() {
            return Ok(());
        }
        let family = self.family(source)?;
        for own in users.iter().filter(|own| family.iter().any(|known| known.is(own))) {
            self.rename_in_decorator(own, name, new, edits)?;
        }
        Ok(())
    }

    /// Renames a member in the host bindings of one class.
    fn rename_in_decorator(
        &self,
        own: &Source,
        name: &str,
        new: &str,
        edits: &mut Edits,
    ) -> Result<()> {
        if own.class.listed.iter().any(|listed| listed == name) {
            return Err(format!("'{name}' is also listed in the decorator of {}.", own.show()));
        }
        let script = self.other_document(&own.path, Arc::clone(&own.text));
        for host in &own.class.host {
            let code = &*host.code.text;
            let has_name = identifiers(code, name).next().is_some();
            // The parameter of a function can have the name, too.
            if has_name && (!host.is_plain || code.contains(['`', '\\']) || code.contains("=>")) {
                return Err(format!(
                    "It is not known what '{name}' is in the host bindings of {}.",
                    own.show()
                ));
            }
            for (at, is_shorthand) in members_in(code, name) {
                let key = if is_shorthand { format!("{name}: ") } else { String::new() };
                edits.add(&script, host.code.start + at, name, &format!("{key}{new}"));
            }
        }
        Ok(())
    }

    /// Renames `#name` of a template in `viewChild('name')` of its component.
    fn rename_queries(
        &self,
        document: &Document,
        span: Span,
        new: &str,
        edits: &mut Edits,
    ) -> Result<()> {
        let name = span.text(&document.text);
        let inline = self
            .inline_document(&document.path, Arc::clone(&document.text))
            .filter(|_| is_plain_script(&document.path));
        let part = inline.as_ref().and_then(|own| own.inline.as_ref()?.0.at(span.start));
        if is_plain_script(&document.path) && part.is_none() {
            return Ok(());
        }
        let part = part.unwrap_or(Span::new(0, document.text.len()));
        let markup = inline.as_ref().unwrap_or(document);
        let tree = markup::parse(&markup.text, Language::Html);
        let elements: Vec<&Element> =
            tree.elements.iter().filter(|own| part.touches(own.tag.start)).collect();
        let declared = elements.iter().flat_map(|own| &own.attributes);
        let declared =
            declared.filter(|own| own.name.text(&markup.text).strip_prefix('#') == Some(name));
        let is_only = declared.count() == 1;
        let is_component = |own: &Source| {
            if inline.is_some() {
                *own.path == *document.path && own.class.range.contains(&(span.start as usize))
            } else {
                own.class.template.as_deref() == Some(&*document.path)
            }
        };
        let mark = format!("#{name}");
        let has_mark = |own: &Source| {
            let file = own.class.template.as_ref().and_then(|path| self.index.text(path));
            own.text[own.class.range.clone()].contains(&mark)
                || file.is_some_and(|text| text.contains(&mark))
        };
        for own in self.classes_with(name) {
            for query in own.class.view_queries.iter().filter(|query| query.text == name) {
                // The query of a class also looks in the templates of those that extend it.
                let family = self.family(&own)?;
                if !family.iter().any(is_component) {
                    continue;
                }
                if !is_only || family.iter().any(|own| !is_component(own) && has_mark(own)) {
                    return Err(format!(
                        "There are several '{mark}', and {} looks for one.",
                        own.show()
                    ));
                }
                let script = self.other_document(&own.path, Arc::clone(&own.text));
                edits.add(&script, query.start, name, new);
            }
            let is_around = own.class.content_queries.iter().any(|query| query.text == name)
                && own.class.selector.as_ref().is_some_and(|selector| {
                    elements.iter().any(|element| {
                        let none = Binding { form: Form::Static, start: 0, name: "" };
                        host(&markup.text, element, &none).matches(&selector.text)
                    })
                });
            if is_around {
                return Err(format!("{} looks for '#{name}' in its content.", own.show()));
            }
        }
        Ok(())
    }
}

/// The name in the string of a decorator.
fn name_in_script(document: &Document, offset: usize) -> Result<Option<Target>> {
    let text = &document.text;
    if !text.contains("@angular/core") {
        return Ok(None);
    }
    let touches = |own: &Written| own.start <= offset && offset <= own.start + own.text.len();
    for class in web_mapper::angular_classes(&document.path, text) {
        let source = Source { path: Box::from(&*document.path), text: Arc::clone(text), class };
        let class = &source.class;
        let of = Some((class.name.clone(), source.path.clone()));
        let target = |start: usize, name: &str, kind| Target {
            name: name.to_string(),
            kind,
            class: of.clone(),
            range: document.range(Span::new(start, start + name.len())),
        };
        if let Some(name) = class.pipe.as_ref().filter(|own| touches(own)) {
            return Ok(Some(target(name.start, &name.text, Kind::Pipe)));
        }
        let alias = class.members.iter().find(|own| own.alias.as_ref().is_some_and(touches));
        if let Some(member) = alias
            && let Some(alias) = &member.alias
        {
            let kind = Kind::Attribute(source.clone(), Some(member.clone()));
            return Ok(Some(target(alias.start, &alias.text, kind)));
        }
        let Some(selector) = class.selector.as_ref().filter(|own| touches(own)) else {
            continue;
        };
        let at = offset - selector.start;
        let start = selector.text[..at].trim_end_matches(is_word).len();
        let end =
            at + selector.text[at..].find(|c| !is_word(c)).unwrap_or(selector.text.len() - at);
        let name = &selector.text[start..end];
        let is_at =
            |part| !name.is_empty() && in_selector(&selector.text, name, part).contains(&start);
        if is_at(Part::Tag) && data::html().tag(name).is_none() {
            return Ok(Some(target(selector.start + start, name, Kind::Tag)));
        }
        if is_at(Part::Attribute) && data::html().attribute("", name).is_none() {
            let member = class.members.iter().find(|own| own.public() == name).cloned();
            let kind = Kind::Attribute(source.clone(), member);
            return Ok(Some(target(selector.start + start, name, kind)));
        }
        return Err("You cannot rename this element.".to_string());
    }
    Ok(None)
}

/// Where the text has tags of the name.
fn tags<'a>(text: &'a str, name: &'a str) -> impl Iterator<Item = usize> + 'a {
    words(text, name).filter(|&at| text[..at].ends_with('<') || text[..at].ends_with("</"))
}

/// Where the selectors of the styles in a document have the element or attribute.
fn in_styles(document: &Document, name: &str, part: Part) -> Vec<usize> {
    let mut found = Vec::new();
    for style in document.styles() {
        for node in style.sheet.nodes.iter().filter(|node| node.kind == NodeKind::Rule) {
            let start = (style.start + node.name.start) as usize;
            let selector = node.name.text(style.source);
            found
                .extend(in_foreign_selector(selector, name, part).into_iter().map(|at| start + at));
        }
    }
    found
}

fn shared(name: &str, owners: &[&Source]) -> String {
    let owners: Vec<String> = owners.iter().map(|own| own.show()).collect();
    format!(
        "'{name}' is a name of more than one class, and not every use is known: {}.",
        owners.join(", ")
    )
}
