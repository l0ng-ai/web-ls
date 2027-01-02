//! The web languages of the language server: stylesheets and markup, and the names they share with scripts.
//!
//! It runs inside the TypeScript server (`tsrs_lsp::extension`). Documents only it knows (stylesheets and HTML) never
//! reach the project system. Scripts and component files stay with TypeScript, which asks here first for the names
//! that come from stylesheets.

mod angular;
mod check;
mod color;
mod completion;
mod component;
mod config;
mod data;
mod declared;
mod document;
mod features;
mod formatting;
mod hierarchy;
mod imports;
mod items;
mod lint;
mod markup_completion;
mod paths;
mod project;
mod rename;
mod routes;
mod scripts;
mod structure;
mod style_completion;
mod tailwind;
mod template;
mod vocabulary;

use std::sync::{Arc, Mutex, OnceLock};

use rustc_hash::FxHashSet;
use tsrs_core::context::Context;
use tsrs_ls::LanguageService;
use tsrs_ls::lsconv::file_name_to_document_uri;
use tsrs_lsp::extension::{Dispatch, Extension, Formatting};
use tsrs_lsproto::{
    self as lsproto, CodeActionKind, DocumentUri, Error, Json, Method, RequestMessage, Value,
};
use tsrs_project::BuiltinContentMappers;
use tsrs_vfs::FS;
use web_index::{FileKind, Index, is_plain_script, is_relevant};
use web_syntax::PositionEncoding;
use web_syntax::markup::Language;

use crate::document::Document;
use crate::project::{Libraries, Project};
use crate::tailwind::Designs;

#[derive(Default)]
pub struct WebExtension {
    encoding: OnceLock<PositionEncoding>,
    index: OnceLock<Arc<Index>>,
    libraries: Arc<Libraries>,
    designs: Arc<Designs>,
    snippets: OnceLock<bool>,
    /// The open HTML files whose scripts the TypeScript server has.
    scripts: Mutex<FxHashSet<String>>,
    /// The open scripts with Angular components that have their template or styles in them.
    components: Mutex<FxHashSet<String>>,
}

/// What the features work with.
#[derive(Clone)]
pub(crate) struct Workspace {
    pub index: Arc<Index>,
    pub libraries: Arc<Libraries>,
    pub designs: Arc<Designs>,
    pub encoding: PositionEncoding,
    /// Whether the client can place the cursor inside of completed text.
    pub snippets: bool,
}

impl WebExtension {
    pub fn new() -> Arc<WebExtension> {
        Arc::default()
    }

    /// Waits until the files of the workspace are indexed. Completion and links do not wait: until then they offer
    /// what is indexed so far. Returns at once if the server is not initialized.
    pub fn wait_until_indexed(&self) {
        if let Some(index) = self.index.get() {
            index.wait_until_scanned();
        }
    }

    fn workspace(&self) -> Option<Workspace> {
        Some(Workspace {
            index: Arc::clone(self.index.get()?),
            libraries: Arc::clone(&self.libraries),
            designs: Arc::clone(&self.designs),
            encoding: self.encoding.get().copied().unwrap_or(PositionEncoding::Utf16),
            snippets: self.snippets.get().copied().unwrap_or_default(),
        })
    }

    /// Whether this crate keeps the text of the document. It follows the scripts that have a template or styles, too, and
    /// all of an Angular project: a component can be written in any.
    fn is_followed(&self, workspace: &Workspace, path: &str, req: &RequestMessage) -> bool {
        if !is_plain_script(path) {
            return true;
        }
        let mut components = self.components.lock().unwrap();
        match req.method {
            Method::TEXT_DOCUMENT_DID_OPEN => {
                let is_component = workspace.uses_angular(path)
                    || req
                        .unmarshal_params::<lsproto::DidOpenTextDocumentParams>()
                        .is_ok_and(|params| params.text_document.text.contains("@Component"));
                if is_component {
                    components.insert(path.to_string());
                }
                is_component
            }
            Method::TEXT_DOCUMENT_DID_CLOSE => {
                components.remove(path);
                true
            }
            _ => components.contains(path),
        }
    }

    /// The template or the styles in a script that the position is in, as the language server has them.
    fn inline_document(
        &self,
        ls: &LanguageService,
        uri: &DocumentUri,
        position: lsproto::Position,
    ) -> Option<(Workspace, Document)> {
        let path = path_of(uri).filter(|path| is_plain_script(path))?;
        let text = ls.get_program_and_file(uri).1.original_text();
        if !text.contains("@Component") {
            return None;
        }
        let workspace = self.workspace()?;
        let document = workspace.inline_document(&path, text.into())?;
        let is_inside = document
            .inline
            .as_ref()
            .is_some_and(|(inline, _)| inline.at(document.offset(position)).is_some());
        is_inside.then_some((workspace, document))
    }

    /// What a component file or a template of Angular has besides TypeScript: names of styles, elements, an outline.
    fn component_message(
        workspace: &Workspace,
        path: &str,
        req: &RequestMessage,
    ) -> Option<Dispatch> {
        let document = || {
            let script = || workspace.inline_document(path, workspace.index.text(path)?);
            if is_plain_script(path) { script() } else { workspace.document(path) }
        };
        let position = match req.method {
            Method::TEXT_DOCUMENT_DEFINITION
            | Method::TEXT_DOCUMENT_REFERENCES
            | Method::TEXT_DOCUMENT_DOCUMENT_HIGHLIGHT
            | Method::TEXT_DOCUMENT_PREPARE_RENAME
            | Method::TEXT_DOCUMENT_RENAME => match req.params.as_ref()? {
                Value::Object(params) => {
                    lsproto::Position::from_json(params.get("position")?).ok()?
                }
                _ => return None,
            },
            Method::TEXT_DOCUMENT_DOCUMENT_SYMBOL => {
                let document = document()?;
                let own = workspace.symbols(&document).document_symbols?;
                let uri = document.uri();
                let restore = move |result| with_symbols(result, own, &uri);
                let message = RequestMessage {
                    id: req.id.clone(),
                    method: req.method,
                    params: req.params.clone(),
                    ..Default::default()
                };
                return Some(Dispatch::Redirect(Box::new(message), Some(Box::new(restore))));
            }
            _ => return None,
        };
        let document = document()?;
        document.language?;
        if document
            .inline
            .as_ref()
            .is_some_and(|(inline, _)| inline.at(document.offset(position)).is_none())
        {
            return None;
        }
        if req.method == Method::TEXT_DOCUMENT_REFERENCES
            && workspace.is_angular(&document)
            && let Some((declaration, class)) =
                workspace.template_target(&document, document.offset(position))
        {
            // Those of the class, with the ones in templates.
            let mut params = req.unmarshal_params::<lsproto::ReferenceParams>().ok()?;
            params.text_document.uri = class.uri;
            params.position = class.range.start;
            let message = RequestMessage {
                id: req.id.clone(),
                method: req.method,
                params: Some(params.to_json()),
                ..Default::default()
            };
            return Some(Self::with_template_uses(workspace, message, move |_| Some(declaration)));
        }
        let is_rename = matches!(
            req.method,
            Method::TEXT_DOCUMENT_PREPARE_RENAME | Method::TEXT_DOCUMENT_RENAME
        );
        let is_own = workspace.is_own_name(&document, position)
            || is_rename && structure::renamed_tags(&document, position).is_some();
        if !is_own {
            return None;
        }
        let workspace = workspace.clone();
        let req = RequestMessage {
            id: req.id.clone(),
            method: req.method,
            params: req.params.clone(),
            ..Default::default()
        };
        Some(Dispatch::Respond(Box::new(move || workspace.answer(&document, &req))))
    }

    /// Adds the uses in templates to the references of the class of a component, directive or pipe.
    fn with_template_uses(
        workspace: &Workspace,
        message: RequestMessage,
        declaration: impl FnOnce(&Workspace) -> Option<Arc<angular::Declaration>> + Send + 'static,
    ) -> Dispatch {
        let workspace = workspace.clone();
        let restore = move |result: Value| {
            let Some(declaration) = declaration(&workspace) else {
                return result;
            };
            let Ok(mut response) = lsproto::ReferencesResponse::from_json(&result) else {
                return result;
            };
            let locations = response.locations.get_or_insert_default();
            for own in workspace.template_uses(&declaration) {
                if !locations.contains(&own) {
                    locations.push(own);
                }
            }
            response.to_json()
        };
        Dispatch::Redirect(Box::new(message), Some(Box::new(restore)))
    }

    /// The references of a class that templates can use.
    fn class_references(
        workspace: &Workspace,
        path: &str,
        req: &RequestMessage,
    ) -> Option<Dispatch> {
        if req.method != Method::TEXT_DOCUMENT_REFERENCES || !is_plain_script(path) {
            return None;
        }
        let position = req.unmarshal_params::<lsproto::ReferenceParams>().ok()?.position;
        let text = workspace.index.text(path)?;
        let document = workspace.other_document(path, Arc::clone(&text));
        let word = word_at(&text, document.offset(position)).to_string();
        workspace.script_target(path, &text, &word)?;
        let message = RequestMessage {
            id: req.id.clone(),
            method: req.method,
            params: req.params.clone(),
            ..Default::default()
        };
        let path = path.to_string();
        Some(Self::with_template_uses(workspace, message, move |workspace| {
            workspace.script_target(&path, &text, &word)
        }))
    }

    /// What the TypeScript server does with a message about an HTML file: it knows the scripts in it.
    fn script_message(
        &self,
        workspace: &Workspace,
        uri: &DocumentUri,
        path: &str,
        req: &RequestMessage,
    ) -> Option<Dispatch> {
        if FileKind::from_path(path) != Some(FileKind::Markup) {
            return None;
        }
        let mut open = self.scripts.lock().unwrap();
        if req.method == Method::TEXT_DOCUMENT_DID_CLOSE {
            let message = open.remove(path).then(|| scripts::close(uri))?;
            return Some(Dispatch::Redirect(Box::new(message), None));
        }
        let document = workspace.document(path)?;
        let is_open = open.contains(path);
        if matches!(req.method, Method::TEXT_DOCUMENT_DID_OPEN | Method::TEXT_DOCUMENT_DID_CHANGE) {
            if !is_open && scripts::contents(&document.text).is_empty() {
                return None;
            }
            let version = match req.params.as_ref()? {
                Value::Object(params) => match params.get("textDocument")? {
                    Value::Object(document) => i32::from_json(document.get("version")?).ok()?,
                    _ => return None,
                },
                _ => return None,
            };
            open.insert(path.to_string());
            let message = scripts::synchronize(&document, workspace.encoding, version, is_open);
            return Some(Dispatch::Redirect(Box::new(message), None));
        }
        if !is_open || !scripts::is_answered(&document, req) {
            return None;
        }
        let (message, method) = (scripts::request(uri, req), req.method);
        let restore = move |result| scripts::restore(&document, method, result);
        Some(Dispatch::Redirect(Box::new(message), Some(Box::new(restore))))
    }

    fn json_document(
        &self,
        ls: &LanguageService,
        uri: &DocumentUri,
    ) -> Option<(Workspace, Document)> {
        let path = path_of(uri).filter(|path| config::is_config(path))?;
        let workspace = self.workspace()?;
        let text = ls.get_program_and_file(uri).1.original_text();
        let document = workspace.other_document(&path, text.into());
        Some((workspace, document))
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
            let is_followed = self.components.lock().unwrap().contains(&path);
            if !is_followed && workspace.index.text(&path).is_none_or(|indexed| *indexed != *text) {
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
/// program's (`web_mapper::referenced`).
fn is_angular_template(workspace: &Workspace, path: &str) -> bool {
    path.strip_suffix(".html").is_some()
        && (is_usual_template(workspace, path) || workspace.component_of(path).is_some())
}

/// Whether the script with the name of the template mentions it.
fn is_usual_template(workspace: &Workspace, path: &str) -> bool {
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

/// `textDocument.uri` of any request's params; `_vs_onAutoInsert` has a name of its own for it.
fn uri_of(params: Option<&Value>) -> Option<DocumentUri> {
    let Value::Object(params) = params? else {
        return None;
    };
    let Value::Object(document) =
        params.get("textDocument").or_else(|| params.get("_vs_textDocument"))?
    else {
        return None;
    };
    let Value::String(uri) = document.get("uri")? else {
        return None;
    };
    Some(DocumentUri(uri.clone()))
}

impl Workspace {
    /// Whether the markup is the template of an Angular component.
    pub(crate) fn is_angular(&self, document: &Document) -> bool {
        document.inline.is_some() || is_angular_template(self, &document.path)
    }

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
    fn answer(&self, document: &Document, req: &RequestMessage) -> Result<Value, Error> {
        Ok(match req.method {
            Method::TEXT_DOCUMENT_FORMATTING => {
                let params = req.unmarshal_params::<lsproto::DocumentFormattingParams>()?;
                formatting::format(document, self.is_angular(document), params.options).to_json()
            }
            Method::TEXT_DOCUMENT_DIAGNOSTIC => {
                let items = check::diagnostics(document);
                lsproto::RelatedFullDocumentDiagnosticReport { items, ..Default::default() }
                    .to_json()
            }
            Method::TEXT_DOCUMENT_CODE_ACTION => {
                let params = req.unmarshal_params::<lsproto::CodeActionParams>()?;
                let actions = check::fixes(document, params.range, params.context.only.as_deref());
                lsproto::CodeActionResponse { command_or_code_action_array: Some(actions) }
                    .to_json()
            }
            Method::TEXT_DOCUMENT_HOVER => {
                let params = req.unmarshal_params::<lsproto::HoverParams>()?;
                lsproto::HoverOrNull { hover: self.hover(document, params.position) }.to_json()
            }
            Method::TEXT_DOCUMENT_DEFINITION => {
                let params = req.unmarshal_params::<lsproto::DefinitionParams>()?;
                self.definition(document, params.position).to_json()
            }
            Method::TEXT_DOCUMENT_REFERENCES => {
                let params = req.unmarshal_params::<lsproto::ReferenceParams>()?;
                self.references(document, params.position, params.context.include_declaration)
                    .to_json()
            }
            Method::TEXT_DOCUMENT_DOCUMENT_HIGHLIGHT => {
                let params = req.unmarshal_params::<lsproto::DocumentHighlightParams>()?;
                self.highlights(document, params.position).to_json()
            }
            Method::TEXT_DOCUMENT_PREPARE_RENAME => {
                let params = req.unmarshal_params::<lsproto::PrepareRenameParams>()?;
                self.prepare_rename(document, params.position).to_json()
            }
            Method::TEXT_DOCUMENT_RENAME => {
                let params = req.unmarshal_params::<lsproto::RenameParams>()?;
                self.rename(document, params.position, &params.new_name)?.to_json()
            }
            Method::TEXT_DOCUMENT_COMPLETION => {
                let params = req.unmarshal_params::<lsproto::CompletionParams>()?;
                let trigger = params
                    .context
                    .as_ref()
                    .and_then(|context| context.trigger_character.as_deref());
                self.completion(document, params.position, trigger, None)?.response().to_json()
            }
            Method::TEXT_DOCUMENT_DOCUMENT_SYMBOL => self.symbols(document).to_json(),
            Method::TEXT_DOCUMENT_FOLDING_RANGE => {
                let folding_ranges = Some(self.folding_ranges(document));
                lsproto::FoldingRangeResponse { folding_ranges }.to_json()
            }
            Method::TEXT_DOCUMENT_SELECTION_RANGE
            | Method::TEXT_DOCUMENT_LINKED_EDITING_RANGE
            | AUTO_INSERT => structural(document, req)?.unwrap_or_default(),
            _ => Value::Null,
        })
    }
}

/// TypeScript's outline of a component file with that of its template and styles.
fn with_symbols(result: Value, own: Vec<lsproto::DocumentSymbol>, uri: &DocumentUri) -> Value {
    let Ok(mut response) = lsproto::DocumentSymbolResponse::from_json(&result) else {
        return result;
    };
    // The client takes only a flat list.
    if let Some(symbols) = &mut response.symbol_informations {
        let mut rest = own;
        rest.reverse();
        while let Some(symbol) = rest.pop() {
            symbols.push(lsproto::SymbolInformation {
                name: symbol.name,
                kind: symbol.kind,
                location: lsproto::Location { uri: uri.clone(), range: symbol.range },
                ..Default::default()
            });
            rest.extend(symbol.children.into_iter().flatten().rev());
        }
        symbols.sort_by_key(|symbol| {
            let start = symbol.location.range.start;
            (start.line, start.character)
        });
        return response.to_json();
    }
    let symbols = response.document_symbols.get_or_insert_default();
    symbols.extend(own);
    symbols.sort_by_key(|symbol| (symbol.range.start.line, symbol.range.start.character));
    response.to_json()
}

/// The identifier at the offset.
fn word_at(text: &str, offset: u32) -> &str {
    let is_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    let (before, after) = text.split_at(offset as usize);
    let start = before.trim_end_matches(is_word).len();
    let end = after.find(|c| !is_word(c)).unwrap_or(after.len());
    &text[start..offset as usize + end]
}

/// Where Astro's types declare what `Astro` is. The name itself is declared by the compiler.
fn astro_global(ls: &LanguageService) -> Vec<lsproto::Location> {
    const NAME: &str = "interface AstroGlobal<";
    let files = ls.get_program().source_files().iter();
    files
        .filter(|file| file.is_declaration_file() && file.file_name().contains("astro"))
        .filter_map(|file| {
            let start = file.text().find(NAME)? + "interface ".len();
            let range =
                tsrs_core::TextRange::new(start as u32, (start + "AstroGlobal".len()) as u32);
            Some(lsproto::Location {
                uri: file_name_to_document_uri(file.file_name()),
                range: ls.converters().to_lsp_range(&**file, range).0,
            })
        })
        .collect()
}

/// Characters that ask for completion in styles and markup only: `!important`, `color:`, `&nbsp;`, `var(`, `*ngIf`,
/// `[value]`, `v-`.
const TRIGGERS: [&str; 7] = ["!", ":", "&", "(", "*", "[", "-"];

const AUTO_INSERT: Method = lsproto::TEXT_DOCUMENT_VS_ON_AUTO_INSERT_INFO.method;

/// Answers what the text alone decides. None if it is not about markup or styles.
fn structural(document: &Document, req: &RequestMessage) -> Result<Option<Value>, Error> {
    let is_component = !is_owned(&document.path);
    Ok(match req.method {
        Method::TEXT_DOCUMENT_LINKED_EDITING_RANGE => {
            let params = req.unmarshal_params::<lsproto::LinkedEditingRangeParams>()?;
            structure::linked_ranges(document, params.position).map(|found| found.to_json())
        }
        AUTO_INSERT => {
            let params = req.unmarshal_params::<lsproto::VSOnAutoInsertParams>()?;
            structure::auto_insert(document, params.vs_position, &params.vs_ch)
                .map(|found| found.to_json())
        }
        Method::TEXT_DOCUMENT_DOCUMENT_HIGHLIGHT => {
            let params = req.unmarshal_params::<lsproto::DocumentHighlightParams>()?;
            structure::tag_highlights(document, params.position).map(|found| found.to_json())
        }
        Method::TEXT_DOCUMENT_SELECTION_RANGE => {
            let params = req.unmarshal_params::<lsproto::SelectionRangeParams>()?;
            (!is_component || structure::is_in_markup(document, &params.positions))
                .then(|| structure::selection_ranges(document, &params.positions).to_json())
        }
        _ => None,
    })
}

const ADD_MISSING_IMPORTS: CodeActionKind = CodeActionKind("source.addMissingImports.ts");

/// The files besides scripts that stylesheets, markup and scripts name.
const RENAMED_EXTENSIONS: &str = "vue,svelte,astro,css,pcss,postcss,scss,less,html,htm,png,jpg,jpeg,gif,svg,webp,avif,\
                                  ico,bmp,mp4,webm,ogg,mp3,wav,m4a,vtt,woff,woff2,ttf,otf";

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
            let kinds = options.code_action_kinds.get_or_insert_default();
            kinds.extend(web_refactor::KINDS);
            kinds.push(ADD_MISSING_IMPORTS);
        }
        if let Some(provider) = &mut capabilities.completion_provider {
            provider.trigger_characters.get_or_insert_default().extend(TRIGGERS.map(String::from));
        }
        // Renaming a component, a stylesheet, an image or a directory updates the paths to it, like renaming a script.
        if let Some(registration) = capabilities
            .workspace
            .as_mut()
            .and_then(|workspace| workspace.file_operations.as_mut())
            .and_then(|operations| operations.will_rename.as_mut())
            && let Some(filter) = registration.filters.first().cloned()
        {
            let files = lsproto::FileOperationPattern {
                glob: format!("**/*.{{{RENAMED_EXTENSIONS}}}"),
                ..filter.pattern
            };
            let directories = lsproto::FileOperationPattern {
                glob: "**/*".to_string(),
                matches: Some(lsproto::FileOperationPatternKind::FOLDER),
                ..Default::default()
            };
            registration.filters.extend([files, directories].map(|pattern| {
                lsproto::FileOperationFilter { pattern, scheme: filter.scheme.clone() }
            }));
        }
        capabilities.execute_command_provider = Some(lsproto::ExecuteCommandOptions {
            commands: vec![angular::EDIT_COMMAND.to_string()],
            ..Default::default()
        });
        capabilities.type_hierarchy_provider =
            Some(lsproto::BooleanOrTypeHierarchyOptionsOrTypeHierarchyRegistrationOptions {
                boolean: Some(true),
                ..Default::default()
            });
        capabilities.color_provider = Json::from_json(&Value::Bool(true)).ok();
        capabilities.document_link_provider = Some(lsproto::DocumentLinkOptions::default());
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
            referenced: Some(web_mapper::referenced),
        })
    }

    fn watch_globs(&self) -> Vec<String> {
        vec![
            "**/*.{css,pcss,postcss,scss,less,html,htm,vue,svelte,astro}".to_string(),
            "**/*.{ts,tsx,js,jsx,mts,cts,mjs,cjs}".to_string(),
            // What a package depends on.
            "**/package.json".to_string(),
        ]
    }

    fn watched_files_changed(&self, changes: &[lsproto::FileEvent]) {
        if let Some(index) = self.index.get() {
            for path in changes.iter().filter_map(|change| path_of(&change.uri)) {
                index.file_changed(&path);
                self.libraries.angular.file_changed(&path);
            }
        }
    }

    fn dispatch(&self, ctx: &Context, req: &RequestMessage) -> Result<Dispatch, Error> {
        if req.method == Method::COMPLETION_ITEM_RESOLVE {
            let item = req.params.clone().unwrap_or_default();
            return Ok(match items::resolve(&item) {
                Some(item) => Dispatch::Respond(Box::new(move || Ok(item))),
                None => Dispatch::Pass,
            });
        }
        if req.method == lsproto::WORKSPACE_EXECUTE_COMMAND_INFO.method {
            let params = req.unmarshal_params::<lsproto::ExecuteCommandParams>()?;
            let edit = params.arguments.as_ref().and_then(|arguments| arguments.first());
            return Ok(match edit.filter(|_| params.command == angular::EDIT_COMMAND) {
                Some(edit) => Dispatch::Edit(Box::new(lsproto::WorkspaceEdit::from_json(edit)?)),
                None => Dispatch::Pass,
            });
        }
        self.snippets.get_or_init(|| {
            let client = lsproto::get_client_capabilities(ctx);
            client.text_document.completion.completion_item.snippet_support
        });
        let (Some(workspace), Some(uri)) = (self.workspace(), uri_of(req.params.as_ref())) else {
            return Ok(Dispatch::Pass);
        };
        let Some(path) = path_of(&uri) else {
            return Ok(Dispatch::Pass);
        };
        // The project system has the text of open scripts; a copy is worth it only where style names are likely, and with
        // Angular, whose components name their templates.
        if self.is_followed(&workspace, &path, req) {
            workspace.sync(req)?;
            if is_plain_script(&path) && req.id.is_none() {
                self.libraries.angular.file_changed(&path);
            }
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
        if req.method == lsproto::TEXT_DOCUMENT_DOCUMENT_LINK_INFO.method {
            return Ok(Dispatch::Respond(Box::new(move || {
                let document = FileKind::from_path(&path)
                    .filter(|kind| *kind != FileKind::Script)
                    .and_then(|_| workspace.document(&path));
                let links = document.map(|document| workspace.links(&document));
                Ok(links.unwrap_or_else(|| Value::Array(Vec::new())))
            })));
        }
        let is_typescripts = if !is_owned(&path) {
            true
        } else if req.id.is_none() && path.strip_suffix(".html").is_some() {
            // An edit of a script can make any open file a template, so the server has all, besides the scripts in them.
            let is_shared = is_usual_template(&workspace, &path) || workspace.uses_angular(&path);
            if is_shared
                && let Some(Dispatch::Redirect(scripts, _)) =
                    self.script_message(&workspace, &uri, &path, req)
            {
                return Ok(Dispatch::Also(scripts));
            }
            is_shared
        } else {
            // TypeScript does not format markup.
            is_angular_template(&workspace, &path) && req.method != Method::TEXT_DOCUMENT_FORMATTING
        };
        if is_typescripts {
            // Decided here: what is not about markup is TypeScript's to answer.
            let is_structural = matches!(
                req.method,
                Method::TEXT_DOCUMENT_LINKED_EDITING_RANGE
                    | Method::TEXT_DOCUMENT_DOCUMENT_HIGHLIGHT
                    | Method::TEXT_DOCUMENT_SELECTION_RANGE
                    | AUTO_INSERT
            );
            if is_structural
                && let Some(document) = if self.components.lock().unwrap().contains(&path) {
                    workspace
                        .index
                        .text(&path)
                        .and_then(|text| workspace.inline_document(&path, text))
                } else {
                    workspace.document(&path).filter(|document| document.language.is_some())
                }
                && let Some(answer) = structural(&document, req)?
            {
                return Ok(Dispatch::Respond(Box::new(move || Ok(answer))));
            }
            let is_component =
                !is_plain_script(&path) || self.components.lock().unwrap().contains(&path);
            if is_component && let Some(answer) = rename::dispatch(&workspace, &path, req)? {
                return Ok(answer);
            }
            let own = is_component.then(|| Self::component_message(&workspace, &path, req));
            let own = own.flatten().or_else(|| Self::class_references(&workspace, &path, req));
            return Ok(own.unwrap_or(Dispatch::Pass));
        }
        if let Some(redirect) = self.script_message(&workspace, &uri, &path, req) {
            return Ok(redirect);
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
        Ok(Dispatch::Respond(Box::new(move || match workspace.document(&path) {
            Some(document) => workspace.answer(&document, &req),
            None => Ok(Value::Null),
        })))
    }

    fn code_actions(
        &self,
        ctx: &Context,
        ls: &LanguageService,
        params: &lsproto::CodeActionParams,
        actions: &mut Vec<lsproto::CommandOrCodeAction>,
    ) -> Result<(), Error> {
        web_refactor::code_actions(ctx, ls, params, actions)?;
        // Only when asked for by name: `source.fixAll` adds them, too.
        let asks = |only: &CodeActionKind| {
            only.contains(ADD_MISSING_IMPORTS)
                && !only.0.is_empty()
                && *only != CodeActionKind::SOURCE
        };
        if params.context.only.iter().flatten().any(asks)
            && let Some(action) =
                ls.add_missing_imports(ctx, &params.text_document.uri, ADD_MISSING_IMPORTS)?
        {
            let code_action = Some(action);
            actions.push(lsproto::CommandOrCodeAction { code_action, ..Default::default() });
        }
        if let Some(path) = path_of(&params.text_document.uri)
            && FileKind::from_path(&path) == Some(FileKind::Markup)
            && let Some(document) = self.workspace().and_then(|own| own.document(&path))
        {
            actions.extend(check::fixes(&document, params.range, params.context.only.as_deref()));
        }
        match self.index.get() {
            Some(index) => lint::code_actions(ctx, ls, index, params, actions),
            None => Ok(()),
        }
    }

    fn renamed(
        &self,
        params: &lsproto::RenameParams,
        edit: &mut lsproto::WorkspaceEdit,
    ) -> Result<(), Error> {
        self.workspace().map_or(Ok(()), |workspace| {
            rename::finish(&workspace, &params.text_document.uri, edit).map_err(features::failed)
        })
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
        // The styles of components, whose scripts and templates the language service checks.
        if let Some(path) = path_of(uri)
            && FileKind::from_path(&path) == Some(FileKind::Markup)
            && let Some(workspace) = self.workspace()
        {
            let (_, file) = ls.get_program_and_file(uri);
            if let Some(document) = workspace.document_with_text(&path, file.original_text().into())
            {
                diagnostics.extend(check::diagnostics(&document));
                diagnostics.extend(
                    workspace.missing_pipes(&document, || template::are_bodies_checked(ls)),
                );
            }
        }
        if let Some(path) = path_of(uri).filter(|path| is_plain_script(path))
            && let Some(workspace) = self.workspace()
        {
            let text = ls.get_program_and_file(uri).1.original_text();
            if text.contains("@Component")
                && let Some(document) = workspace.inline_document(&path, text.into())
            {
                diagnostics.extend(check::diagnostics(&document));
                diagnostics.extend(
                    workspace.missing_pipes(&document, || template::are_bodies_checked(ls)),
                );
            }
        }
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
        if let Some((workspace, document)) = self.json_document(ls, &params.text_document.uri) {
            return Ok(workspace.config_definition(&document, params.position));
        }
        if let Some(workspace) = self.workspace()
            && let Some(path) = path_of(&params.text_document.uri)
        {
            let text = ls.get_program_and_file(&params.text_document.uri).1.original_text();
            let document = workspace.other_document(&path, text.into());
            if let Some(found) = workspace.selector_definition(&document, params.position) {
                return Ok(Some(found));
            }
            let offset = document.offset(params.position);
            if Language::from_path(&path) == Some(Language::Astro)
                && word_at(&document.text, offset) == "Astro"
            {
                let locations = astro_global(ls);
                if !locations.is_empty() {
                    let locations = Some(locations);
                    return Ok(Some(lsproto::DefinitionResponse {
                        locations,
                        ..Default::default()
                    }));
                }
            }
            if let Some(file) = workspace.component_file(&document, offset) {
                let locations = Some(vec![file]);
                return Ok(Some(lsproto::DefinitionResponse { locations, ..Default::default() }));
            }
        }
        let link = self.link_document(ls, &params.text_document.uri, params.position);
        if let Some(page) = link.and_then(|(workspace, document)| {
            workspace.route_definition(&document, params.position)
        }) {
            return Ok(Some(page));
        }
        let uri = &params.text_document.uri;
        let Some((workspace, document)) =
            self.inline_document(ls, uri, params.position).or_else(|| self.document(ls, uri))
        else {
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
        if let Some((workspace, document)) = self.json_document(ls, &params.text_document.uri) {
            let help = workspace.config_hover(&document, params.position);
            return Ok(help.map(|(span, text)| lsproto::HoverOrNull {
                hover: Some(features::markdown_hover(text, document.range(span))),
            }));
        }
        let uri = &params.text_document.uri;
        let Some((workspace, document)) =
            self.inline_document(ls, uri, params.position).or_else(|| self.document(ls, uri))
        else {
            return Ok(None);
        };
        let hover = workspace.hover(&document, params.position);
        Ok(hover.map(|hover| lsproto::HoverOrNull { hover: Some(hover) }))
    }

    fn formatting(
        &self,
        ctx: &Context,
        ls: &LanguageService,
        uri: &DocumentUri,
        options: lsproto::FormattingOptions,
        what: Formatting,
    ) -> Option<Vec<lsproto::TextEdit>> {
        let path = path_of(uri)?;
        Language::from_path(&path).filter(|language| *language != Language::Html)?;
        let text = ls.get_program_and_file(uri).1.original_text();
        let document = self.workspace()?.document_with_text(&path, text.into())?;
        Some(formatting::format_scripts(ctx, ls, &document, options, what))
    }

    fn completion(
        &self,
        ctx: &Context,
        ls: &LanguageService,
        params: &lsproto::CompletionParams,
    ) -> Result<Option<lsproto::CompletionResponse>, Error> {
        let uri = &params.text_document.uri;
        if let Some((workspace, document)) = self.json_document(ls, uri) {
            return Ok(workspace.complete_config(&document, params.position));
        }
        let trigger =
            params.context.as_ref().and_then(|context| context.trigger_character.as_deref());
        // In a script these characters ask for nothing.
        let is_own = trigger.is_some_and(|trigger| TRIGGERS.contains(&trigger));
        let nothing = || lsproto::CompletionResponse {
            list: Some(lsproto::CompletionList::default()),
            ..Default::default()
        };
        let inline = self.inline_document(ls, uri, params.position);
        if inline.is_none()
            && is_own
            && path_of(uri).is_some_and(|path| Language::from_path(&path).is_none())
        {
            return Ok(Some(nothing()));
        }
        let link = self.link_document(ls, uri, params.position);
        if let Some(pages) = link
            .and_then(|(workspace, document)| workspace.complete_route(&document, params.position))
        {
            return Ok(Some(pages));
        }
        let Some((workspace, document)) = inline.or_else(|| self.document(ls, uri)) else {
            return Ok(None);
        };
        if document.kind == FileKind::Script {
            let (_, file) = ls.get_program_and_file(uri);
            return Ok(workspace.script_completion(&document, file, params.position));
        }
        let project = Project { ctx, ls, uri };
        let items = workspace.completion(&document, params.position, trigger, Some(&project))?;
        // Expressions are TypeScript's.
        Ok(match items.list.is_empty() {
            false => Some(items.response()),
            true if is_own => Some(nothing()),
            true if workspace.is_angular(&document) => {
                let context = params.context.as_ref();
                let mut response = ls.provide_completion(ctx, uri, params.position, context)?;
                markup_completion::complete_expression(&document, params.position, &mut response);
                Some(response)
            }
            true => None,
        })
    }

    fn files_renamed(
        &self,
        renames: &[(DocumentUri, DocumentUri)],
        changes: &mut Vec<lsproto::TextDocumentEditOrCreateFileOrRenameFileOrDeleteFile>,
    ) {
        if let Some(workspace) = self.workspace() {
            workspace.index.wait_until_scanned();
            workspace.update_paths(renames, changes);
        }
    }

    fn workspace_symbols(&self, query: &str, symbols: &mut Vec<lsproto::SymbolInformation>) {
        if let Some(workspace) = self.workspace() {
            symbols.extend(workspace.style_symbols(query));
        }
    }

    fn prepare_type_hierarchy(
        &self,
        ctx: &Context,
        ls: &LanguageService,
        params: &lsproto::TypeHierarchyPrepareParams,
    ) -> Result<lsproto::TypeHierarchyPrepareResponse, Error> {
        let type_hierarchy_items = hierarchy::prepare(ctx, ls, params);
        Ok(lsproto::TypeHierarchyPrepareResponse { type_hierarchy_items })
    }

    fn supertypes(
        &self,
        ctx: &Context,
        ls: &LanguageService,
        item: &lsproto::TypeHierarchyItem,
    ) -> Result<lsproto::TypeHierarchySupertypesResponse, Error> {
        let type_hierarchy_items = hierarchy::supertypes(ctx, ls, item);
        Ok(lsproto::TypeHierarchySupertypesResponse { type_hierarchy_items })
    }

    fn subtypes(
        &self,
        ctx: &Context,
        ls: &LanguageService,
        item: &lsproto::TypeHierarchyItem,
    ) -> Result<lsproto::TypeHierarchySubtypesResponse, Error> {
        let type_hierarchy_items = hierarchy::subtypes(ctx, ls, item);
        Ok(lsproto::TypeHierarchySubtypesResponse { type_hierarchy_items })
    }

    fn folding_ranges(&self, uri: &DocumentUri, ranges: &mut Vec<lsproto::FoldingRange>) {
        let document = path_of(uri)
            .filter(|path| Language::from_path(path).is_some())
            .and_then(|path| self.workspace()?.document(&path));
        if let (Some(workspace), Some(document)) = (self.workspace(), document) {
            ranges.extend(workspace.folding_ranges(&document));
            ranges.sort_by_key(|range| (range.start_line, std::cmp::Reverse(range.end_line)));
            ranges.dedup_by_key(|range| range.start_line);
        }
    }

    fn shutdown(&self) {
        if let Some(index) = self.index.get() {
            index.close();
        }
    }
}
