//! Which problems of Angular templates are shown.

use std::ops::Range;

use tsrs_ls::LanguageService;
use tsrs_lsproto::{self as lsproto, DocumentUri};
use web_mapper::binding::{Problem, is_for_input, is_of_event, is_of_pipe};
use web_mapper::{Span, is_of_context, is_pipe, uses_of_context};

use crate::data;
use crate::document::Document;
use crate::rename::offsets;

/// `noPropertyAccessFromIndexSignature`, which templates have no other way to satisfy.
const INDEX_SIGNATURE: i32 = 4111;

/// A value that does not have the type of what it is for. Some codes are for the cases with a suggestion, and the last
/// is for arrays that are `readonly`.
const NOT_ASSIGNABLE: [i32; 14] =
    [2322, 2345, 2353, 2375, 2379, 2559, 2560, 2561, 2739, 2740, 2741, 2769, 2820, 4104];

/// The error of `satisfies`, which the code of a template has only for attributes without brackets.
const ATTRIBUTE: i32 = 1360;

/// It does not depend on the types of the arguments.
const ARGUMENT_COUNT: i32 = 2554;

/// Events of `HTMLElementEventMap` that the data of HTML lacks.
const DOM_EVENTS: [&str; 47] = [
    "animationcancel",
    "animationend",
    "animationiteration",
    "animationstart",
    "auxclick",
    "beforeinput",
    "beforematch",
    "beforetoggle",
    "cancel",
    "close",
    "command",
    "compositionend",
    "compositionstart",
    "compositionupdate",
    "contextlost",
    "contextrestored",
    "copy",
    "cuechange",
    "cut",
    "focusin",
    "focusout",
    "formdata",
    "fullscreenchange",
    "fullscreenerror",
    "gotpointercapture",
    "lostpointercapture",
    "paste",
    "pointerrawupdate",
    "scrollend",
    "securitypolicyviolation",
    "selectionchange",
    "selectstart",
    "slotchange",
    "toggle",
    "touchcancel",
    "touchend",
    "touchmove",
    "touchstart",
    "transitioncancel",
    "transitionend",
    "transitionrun",
    "transitionstart",
    "webkitanimationend",
    "webkitanimationiteration",
    "webkitanimationstart",
    "webkittransitionend",
    "wheel",
];

/// An assignment to a variable of the template. It is a mistake with any type, like those in the syntax (1000 to 1999).
const READ_ONLY: i32 = 2588;

/// What `[input]=""` is for the generated code, but not for Angular.
const IDENTIFIER_EXPECTED: i32 = 1003;

fn code(diagnostic: &lsproto::Diagnostic) -> i32 {
    diagnostic.code.as_ref().and_then(|code| code.integer).unwrap_or_default()
}

pub fn filter(
    ls: &LanguageService,
    uri: &DocumentUri,
    document: impl FnOnce(&str) -> Option<Document>,
    diagnostics: &mut Vec<lsproto::Diagnostic>,
) {
    let extension = uri.0.rsplit_once('.').map(|(_, extension)| extension);
    let is_file = extension == Some("html");
    if diagnostics.is_empty() || !is_file && extension != Some("ts") {
        return;
    }
    let (_, file) = ls.get_program_and_file(uri);
    let text = file.original_text();
    if !is_file && !text.contains("@Component") {
        return;
    }
    let Some(document) = document(text) else {
        return;
    };
    let templates = if is_file { Vec::new() } else { web_mapper::inline_templates(file) };
    let mut checks = None;
    let mut uses = None;
    diagnostics.retain(|diagnostic| {
        let code = code(diagnostic);
        let (start, end) = offsets(&document, diagnostic.range);
        if !is_file && !templates.iter().any(|(_, text)| text.start <= start && end <= text.end) {
            return true;
        }
        if code == ATTRIBUTE {
            let checks = checks.get_or_insert_with(|| Checks::of(ls));
            let is_bound = document.text[start..end].contains("{{");
            return checks.inputs && (checks.attributes || is_bound);
        }
        if code == INDEX_SIGNATURE {
            return false;
        }
        let problem = match code {
            ARGUMENT_COUNT => Problem::ArgumentCount,
            _ if NOT_ASSIGNABLE.contains(&code) => Problem::Value,
            _ => Problem::Other,
        };
        let is_empty = is_empty_binding(&document, diagnostic.range);
        if is_empty && code == IDENTIFIER_EXPECTED {
            return false;
        }
        let is_value = problem == Problem::Value || matches!(code, ARGUMENT_COUNT | 2555);
        // The variables of structural directives have no types without `strictTemplates`, either.
        let types = checks.get_or_insert_with(|| Checks::of(ls));
        if is_empty && problem == Problem::Value && !types.inputs {
            return false;
        }
        if !types.pipes && code != READ_ONLY && !(1000..2000).contains(&code) {
            let uses = uses.get_or_insert_with(|| uses_of_context(file, &document.text));
            let span = Span::new(start, end);
            if is_of_context(uses, &document.text, span, is_value) {
                return false;
            }
        }
        // Without a check of pipes one returns `any`, whatever its arguments. That a call has no parameter for what it
        // returns is a problem of the call.
        if !types.pipes
            && is_value
            && !has_too_many_arguments(diagnostic)
            && is_pipe(&document.text[start..end])
        {
            return false;
        }
        if let Some((value, start, range)) = value_in(&document, diagnostic.range, ")=") {
            let checks = checks.get_or_insert_with(|| Checks::of(ls));
            return checks.are_events_typed(&document.text[..start])
                || !value.contains("$event")
                || !is_of_event(value, range, problem);
        }
        let input =
            value_in(&document, diagnostic.range, "]=").filter(|_| problem == Problem::Value);
        let Some((value, _, range)) = input else {
            return true;
        };
        let checks = checks.get_or_insert_with(|| Checks::of(ls));
        if !checks.pipes && is_of_pipe(value, range.clone()) {
            return false;
        }
        let message = diagnostic.message.string.as_deref().unwrap_or_default();
        // Angular checks the parts of an object for `null` in any case.
        checks.inputs && (checks.nulls || !is_null(message))
            || !is_for_input(value, range, !checks.inputs)
    });
}

/// Whether the problem is "Expected 1-2 arguments, but got 3." The code is the same for too few.
fn has_too_many_arguments(diagnostic: &lsproto::Diagnostic) -> bool {
    let message = diagnostic.message.string.as_deref().unwrap_or_default();
    let numbers = message.split(|c: char| !c.is_ascii_digit());
    let mut numbers = numbers.filter_map(|number| number.parse::<u32>().ok()).rev();
    code(diagnostic) == ARGUMENT_COUNT && numbers.next() > numbers.next()
}

/// Whether the range is where the value of `[name]=""` would be.
fn is_empty_binding(document: &Document, range: lsproto::Range) -> bool {
    let (before, after) = document.text.split_at(offsets(document, range).0);
    let after = after.trim_start();
    ['"', '\''].iter().any(|&quote| {
        let name =
            before.trim_end().strip_suffix(quote).and_then(|b| b.trim_end().strip_suffix('='));
        after.starts_with(quote)
            && name
                .map(str::trim_end)
                .is_some_and(|name| name.ends_with(']') && !name.ends_with(")]"))
    })
}

/// Whether a value does not fit because it can be `null` or `undefined` itself, not a part of it.
fn is_null(message: &str) -> bool {
    let mut lines = message.lines().map(|line| {
        let (source, target) = line.split_once("' is not assignable to ")?;
        Some((source.rsplit_once("ype '")?.1, target.split_once("type ")?.1))
    });
    let is_null = |source| matches!(source, "null" | "undefined");
    let Some(Some((source, target))) = lines.next() else {
        return false;
    };
    // The next line is about a part of the value if it has another target.
    is_null(source)
        || lines.next().flatten().is_some_and(|(source, inner)| is_null(source) && inner == target)
}

/// The value of the attribute that the range is in, if its name ends with `end`: `]=` for `[name]="..."`. With its start
/// in the document, and the range in the value.
fn value_in<'a>(
    document: &'a Document,
    range: lsproto::Range,
    end: &str,
) -> Option<(&'a str, usize, Range<usize>)> {
    let (start, end_offset) = offsets(document, range);
    ['"', '\''].iter().find_map(|&quote| {
        let opening = format!("{end}{quote}");
        let from = document.text[..start].rfind(&opening)? + opening.len();
        let value = document.text[from..].split(quote).next()?;
        (start <= from + value.len())
            .then(|| (value, from, start - from..end_offset.min(from + value.len()) - from))
    })
}

/// The major version of the Angular that the project of a configuration file uses.
fn angular_version(ls: &LanguageService, config: &str) -> Option<u32> {
    let mut directory = config;
    loop {
        directory = directory.rsplit_once('/')?.0;
        let file = format!("{directory}/node_modules/@angular/core/package.json");
        if let Some(text) = ls.read_file(&file) {
            let version = text.split_once("\"version\"")?.1.split('"').nth(1)?;
            return version.split('.').next()?.parse().ok();
        }
    }
}

/// What Angular checks in templates. Each option is on with `strictTemplates` if it is not set itself, which is on since
/// Angular 22 if it is not set either.
struct Checks {
    inputs: bool,
    /// Attributes without brackets that are inputs.
    attributes: bool,
    /// `null` and `undefined` for an input that does not take them.
    nulls: bool,
    /// The type of `$event` for outputs.
    outputs: bool,
    /// The type of `$event` for events of the DOM.
    events: bool,
    /// The types of pipes, which have no option of their own.
    pipes: bool,
    /// What blocks and structural directives show.
    bodies: bool,
}

pub fn are_bodies_checked(ls: &LanguageService) -> bool {
    Checks::of(ls).bodies
}

impl Checks {
    fn of(ls: &LanguageService) -> Self {
        let config = ls.get_program().command_line();
        let texts: Vec<_> = std::iter::once(config.config_name().to_string())
            .chain(config.extended_source_files())
            .filter_map(|file| ls.read_file(&file))
            .collect();
        // The options are Angular's own, and the nearest configuration file that has one decides.
        let option = |name: &str| {
            let key = format!("\"{name}\"");
            texts.iter().find_map(|text| {
                let rest = text.lines().find_map(|line| {
                    let line = line.split("//").next().unwrap_or_default();
                    line.split_once(&key).map(|(_, rest)| rest)
                })?;
                Some(rest.trim_start_matches([' ', ':']).starts_with("true"))
            })
        };
        let version = || angular_version(ls, config.config_name());
        let all = option("strictTemplates")
            .unwrap_or_else(|| version().is_some_and(|version| version >= 22));
        let is_on = |name| option(name).unwrap_or(all);
        Self {
            inputs: is_on("strictInputTypes"),
            attributes: is_on("strictAttributeTypes"),
            nulls: is_on("strictNullInputTypes"),
            outputs: is_on("strictOutputEventTypes"),
            events: is_on("strictDomEventTypes"),
            pipes: all,
            // Angular 22 does not read this one any more.
            bodies: all
                || option("fullTemplateTypeCheck") == Some(true)
                    && version().is_none_or(|version| version < 22),
        }
    }

    /// Whether `$event` has a type in the event handler that starts after `before`.
    fn are_events_typed(&self, before: &str) -> bool {
        if self.outputs == self.events {
            return self.events;
        }
        let element = &before[before.rfind('<').map_or(0, |at| at + 1)..];
        let tag = element.split(char::is_whitespace).next().unwrap_or_default();
        let name = element.rsplit('(').next().unwrap_or_default();
        let name = name.split([')', '.']).next().unwrap_or_default();
        let name = name.rsplit(':').next().unwrap_or_default();
        let is_output = tag.contains('-')
            || !DOM_EVENTS.contains(&name)
                && data::html().attribute(tag, &format!("on{name}")).is_none();
        if is_output { self.outputs } else { self.events }
    }
}
