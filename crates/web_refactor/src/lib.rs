//! Refactorings for TypeScript and JavaScript, offered as code actions.
//!
//! A refactoring is offered only if it keeps the program's meaning as far as the tree and the checker can tell;
//! otherwise it is left out rather than offered with a warning.

mod arrow_functions;
mod conversions;
mod extract_function;
mod extract_variable;
mod inline_variable;
mod members;
mod modules;
mod move_to_file;
mod narrowing;
mod overloads;
mod parameter_object;
mod properties;
mod quick_fixes;
mod signature;
mod types;
mod usage;

use std::ops::DerefMut;

use tsrs_ast::{self as ast, Kind, Node, SourceFile};
use tsrs_checker::Checker;
use tsrs_core::collections::OrderedMap;
use tsrs_core::context::{CheckerLifetime, Context, with_checker_lifetime};
use tsrs_core::{P, TextRange};
use tsrs_ls::LanguageService;
use tsrs_ls::lsconv::file_name_to_document_uri;
use tsrs_lsproto::{self as lsproto, CodeActionKind, Error};
use tsrs_scanner::get_token_pos_of_node;
use tsrs_spanmap::Feature;

pub const KINDS: [CodeActionKind; 4] = [
    CodeActionKind::REFACTOR_EXTRACT,
    CodeActionKind::REFACTOR_INLINE,
    CodeActionKind::REFACTOR_MOVE,
    CodeActionKind::REFACTOR_REWRITE,
];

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
    pub other_files: Vec<(P<SourceFile>, Vec<Edit>)>,
    /// The name and text of a new file.
    pub created: Option<(String, String)>,
    /// Edits of the file that the language service made.
    pub declarations: Vec<lsproto::TextEdit>,
    /// The problem a quick fix solves.
    pub diagnostic: Option<lsproto::Diagnostic>,
}

impl Refactoring {
    pub fn new(title: impl Into<String>, kind: CodeActionKind, edits: Vec<Edit>) -> Refactoring {
        Refactoring {
            title: title.into(),
            kind,
            edits,
            other_files: Vec::new(),
            created: None,
            declarations: Vec::new(),
            diagnostic: None,
        }
    }

    /// One whose edits are of more files than `own`.
    pub fn across_files(
        title: impl Into<String>,
        kind: CodeActionKind,
        own: P<SourceFile>,
        mut edits: OrderedMap<P<SourceFile>, Vec<Edit>>,
    ) -> Refactoring {
        let own = edits.shift_remove(&own).unwrap_or_default();
        let mut refactoring = Refactoring::new(title, kind, own);
        refactoring.other_files = edits.into_iter().collect();
        refactoring
    }
}

impl Edit {
    pub fn replace(start: u32, end: u32, text: impl Into<String>) -> Edit {
        Edit { range: TextRange::new(start, end), text: text.into() }
    }

    pub fn insert(at: u32, text: impl Into<String>) -> Edit {
        Edit::replace(at, at, text)
    }

    pub fn delete(range: TextRange) -> Edit {
        Edit { range, text: String::new() }
    }
}

/// The file a refactoring works on and what is selected in it.
pub(crate) struct Selection<'a> {
    pub ctx: &'a Context,
    pub ls: &'a LanguageService,
    pub file: P<SourceFile>,
    pub start: u32,
    pub end: u32,
}

impl Selection<'_> {
    /// The checker that reports the errors of the file, after it did. What a checker infers for a part of a file can
    /// depend on the parts it looked at before, so on one that other requests use, the same type is not always the same.
    /// There is only one: drop it before the next call.
    pub fn checker_of_types(&self) -> Option<impl DerefMut<Target = Checker> + use<>> {
        // A cancelled check costs the checker, so do not start with another one.
        if self.ctx.is_canceled() {
            return None;
        }
        let ctx = with_checker_lifetime(self.ctx, CheckerLifetime::Diagnostics);
        let mut checker = self.ls.get_program().get_type_checker_for_file(&ctx, self.file);
        // Errors and hints, such as of unused variables: a question about a name counts as a use of it.
        checker.get_suggestion_diagnostics(&ctx, self.file);
        (!checker.was_canceled()).then_some(checker)
    }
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
    let wants_fixes = wants(CodeActionKind::QUICK_FIX) && !params.context.diagnostics.is_empty();
    if !wants_fixes && !KINDS.into_iter().any(wants) {
        return Ok(());
    }
    // Refactorings that search the whole program run only when the user asked for one, not on every cursor move.
    let is_explicit = params.context.only.as_ref().is_some_and(|only| !only.is_empty());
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
    if wants(CodeActionKind::REFACTOR_EXTRACT) {
        found.extend(extract_function::extract_function(&selection));
        found.extend(types::extract_type(&selection));
    }
    if wants(CodeActionKind::REFACTOR_REWRITE) {
        found.extend(conversions::conversions(&selection));
        found.extend(types::to_optional_chain(&selection));
        found.extend(types::infer_return_type(&selection));
        found.extend(types::generate_accessors(&selection));
        found.extend(overloads::combine_overloads(&selection));
        if is_explicit {
            found.extend(parameter_object::parameters_to_object(&selection));
            found.extend(signature::delete_unused(&selection));
            found.extend(signature::remove_parameter(&selection));
            found.extend(modules::convert_import(&selection));
            found.extend(modules::convert_export(&selection));
        }
    }
    if is_explicit && wants(CodeActionKind::REFACTOR_MOVE) {
        found.extend(move_to_file::move_to_file(&selection));
    }
    if wants_fixes {
        found.extend(quick_fixes::quick_fixes(&selection, &params.context.diagnostics)?);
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
    let convert = |file: P<SourceFile>, edits: Vec<Edit>| -> Option<Vec<lsproto::TextEdit>> {
        edits
            .into_iter()
            .map(|edit| {
                let (range, fidelity) = selection.ls.converters().to_lsp_range(&file, edit.range);
                fidelity.is_exact().then_some(lsproto::TextEdit { range, new_text: edit.text })
            })
            .collect()
    };
    let mut changes: OrderedMap<lsproto::DocumentUri, Vec<lsproto::TextEdit>> =
        OrderedMap::default();
    if !refactoring.edits.is_empty() {
        changes.insert(uri.clone(), convert(selection.file, refactoring.edits)?);
    }
    if !refactoring.declarations.is_empty() {
        changes.insert(uri.clone(), refactoring.declarations);
    }
    for (file, edits) in refactoring.other_files {
        let uri = file_name_to_document_uri(file.original_file_name());
        // An inline template is a file of its own, but part of the component's text.
        changes.entry(uri).or_default().extend(convert(file, edits)?);
    }
    let edit = match refactoring.created {
        None => lsproto::WorkspaceEdit { changes: Some(changes), ..Default::default() },
        Some((file_name, text)) => create_file_edit(selection.ctx, &file_name, text, changes)?,
    };
    Some(lsproto::CommandOrCodeAction {
        code_action: Some(lsproto::CodeAction {
            title: refactoring.title,
            kind: Some(refactoring.kind),
            edit: Some(edit),
            diagnostics: refactoring.diagnostic.map(|diagnostic| vec![diagnostic]),
            ..Default::default()
        }),
        ..Default::default()
    })
}

/// An edit that creates a file, which only `documentChanges` can express. None if the client does not support it.
fn create_file_edit(
    ctx: &Context,
    file_name: &str,
    text: String,
    changes: OrderedMap<lsproto::DocumentUri, Vec<lsproto::TextEdit>>,
) -> Option<lsproto::WorkspaceEdit> {
    let capabilities = lsproto::get_client_capabilities(ctx);
    let supported = &capabilities.workspace.workspace_edit;
    if !supported.document_changes
        || !supported.resource_operations.contains(&lsproto::ResourceOperationKind::CREATE)
    {
        return None;
    }
    let document_edit = |uri: lsproto::DocumentUri, edits: Vec<lsproto::TextEdit>| {
        let edits = edits
            .into_iter()
            .map(|edit| lsproto::TextEditOrAnnotatedTextEditOrSnippetTextEdit {
                text_edit: Some(edit),
                ..Default::default()
            })
            .collect();
        lsproto::TextDocumentEditOrCreateFileOrRenameFileOrDeleteFile {
            text_document_edit: Some(lsproto::TextDocumentEdit {
                text_document: lsproto::OptionalVersionedTextDocumentIdentifier {
                    uri,
                    ..Default::default()
                },
                edits,
            }),
            ..Default::default()
        }
    };
    let uri = file_name_to_document_uri(file_name);
    let mut create_file = lsproto::CreateFile::default();
    create_file.uri = uri.clone();
    let create = lsproto::TextDocumentEditOrCreateFileOrRenameFileOrDeleteFile {
        create_file: Some(create_file),
        ..Default::default()
    };
    let content = lsproto::TextEdit { range: lsproto::Range::default(), new_text: text };
    let mut document_changes = vec![create, document_edit(uri, vec![content])];
    document_changes.extend(changes.into_iter().map(|(uri, edits)| document_edit(uri, edits)));
    Some(lsproto::WorkspaceEdit { document_changes: Some(document_changes), ..Default::default() })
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

/// The path an import names. None if the code is unfinished and something without a text is in its place.
pub(crate) fn module_path(import: P<Node>) -> Option<&'static str> {
    let path = import.module_specifier()?;
    let has_text = ast::is_literal_expression(path)
        || matches!(path.kind(), Kind::Identifier | Kind::PrivateIdentifier | Kind::MetaProperty);
    has_text.then(|| path.text())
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

/// Whether the parent of the node takes a member of it, calls it or says more about its type.
pub(crate) fn is_operand(node: P<Node>) -> bool {
    node.parent().is_some_and(|parent| {
        matches!(
            parent.kind(),
            Kind::PropertyAccessExpression
                | Kind::ElementAccessExpression
                | Kind::CallExpression
                | Kind::NewExpression
                | Kind::NonNullExpression
                | Kind::AsExpression
                | Kind::SatisfiesExpression
        ) && parent.expression() == Some(node)
    })
}

pub(crate) fn line_start(text: &str, position: u32) -> u32 {
    text[..position as usize].rfind(['\n', '\r']).map_or(0, |i| i as u32 + 1)
}

pub(crate) fn new_line_of(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

/// A node with its documentation, and with its line if nothing else is on it.
pub(crate) fn removal_range(node: P<Node>, file: P<SourceFile>) -> TextRange {
    let text = file.text();
    let start = get_token_pos_of_node(node, file, true);
    let end = end_of(node);
    let line = line_start(text, start);
    let rest = &text[end as usize..];
    let blank = rest.len() - rest.trim_start_matches([' ', '\t']).len();
    let after = &rest[blank..];
    let new_line =
        if after.starts_with("\r\n") { 2 } else { u32::from(after.starts_with(['\n', '\r'])) };
    if text[line as usize..start as usize].trim().is_empty() && (new_line > 0 || after.is_empty()) {
        return TextRange::new(line, end + blank as u32 + new_line);
    }
    TextRange::new(start, end)
}

/// Whether a comment above the line hides its problems, which would show up again anywhere else.
pub(crate) fn is_suppressed(text: &str, position: u32) -> bool {
    let line = line_start(text, position) as usize;
    text[..line]
        .trim_end()
        .rsplit('\n')
        .next()
        .is_some_and(|above| above.contains("@ts-ignore") || above.contains("@ts-expect-error"))
}

/// The range that removes an element of a comma-separated list with one of its commas.
pub(crate) fn list_element_range(
    elements: &[P<Node>],
    element: P<Node>,
    file: P<SourceFile>,
) -> TextRange {
    let index = elements.iter().position(|&e| e == element).unwrap_or(0);
    if let Some(&next) = elements.get(index + 1) {
        return TextRange::new(start_of(element, file), start_of(next, file));
    }
    if let Some(previous) = index.checked_sub(1) {
        return TextRange::new(end_of(elements[previous]), end_of(element));
    }
    let next = tsrs_scanner::skip_trivia(file.text(), end_of(element));
    let has_comma = file.text()[next as usize..].starts_with(',');
    TextRange::new(start_of(element, file), if has_comma { next + 1 } else { end_of(element) })
}

/// Where the declaration's own keyword or name starts, after `export`, `static` and the like.
pub(crate) fn after_modifiers(node: P<Node>, file: P<SourceFile>) -> u32 {
    match node.modifiers().and_then(|modifiers| modifiers.nodes().last().copied()) {
        Some(last) => tsrs_scanner::skip_trivia(file.text(), end_of(last)),
        None => start_of(node, file),
    }
}

/// The range between the braces of a node. None while one is missing.
pub(crate) fn inside_braces(node: P<Node>, file: P<SourceFile>) -> Option<(u32, u32)> {
    let (start, end) = (start_of(node, file), end_of(node));
    let is_complete = file.text()[start as usize..end as usize].strip_prefix('{')?.ends_with('}');
    // It could be the brace of the last child.
    let mut is_inner = false;
    node.for_each_child(&mut |child| {
        is_inner |= end_of(child) >= end;
        is_inner
    });
    (is_complete && !is_inner).then_some((start + 1, end - 1))
}

/// The file's indentation step: that of its first indented line, or two spaces.
pub(crate) fn indentation_unit(text: &str) -> &str {
    for line in text.lines() {
        let width = line.len() - line.trim_start_matches([' ', '\t']).len();
        // A comment's ` *` lines are not indented by a step.
        if width == 0 || width == line.len() || line.as_bytes()[width] == b'*' {
            continue;
        }
        return if line.starts_with('\t') { "\t" } else { &line[..width.min(4)] };
    }
    "  "
}

pub(crate) fn is_script_with_types(file: P<SourceFile>) -> bool {
    if file.is_content_mapped() {
        // The generated code is always TypeScript, the component's own only with `<script lang="ts">`.
        return file.file_name().rsplit('.').next() == Some("astro")
            || file.original_text().split("<script").skip(1).any(|tag| {
                let attributes = tag.split('>').next().unwrap_or("");
                ["lang=\"ts", "lang='ts", "lang=ts"].iter().any(|lang| attributes.contains(lang))
            });
    }
    [".ts", ".tsx", ".mts", ".cts"].iter().any(|extension| file.file_name().ends_with(extension))
}
