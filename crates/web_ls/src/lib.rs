//! The web languages of the language server: stylesheets and markup, and the names they share with scripts.
//!
//! It runs inside the TypeScript server (`tsrs_lsp::extension`). Documents only it knows (stylesheets and HTML) never
//! reach the project system. Scripts and component files stay with TypeScript, which asks here first for the names
//! that come from stylesheets.

mod color;
mod completion;
mod data;
mod document;
mod features;
mod lint;
mod markup;
mod rename;
mod routes;
mod tailwind;
mod template;

use std::sync::{Arc, OnceLock};

use tsrs_core::context::Context;
use tsrs_ls::LanguageService;
use tsrs_lsp::extension::{Dispatch, Extension};
use tsrs_lsproto::{self as lsproto, DocumentUri, Error, Json, Method, RequestMessage, Value};
use tsrs_project::BuiltinContentMappers;
use tsrs_vfs::FS;
use web_index::{FileKind, Index, is_plain_script, is_relevant};
use web_syntax::PositionEncoding;

use crate::document::Document;

#[derive(Default)]
pub struct WebExtension {
    encoding: OnceLock<PositionEncoding>,
    index: OnceLock<Arc<Index>>,
}

/// What the features work with.
#[derive(Clone)]
pub(crate) struct Workspace {
    pub index: Arc<Index>,
    pub encoding: PositionEncoding,
}

impl WebExtension {
    pub fn new() -> Arc<WebExtension> {
        Arc::default()
    }

    fn workspace(&self) -> Option<Workspace> {
        Some(Workspace {
            index: Arc::clone(self.index.get()?),
            encoding: self.encoding.get().copied().unwrap_or(PositionEncoding::Utf16),
        })
    }

    /// The document of a request whose position is in a link to a page.
    fn link_document(
        &self,
        ls: &LanguageService,
        uri: &DocumentUri,
        position: lsproto::Position,
    ) -> Option<(Workspace, Document)> {
        let path = path_of(uri)?;
        FileKind::from_path(&path)?;
        let workspace = self.workspace()?;
        let text = ls.get_program_and_file(uri).1.original_text();
        let document = workspace.document_with_text(&path, text.into())?;
        routes::link_at(&document.text, document.offset(position))?;
        Some((workspace, document))
    }

    /// The document of a request the TypeScript server handles, if this crate indexes it.
    fn document(&self, ls: &LanguageService, uri: &DocumentUri) -> Option<(Workspace, Document)> {
        let path = path_of(uri)?;
        FileKind::from_path(&path)?;
        let workspace = self.workspace()?;
        if is_plain_script(&path) {
            // Edits of these are not followed (`dispatch`): few have style names.
            let text = ls.get_program_and_file(uri).1.text();
            if !is_relevant(&path, text) {
                return None;
            }
            if workspace.index.text(&path).is_none_or(|indexed| *indexed != *text) {
                workspace.index.set_overlay(&path, text.into());
            }
        }
        let document = workspace.document(&path)?;
        Some((workspace, document))
    }
}

fn path_of(uri: &DocumentUri) -> Option<String> {
    uri.check().is_ok().then(|| uri.file_name())
}

/// Whether TypeScript has no part in the file.
fn is_owned(path: &str) -> bool {
    match FileKind::from_path(path) {
        Some(FileKind::Style(_)) => true,
        Some(FileKind::Markup) => matches!(path.rsplit_once('.'), Some((_, "html" | "htm"))),
        _ => false,
    }
}

/// Whether the file is the template of an Angular component, which TypeScript has. The same conditions as the
/// program's (`angular_template` in `tsrs_compiler`).
fn is_angular_template(workspace: &Workspace, path: &str) -> bool {
    let Some(stem) = path.strip_suffix(".html") else {
        return false;
    };
    let name = path.rsplit('/').next().unwrap_or(path);
    workspace.index.text(&format!("{stem}.ts")).is_some_and(|component| {
        component.contains("templateUrl")
            && component.contains("@angular/core")
            && component.contains(name)
    })
}

/// `textDocument.uri` of any request's params.
fn uri_of(params: Option<&Value>) -> Option<DocumentUri> {
    let Value::Object(params) = params? else {
        return None;
    };
    let Value::Object(document) = params.get("textDocument")? else {
        return None;
    };
    let Value::String(uri) = document.get("uri")? else {
        return None;
    };
    Some(DocumentUri(uri.clone()))
}

impl Workspace {
    fn sync(&self, req: &RequestMessage) -> Result<(), Error> {
        match req.method {
            Method::TEXT_DOCUMENT_DID_OPEN => {
                let params = req.unmarshal_params::<lsproto::DidOpenTextDocumentParams>()?;
                if let Some(path) = path_of(&params.text_document.uri)
                    && FileKind::from_path(&path).is_some()
                {
                    self.index.set_overlay(&path, params.text_document.text.into());
                }
            }
            Method::TEXT_DOCUMENT_DID_CHANGE => {
                let params = req.unmarshal_params::<lsproto::DidChangeTextDocumentParams>()?;
                if let Some(path) = path_of(&params.text_document.uri)
                    && let Some(text) = self.index.overlay(&path)
                {
                    let text = document::apply(&text, &params.content_changes, self.encoding);
                    self.index.set_overlay(&path, text.into());
                }
            }
            Method::TEXT_DOCUMENT_DID_CLOSE => {
                let params = req.unmarshal_params::<lsproto::DidCloseTextDocumentParams>()?;
                if let Some(path) = path_of(&params.text_document.uri) {
                    self.index.remove_overlay(&path);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Answers a request about a document this crate owns. Unsupported requests get an empty result: the server
    /// announces its capabilities for all languages at once.
    fn answer(&self, path: &str, req: &RequestMessage) -> Result<Value, Error> {
        let Some(document) = self.document(path) else {
            return Ok(Value::Null);
        };
        Ok(match req.method {
            Method::TEXT_DOCUMENT_DIAGNOSTIC => self.diagnostics(&document).to_json(),
            Method::TEXT_DOCUMENT_HOVER => {
                let params = req.unmarshal_params::<lsproto::HoverParams>()?;
                lsproto::HoverOrNull { hover: self.hover(&document, params.position) }.to_json()
            }
            Method::TEXT_DOCUMENT_DEFINITION => {
                let params = req.unmarshal_params::<lsproto::DefinitionParams>()?;
                self.definition(&document, params.position).to_json()
            }
            Method::TEXT_DOCUMENT_REFERENCES => {
                let params = req.unmarshal_params::<lsproto::ReferenceParams>()?;
                self.references(&document, params.position, params.context.include_declaration)
                    .to_json()
            }
            Method::TEXT_DOCUMENT_DOCUMENT_HIGHLIGHT => {
                let params = req.unmarshal_params::<lsproto::DocumentHighlightParams>()?;
                self.highlights(&document, params.position).to_json()
            }
            Method::TEXT_DOCUMENT_PREPARE_RENAME => {
                let params = req.unmarshal_params::<lsproto::PrepareRenameParams>()?;
                self.prepare_rename(&document, params.position).to_json()
            }
            Method::TEXT_DOCUMENT_RENAME => {
                let params = req.unmarshal_params::<lsproto::RenameParams>()?;
                self.rename(&document, params.position, &params.new_name)?.to_json()
            }
            Method::TEXT_DOCUMENT_COMPLETION => {
                let params = req.unmarshal_params::<lsproto::CompletionParams>()?;
                self.completion(&document, params.position).to_json()
            }
            Method::TEXT_DOCUMENT_DOCUMENT_SYMBOL => self.symbols(&document).to_json(),
            Method::TEXT_DOCUMENT_FOLDING_RANGE => self.folding_ranges(&document).to_json(),
            _ => Value::Null,
        })
    }
}

/// Starts `!important` in a stylesheet.
const IMPORTANT: &str = "!";

impl Extension for WebExtension {
    fn initialize(&self, capabilities: &mut lsproto::ServerCapabilities) {
        let encoding = match capabilities.position_encoding {
            Some(lsproto::PositionEncodingKind::UTF8) => PositionEncoding::Utf8,
            _ => PositionEncoding::Utf16,
        };
        let _ = self.encoding.set(encoding);
        if let Some(options) = capabilities
            .code_action_provider
            .as_mut()
            .and_then(|provider| provider.code_action_options.as_mut())
        {
            options.code_action_kinds.get_or_insert_default().extend(web_refactor::KINDS);
        }
        if let Some(provider) = &mut capabilities.completion_provider {
            provider.trigger_characters.get_or_insert_default().push(IMPORTANT.to_string());
        }
        // Renaming a component updates its imports, like renaming a script.
        if let Some(registration) = capabilities
            .workspace
            .as_mut()
            .and_then(|workspace| workspace.file_operations.as_mut())
            .and_then(|operations| operations.will_rename.as_mut())
            && let Some(filter) = registration.filters.first().cloned()
        {
            let glob = "**/*.{vue,svelte,astro}".to_string();
            let pattern = lsproto::FileOperationPattern { glob, ..filter.pattern };
            registration.filters.push(lsproto::FileOperationFilter { pattern, ..filter });
        }
        capabilities.color_provider = Json::from_json(&Value::Bool(true)).ok();
    }

    fn initialized(&self, workspace_roots: &[String], fs: Arc<dyn FS>) {
        let index = Arc::new(Index::new(fs));
        if self.index.set(Arc::clone(&index)).is_err() {
            return;
        }
        let roots = workspace_roots.to_vec();
        let scanned = Arc::clone(&index);
        // Parsing recurses as deeply as the source nests, so the thread has a stack like the server's workers.
        let spawned = std::thread::Builder::new()
            .name("web-index".to_string())
            .stack_size(512 << 20)
            .spawn(move || scanned.scan(&roots));
        if spawned.is_err() {
            // Without the scan the index holds the open files only; do not let queries wait for it.
            index.scan(&[]);
        }
    }

    fn content_mappers(&self) -> Option<BuiltinContentMappers> {
        Some(BuiltinContentMappers {
            mappers: web_mapper::mappers(),
            host: Arc::new(web_mapper::BuiltinHost),
            embedded: Some(web_mapper::embedded),
        })
    }

    fn watch_globs(&self) -> Vec<String> {
        vec![
            "**/*.{css,pcss,postcss,scss,less,html,htm,vue,svelte,astro}".to_string(),
            "**/*.{ts,tsx,js,jsx,mts,cts,mjs,cjs}".to_string(),
        ]
    }

    fn watched_files_changed(&self, changes: &[lsproto::FileEvent]) {
        if let Some(index) = self.index.get() {
            for path in changes.iter().filter_map(|change| path_of(&change.uri)) {
                index.file_changed(&path);
            }
        }
    }

    fn dispatch(&self, _ctx: &Context, req: &RequestMessage) -> Result<Dispatch, Error> {
        if req.method == Method::COMPLETION_ITEM_RESOLVE {
            // Items of this crate are complete and carry no data.
            let ours =
                matches!(&req.params, Some(Value::Object(item)) if item.get("data").is_none());
            let item = req.params.clone().unwrap_or_default();
            return Ok(if ours {
                Dispatch::Respond(Box::new(move || Ok(item)))
            } else {
                Dispatch::Pass
            });
        }
        let (Some(workspace), Some(uri)) = (self.workspace(), uri_of(req.params.as_ref())) else {
            return Ok(Dispatch::Pass);
        };
        let Some(path) = path_of(&uri) else {
            return Ok(Dispatch::Pass);
        };
        // The project system has the text of open scripts; a copy is worth it only where style names are likely.
        if !is_plain_script(&path) || req.method == Method::TEXT_DOCUMENT_DID_CLOSE {
            workspace.sync(req)?;
        }
        // Clients ask about colors in every language; the TypeScript server does not know these requests.
        if req.method == lsproto::TEXT_DOCUMENT_COLOR_PRESENTATION_INFO.method {
            let colors = req.params.as_ref().map_or(Value::Null, color::presentations);
            return Ok(Dispatch::Respond(Box::new(move || Ok(colors))));
        }
        if req.method == lsproto::TEXT_DOCUMENT_DOCUMENT_COLOR_INFO.method {
            return Ok(Dispatch::Respond(Box::new(move || {
                let document = FileKind::from_path(&path)
                    .filter(|kind| *kind != FileKind::Script)
                    .and_then(|_| workspace.document(&path));
                Ok(document.map_or_else(
                    || Value::Array(Vec::new()),
                    |document| Workspace::document_colors(&document),
                ))
            })));
        }
        if !is_owned(&path) || is_angular_template(&workspace, &path) {
            return Ok(Dispatch::Pass);
        }
        if req.id.is_none() {
            return Ok(Dispatch::Handled);
        }
        let req = RequestMessage {
            id: req.id.clone(),
            method: req.method,
            params: req.params.clone(),
            ..Default::default()
        };
        Ok(Dispatch::Respond(Box::new(move || workspace.answer(&path, &req))))
    }

    fn code_actions(
        &self,
        ctx: &Context,
        ls: &LanguageService,
        params: &lsproto::CodeActionParams,
        actions: &mut Vec<lsproto::CommandOrCodeAction>,
    ) -> Result<(), Error> {
        web_refactor::code_actions(ctx, ls, params, actions)?;
        match self.index.get() {
            Some(index) => lint::code_actions(ctx, ls, index, params, actions),
            None => Ok(()),
        }
    }

    fn renamed(&self, edit: &mut lsproto::WorkspaceEdit) {
        if let Some(workspace) = self.workspace() {
            rename::adjust(&workspace, edit);
        }
    }

    fn diagnostics(
        &self,
        ctx: &Context,
        ls: &LanguageService,
        uri: &DocumentUri,
        diagnostics: &mut Vec<lsproto::Diagnostic>,
    ) -> Result<(), Error> {
        if let Some(index) = self.index.get() {
            lint::diagnostics(ctx, ls, index, uri, diagnostics);
        }
        template::filter(
            ls,
            uri,
            |text| {
                let path = path_of(uri)?;
                self.workspace()?.document_with_text(&path, text.into())
            },
            diagnostics,
        );
        // Astro has JSX whatever the project's `jsx` option is.
        if matches!(uri.0.rsplit_once('.'), Some((_, "astro"))) {
            diagnostics.retain(|diagnostic| {
                diagnostic.code.as_ref().and_then(|code| code.integer) != Some(17004)
            });
        }
        Ok(())
    }

    fn definition(
        &self,
        _ctx: &Context,
        ls: &LanguageService,
        params: &lsproto::DefinitionParams,
    ) -> Result<Option<lsproto::DefinitionResponse>, Error> {
        let link = self.link_document(ls, &params.text_document.uri, params.position);
        if let Some(page) = link.and_then(|(workspace, document)| {
            workspace.route_definition(&document, params.position)
        }) {
            return Ok(Some(page));
        }
        let Some((workspace, document)) = self.document(ls, &params.text_document.uri) else {
            return Ok(None);
        };
        let response = workspace.definition(&document, params.position);
        Ok(response.locations.as_ref().is_some_and(|found| !found.is_empty()).then_some(response))
    }

    fn hover(
        &self,
        _ctx: &Context,
        ls: &LanguageService,
        params: &lsproto::HoverParams,
    ) -> Result<Option<lsproto::HoverResponse>, Error> {
        let Some((workspace, document)) = self.document(ls, &params.text_document.uri) else {
            return Ok(None);
        };
        let hover = workspace.hover(&document, params.position);
        Ok(hover.map(|hover| lsproto::HoverOrNull { hover: Some(hover) }))
    }

    fn completion(
        &self,
        _ctx: &Context,
        ls: &LanguageService,
        params: &lsproto::CompletionParams,
    ) -> Result<Option<lsproto::CompletionResponse>, Error> {
        let uri = &params.text_document.uri;
        // Everywhere else it negates something, and typing it asks for nothing.
        let is_important = params
            .context
            .as_ref()
            .is_some_and(|context| context.trigger_character.as_deref() == Some(IMPORTANT));
        if is_important {
            let style = self.document(ls, uri).filter(|(_, document)| {
                document.style_at(document.offset(params.position)).is_some()
            });
            return Ok(Some(style.map_or_else(
                || lsproto::CompletionResponse {
                    list: Some(lsproto::CompletionList::default()),
                    ..Default::default()
                },
                |(workspace, document)| workspace.completion(&document, params.position),
            )));
        }
        let link = self.link_document(ls, uri, params.position);
        if let Some(pages) = link
            .and_then(|(workspace, document)| workspace.complete_route(&document, params.position))
        {
            return Ok(Some(pages));
        }
        let Some((workspace, document)) = self.document(ls, uri) else {
            return Ok(None);
        };
        if document.kind == FileKind::Script {
            let (_, file) = ls.get_program_and_file(uri);
            return Ok(workspace.script_completion(&document, file, params.position));
        }
        // A component file: only its styles and class attributes are ours.
        let response = workspace.completion(&document, params.position);
        Ok(response.list.as_ref().is_some_and(|list| !list.items.is_empty()).then_some(response))
    }

    fn shutdown(&self) {
        if let Some(index) = self.index.get() {
            index.close();
        }
    }
}
