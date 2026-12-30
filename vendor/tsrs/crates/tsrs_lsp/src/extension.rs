//! The seam other languages plug into (tsrs-only, no Go counterpart).
//!
//! An extension owns documents the TypeScript project system does not handle (`dispatch`), and can add to the answers
//! for the ones it does (`code_actions`, `definition`, `hover`, `completion`). Without one, the server only checks an
//! `Option` per message.

use std::sync::Arc;

use tsrs_core::context::Context;
use tsrs_ls::LanguageService;
use tsrs_lsproto::{self as lsproto, Error, RequestMessage, Value};
use tsrs_vfs::FS;

/// Work that answers a request on a worker thread.
pub type ExtensionWork = Box<dyn FnOnce() -> Result<Value, Error> + Send>;

/// What an extension did with a message.
pub enum Dispatch {
    /// The server handles the message as usual. The extension may still have looked at it.
    Pass,
    /// The extension consumed the notification.
    Handled,
    /// The extension answers the request with the result of this work.
    Respond(ExtensionWork),
    /// The request is a command that makes this edit, which the client applies.
    Edit(Box<lsproto::WorkspaceEdit>),
}

pub trait Extension: Send + Sync {
    /// Adjusts the capabilities the server is about to announce.
    fn initialize(&self, capabilities: &mut lsproto::ServerCapabilities);

    /// Runs once the client is ready; must not block.
    fn initialized(&self, workspace_roots: &[String], fs: Arc<dyn FS>);

    /// Mappers for component files, which run inside the server.
    fn content_mappers(&self) -> Option<tsrs_project::BuiltinContentMappers>;

    /// Globs to watch besides the project system's own.
    fn watch_globs(&self) -> Vec<String>;

    fn watched_files_changed(&self, changes: &[lsproto::FileEvent]);

    /// Sees every message after initialization, in order, on the dispatch thread.
    fn dispatch(&self, ctx: &Context, req: &RequestMessage) -> Result<Dispatch, Error>;

    /// Appends actions to the ones the language service found.
    fn code_actions(
        &self,
        ctx: &Context,
        ls: &LanguageService,
        params: &lsproto::CodeActionParams,
        actions: &mut Vec<lsproto::CommandOrCodeAction>,
    ) -> Result<(), Error>;

    /// Adjusts the edits of a rename to the syntax of the files they are in.
    fn renamed(&self, edit: &mut lsproto::WorkspaceEdit);

    /// Appends diagnostics to the language service's.
    fn diagnostics(
        &self,
        ctx: &Context,
        ls: &LanguageService,
        uri: &lsproto::DocumentUri,
        diagnostics: &mut Vec<lsproto::Diagnostic>,
    ) -> Result<(), Error>;

    /// Answers instead of the language service when it returns `Some`.
    fn definition(
        &self,
        ctx: &Context,
        ls: &LanguageService,
        params: &lsproto::DefinitionParams,
    ) -> Result<Option<lsproto::DefinitionResponse>, Error>;

    /// Answers instead of the language service when it returns `Some`.
    fn hover(
        &self,
        ctx: &Context,
        ls: &LanguageService,
        params: &lsproto::HoverParams,
    ) -> Result<Option<lsproto::HoverResponse>, Error>;

    /// Answers instead of the language service when it returns `Some`.
    fn completion(
        &self,
        ctx: &Context,
        ls: &LanguageService,
        params: &lsproto::CompletionParams,
    ) -> Result<Option<lsproto::CompletionResponse>, Error>;

    /// Adds folding ranges to the language service's.
    fn folding_ranges(&self, uri: &lsproto::DocumentUri, ranges: &mut Vec<lsproto::FoldingRange>);

    fn shutdown(&self);
}
