//! Refactorings for TypeScript and JavaScript, offered as code actions.
//!
//! A refactoring is offered only if it keeps the program's meaning as far as the tree and the checker can tell;
//! otherwise it is left out rather than offered with a warning.

mod extract_variable;
mod inline_variable;

use tsrs_ast::{self as ast, Kind, Node, SourceFile};
use tsrs_core::collections::OrderedMap;
use tsrs_core::context::Context;
use tsrs_core::{P, TextRange};
use tsrs_ls::LanguageService;
use tsrs_lsproto::{self as lsproto, CodeActionKind, Error};
use tsrs_scanner::get_token_pos_of_node;
use tsrs_spanmap::Feature;

pub const KINDS: [CodeActionKind; 2] =
    [CodeActionKind::REFACTOR_EXTRACT, CodeActionKind::REFACTOR_INLINE];

/// A replacement of a range of the file.
pub(crate) struct Edit {
    pub range: TextRange,
    pub text: String,
}

pub(crate) struct Refactoring {
    pub title: String,
    pub kind: CodeActionKind,
    /// They do not overlap.
    pub edits: Vec<Edit>,
}

/// The file a refactoring works on and what is selected in it.
pub(crate) struct Selection<'a> {
    pub ctx: &'a Context,
    pub ls: &'a LanguageService,
    pub file: P<SourceFile>,
    pub start: u32,
    pub end: u32,
}

pub fn code_actions(
    ctx: &Context,
    ls: &LanguageService,
    params: &lsproto::CodeActionParams,
    actions: &mut Vec<lsproto::CommandOrCodeAction>,
) -> Result<(), Error> {
    let wants = |kind: CodeActionKind| match params.context.only.as_deref() {
        None | Some([]) => true,
        Some(only) => only.iter().any(|&requested| requested.contains(kind)),
    };
    if !KINDS.into_iter().any(wants) {
        return Ok(());
    }
    let uri = &params.text_document.uri;
    let (_, file) = ls.get_program_and_file(uri);
    let spans =
        ls.converters().from_lsp_range_for_source_file(file, params.range, Feature::CodeActions);
    // In a content-mapped file, only text that is copied verbatim can be edited.
    let Some(span) = spans.into_iter().find(|span| span.fidelity.is_exact()) else {
        return Ok(());
    };
    let selection = Selection {
        ctx,
        ls,
        file: span.script,
        start: span.span.pos().expect_source("a selection has a position"),
        end: span.span.end().expect_source("a selection has a position"),
    };
    let mut found = Vec::new();
    if wants(CodeActionKind::REFACTOR_EXTRACT) {
        found.extend(extract_variable::extract_variable(&selection));
    }
    if wants(CodeActionKind::REFACTOR_INLINE) {
        found.extend(inline_variable::inline_variable(&selection));
    }
    if let Some(err) = ctx.err() {
        return Err(err.into());
    }
    actions.extend(
        found.into_iter().filter_map(|refactoring| to_action(&selection, uri, refactoring)),
    );
    Ok(())
}

fn to_action(
    selection: &Selection,
    uri: &lsproto::DocumentUri,
    refactoring: Refactoring,
) -> Option<lsproto::CommandOrCodeAction> {
    let mut edits = Vec::with_capacity(refactoring.edits.len());
    for edit in refactoring.edits {
        let (range, fidelity) = selection.ls.converters().to_lsp_range(&selection.file, edit.range);
        if !fidelity.is_exact() {
            return None;
        }
        edits.push(lsproto::TextEdit { range, new_text: edit.text });
    }
    let mut changes = OrderedMap::default();
    changes.insert(uri.clone(), edits);
    Some(lsproto::CommandOrCodeAction {
        code_action: Some(lsproto::CodeAction {
            title: refactoring.title,
            kind: Some(refactoring.kind),
            edit: Some(lsproto::WorkspaceEdit { changes: Some(changes), ..Default::default() }),
            ..Default::default()
        }),
        ..Default::default()
    })
}

pub(crate) fn start_of(node: P<Node>, file: P<SourceFile>) -> u32 {
    get_token_pos_of_node(node, file, false)
}

/// Only for nodes written in the file, as `start_of` is.
pub(crate) fn end_of(node: P<Node>) -> u32 {
    node.end().expect_source("the node is written in the file")
}

pub(crate) fn text_of(node: P<Node>, file: P<SourceFile>) -> &'static str {
    &file.text()[start_of(node, file) as usize..end_of(node) as usize]
}

/// Calls `f` for `node` and everything under it.
pub(crate) fn walk(node: P<Node>, f: &mut dyn FnMut(P<Node>)) {
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        f(node);
        let first = stack.len();
        node.for_each_child(&mut |child| {
            stack.push(child);
            false
        });
        stack[first..].reverse();
    }
}

/// Whether `node` is in a list of statements, so that another can be put next to it.
pub(crate) fn is_in_statement_list(node: P<Node>) -> bool {
    ast::is_statement(node)
        && node.parent().is_some_and(|parent| {
            matches!(
                parent.kind(),
                Kind::Block
                    | Kind::SourceFile
                    | Kind::ModuleBlock
                    | Kind::CaseClause
                    | Kind::DefaultClause
            )
        })
}

/// The whitespace at the start of the line `position` is on.
pub(crate) fn indentation_at(text: &str, position: u32) -> &str {
    let line = &text[line_start(text, position) as usize..];
    &line[..line.find(|c: char| c != ' ' && c != '\t').unwrap_or(line.len())]
}

pub(crate) fn line_start(text: &str, position: u32) -> u32 {
    text[..position as usize].rfind(['\n', '\r']).map_or(0, |i| i as u32 + 1)
}

pub(crate) fn new_line_of(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}
