//! Which problems of Angular templates are shown.

use tsrs_ls::LanguageService;
use tsrs_lsproto::{self as lsproto, DocumentUri};

use crate::document::Document;
use crate::rename::{in_inline_template, offsets};

/// `noPropertyAccessFromIndexSignature`, which templates have no other way to satisfy.
const INDEX_SIGNATURE: i32 = 4111;

/// A value that does not have the type of the input it is for.
const NOT_ASSIGNABLE: [i32; 7] = [2322, 2345, 2353, 2559, 2739, 2740, 2741];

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
    if !is_file && extension != Some("ts")
        || !diagnostics
            .iter()
            .map(code)
            .any(|code| code == INDEX_SIGNATURE || NOT_ASSIGNABLE.contains(&code))
    {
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
    let mut is_strict = None;
    diagnostics.retain(|diagnostic| {
        let code = code(diagnostic);
        let is_input = NOT_ASSIGNABLE.contains(&code);
        if code != INDEX_SIGNATURE && !is_input
            || !is_file && !in_inline_template(&document, diagnostic.range)
        {
            return true;
        }
        is_input
            && (!in_binding(&document, diagnostic.range)
                || *is_strict.get_or_insert_with(|| has_strict_templates(ls)))
    });
}

/// Whether the range is in the value of `[name]="..."`.
fn in_binding(document: &Document, range: lsproto::Range) -> bool {
    let before = &document.text[..offsets(document, range).0];
    [("]=\"", '"'), ("]='", '\'')].iter().any(|&(opening, quote)| {
        before.rfind(opening).is_some_and(|at| !before[at + opening.len()..].contains(quote))
    })
}

/// Angular checks the types of inputs with `strictTemplates` only. The option is Angular's own, and the nearest
/// configuration file that has it decides.
fn has_strict_templates(ls: &LanguageService) -> bool {
    let config = ls.get_program().command_line();
    std::iter::once(config.config_name().to_string())
        .chain(config.extended_source_files())
        .filter_map(|file| ls.read_file(&file))
        .find_map(|text| {
            let rest = text.lines().find_map(|line| {
                let line = line.split("//").next().unwrap_or_default();
                line.split_once("\"strictTemplates\"").map(|(_, rest)| rest.to_string())
            })?;
            Some(rest.trim_start_matches([' ', ':']).starts_with("true"))
        })
        .unwrap_or(false)
}
