//! Renames in component files, whose templates write some names in forms of their own.

use tsrs_lsproto as lsproto;
use web_syntax::Span;

use crate::Workspace;
use crate::document::Document;

pub fn adjust(workspace: &Workspace, edit: &mut lsproto::WorkspaceEdit) {
    for (uri, edits) in edit.changes.iter_mut().flatten() {
        adjust_file(workspace, uri, edits.iter_mut());
    }
    for change in edit.document_changes.iter_mut().flatten() {
        if let Some(change) = &mut change.text_document_edit {
            let edits = change.edits.iter_mut().filter_map(|edit| edit.text_edit.as_mut());
            adjust_file(workspace, &change.text_document.uri, edits);
        }
    }
}

fn adjust_file<'e>(
    workspace: &Workspace,
    uri: &lsproto::DocumentUri,
    edits: impl Iterator<Item = &'e mut lsproto::TextEdit>,
) {
    let Some(path) = crate::path_of(uri) else {
        return;
    };
    // Whether the template's names are written as properties of the component.
    let has_context = match path.rsplit_once('.') {
        Some((_, "vue" | "html" | "ts")) => true,
        Some((_, "svelte" | "astro")) => false,
        _ => return,
    };
    let Some(document) = workspace.document(&path) else {
        return;
    };
    let is_script = matches!(path.rsplit_once('.'), Some((_, "ts")));
    for edit in edits {
        if is_script && !in_inline_template(&document, edit.range) {
            continue;
        }
        if has_context {
            hyphenate(&document, edit);
            shorthand_property(&document, edit);
        } else {
            shorthand_attribute(&document, edit);
        }
    }
}

pub fn offsets(document: &Document, range: lsproto::Range) -> (usize, usize) {
    (document.offset(range.start) as usize, document.offset(range.end) as usize)
}

/// Whether the range is in the template string of an Angular component.
pub fn in_inline_template(document: &Document, range: lsproto::Range) -> bool {
    let before = &document.text[..offsets(document, range).0];
    let Some(property) = before.rfind("template:") else {
        return false;
    };
    let value = before[property + "template:".len()..].trim_start();
    value
        .chars()
        .next()
        .is_some_and(|quote| matches!(quote, '`' | '"' | '\'') && !value[1..].contains(quote))
}

/// `<my-item>` and `:my-title` stay in this form.
fn hyphenate(document: &Document, edit: &mut lsproto::TextEdit) {
    let (start, end) = offsets(document, edit.range);
    let old = &document.text[start..end];
    let is_hyphenated = old.contains('-')
        && old.chars().all(|c| c == '-' || c.is_alphanumeric() && !c.is_uppercase());
    if !is_hyphenated {
        return;
    }
    let mut text = String::with_capacity(edit.new_text.len() + 4);
    for c in edit.new_text.chars() {
        if c.is_uppercase() {
            if !text.is_empty() {
                text.push('-');
            }
            text.extend(c.to_lowercase());
        } else {
            text.push(c);
        }
    }
    edit.new_text = text;
}

/// `{ name }` in a template, where the translated code has a longer form.
fn shorthand_property(document: &Document, edit: &mut lsproto::TextEdit) {
    let (start, end) = offsets(document, edit.range);
    let text = &*document.text;
    let old = &text[start..end];
    let is_name = |name: &str| name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'));
    if !is_name(old) || !is_name(&edit.new_text) {
        return;
    }
    let (before, after) = (text[..start].trim_end(), text[end..].trim_start());
    if !before.ends_with(['{', ',']) || !after.starts_with(['}', ',']) {
        return;
    }
    // Scripts are not translated.
    let in_script =
        before.rfind("<script").is_some_and(|script| !before[script..].contains("</script"));
    // The bracket around the name is of an object, not of a call, an array or an interpolation.
    let mut depth = 0;
    let open = before.bytes().rposition(|byte| match byte {
        b')' | b']' | b'}' => {
            depth += 1;
            false
        }
        b'(' | b'[' | b'{' if depth > 0 => {
            depth -= 1;
            false
        }
        b'(' | b'[' | b'{' => true,
        _ => false,
    });
    let is_object = open.is_some_and(|open| {
        before[open..].starts_with('{') && !before[..open].ends_with(['{', '$'])
    });
    if is_object && !in_script {
        edit.new_text = format!("{old}: {}", edit.new_text);
    }
}

/// The attribute `{name}` is short for `name={name}`, not a property of an object.
fn shorthand_attribute(document: &Document, edit: &mut lsproto::TextEdit) {
    let (start, end) = offsets(document, edit.range);
    let text = &*document.text;
    // The edit gives the property its name: `old: new` or, for the property itself, `new: old`.
    let Some((key, value)) = edit.new_text.split_once(": ") else {
        return;
    };
    let before = text[..start].trim_end();
    let after = text[end..].trim_start();
    let Some(outside) = before.strip_suffix('{') else {
        return;
    };
    let is_attribute = after.starts_with('}')
        && outside.ends_with(char::is_whitespace)
        && !outside.trim_end().ends_with(['(', ',', '{', '=', ':', '[', '?', '|', '&']);
    if !is_attribute {
        return;
    }
    edit.new_text = format!("{key}={{{value}}}");
    let close = text.len() - after.len() + 1;
    edit.range = document.range(Span::new(outside.len(), close));
}
