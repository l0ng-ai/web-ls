//! Runs the server in-process on a virtual project. `/*|*/` marks the cursor; `/*<*/` and `/*>*/` a selection.

use std::sync::Arc;

use tsrs_lsproto::{self as lsproto, DocumentUri, Json, Method, Value};
use web_ls::WebExtension;

use crate::lsptestutil::{
    CloseClient, LSPClient, acknowledge_registrations, new_lsp_client, test_server_options,
};

const CONFIG: &str = r#"{"compilerOptions":{"noLib":true,"jsx":"preserve","strict":true}}"#;

pub struct Project {
    client: Arc<LSPClient>,
    close: CloseClient,
    files: Vec<(String, String)>,
    path: String,
    start: usize,
    end: usize,
}

fn position(text: &str, offset: usize) -> lsproto::Position {
    let before = &text[..offset];
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    lsproto::Position {
        line: before.matches('\n').count() as u32,
        character: before[line_start..].encode_utf16().count() as u32,
    }
}

fn offset(text: &str, position: lsproto::Position) -> usize {
    let start: usize = text.split_inclusive('\n').take(position.line as usize).map(str::len).sum();
    let mut units = 0;
    for (i, c) in text[start..].char_indices() {
        if units >= position.character as usize {
            return start + i;
        }
        units += c.len_utf16();
    }
    text.len()
}

impl Project {
    /// Opens the file with the markers.
    pub fn new(files: &[(&str, &str)]) -> Project {
        let mut opened = None;
        let mut project_files = vec![("/p/tsconfig.json".to_string(), CONFIG.to_string())];
        for (name, content) in files {
            let mut text = (*content).to_string();
            let mut take = |marker: &str| {
                let at = text.find(marker)?;
                text.replace_range(at..at + marker.len(), "");
                Some(at)
            };
            let cursor = take("/*|*/").map(|at| (at, at));
            let selection = take("/*<*/").and_then(|start| Some((start, take("/*>*/")?)));
            let path = format!("/p/{name}");
            if let Some((start, end)) = cursor.or(selection) {
                opened = Some((path.clone(), start, end));
            }
            project_files.push((path, text));
        }
        let (path, start, end) = opened.expect("no file has a marker");

        let borrowed: Vec<(&str, &str)> =
            project_files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        let mut options = test_server_options("/p", &borrowed);
        options.extension = Some(WebExtension::new());
        let (client, close) = new_lsp_client(options, Some(acknowledge_registrations()));
        let (response, _) = client.send_request(
            lsproto::INITIALIZE_INFO,
            lsproto::InitializeParams {
                root_uri: lsproto::DocumentUriOrNull {
                    document_uri: Some(DocumentUri::from("file:///p")),
                },
                ..Default::default()
            },
        );
        assert!(response.error.is_none(), "initialize failed");
        client.send_notification(lsproto::INITIALIZED_INFO, lsproto::InitializedParams::default());
        client.server.init_complete().wait();
        let project = Project { client, close, files: project_files, path, start, end };
        let text = project.text(&project.path).to_string();
        project.client.send_notification(
            lsproto::TEXT_DOCUMENT_DID_OPEN_INFO,
            lsproto::DidOpenTextDocumentParams {
                text_document: lsproto::TextDocumentItem {
                    uri: project.uri(),
                    language_id: lsproto::LanguageKind(match project.path.rsplit('.').next() {
                        Some("tsx") => "typescriptreact",
                        Some("ts") => "typescript",
                        Some("scss") => "scss",
                        Some("less") => "less",
                        Some("html") => "html",
                        _ => "css",
                    }),
                    version: 1,
                    text,
                },
            },
        );
        project
    }

    pub fn close(self) {
        let _ = self.close.close();
    }

    fn text(&self, path: &str) -> &str {
        &self.files.iter().find(|(p, _)| p == path).expect("no such file").1
    }

    fn uri(&self) -> DocumentUri {
        DocumentUri(format!("file://{}", self.path))
    }

    /// Replaces the opened document's selection, as typing does.
    pub fn type_text(&mut self, new_text: &str) {
        let text = self.text(&self.path).to_string();
        let range =
            lsproto::Range { start: position(&text, self.start), end: position(&text, self.end) };
        self.client.send_notification(
            lsproto::TEXT_DOCUMENT_DID_CHANGE_INFO,
            lsproto::DidChangeTextDocumentParams {
                text_document: lsproto::VersionedTextDocumentIdentifier {
                    uri: self.uri(),
                    version: 2,
                },
                content_changes: vec![lsproto::TextDocumentContentChangePartialOrWholeDocument {
                    partial: Some(lsproto::TextDocumentContentChangePartial {
                        range,
                        range_length: None,
                        text: new_text.to_string(),
                    }),
                    ..Default::default()
                }],
            },
        );
        let (path, start, end) = (self.path.clone(), self.start, self.end);
        let file = self.files.iter_mut().find(|(p, _)| *p == path).unwrap();
        file.1.replace_range(start..end, new_text);
        self.start += new_text.len();
        self.end = self.start;
    }

    /// Sends a request at the cursor; `extra` holds more members of the params.
    pub fn request(&self, method: Method, extra: &str) -> Result<Value, String> {
        let text = self.text(&self.path);
        let start = position(text, self.start);
        let end = position(text, self.end);
        let params = format!(
            r#"{{"textDocument":{{"uri":"{}"}},"position":{{"line":{},"character":{}}},"range":{{"start":{{"line":{},"character":{}}},"end":{{"line":{},"character":{}}}}}{extra}}}"#,
            self.uri(),
            start.line,
            start.character,
            start.line,
            start.character,
            end.line,
            end.character,
        );
        let response = self.client.send_raw_request(method, &params);
        match response.error {
            Some(error) => Err(error.message),
            None => Ok(response.result.unwrap_or_default()),
        }
    }

    pub fn typed<T: Json>(&self, method: Method, extra: &str) -> T {
        T::from_json(&self.request(method, extra).expect("the request failed")).expect("bad result")
    }

    /// `file:text` of each location, sorted.
    pub fn show(&self, locations: Option<Vec<lsproto::Location>>) -> Vec<String> {
        let mut shown: Vec<String> = locations
            .unwrap_or_default()
            .iter()
            .map(|location| {
                let path = location.uri.file_name();
                let text = self.text(&path);
                let start = offset(text, location.range.start);
                let end = offset(text, location.range.end);
                let line = position(text, start).line + 1;
                format!("{}:{line}:{}", path.trim_start_matches("/p/"), &text[start..end])
            })
            .collect();
        shown.sort();
        shown
    }

    /// The files an edit changes, with their new text.
    pub fn apply(&self, edit: lsproto::WorkspaceEdit) -> Vec<(String, String)> {
        let mut result = Vec::new();
        for (uri, edits) in edit.changes.unwrap_or_default() {
            let path = uri.file_name();
            let mut text = self.text(&path).to_string();
            let mut edits: Vec<(usize, usize, String)> = edits
                .into_iter()
                .map(|e| (offset(&text, e.range.start), offset(&text, e.range.end), e.new_text))
                .collect();
            // Stable: an insertion precedes a replacement at the same place.
            edits.sort_by_key(|&(start, end, _)| (start, end));
            for (start, end, new_text) in edits.into_iter().rev() {
                text.replace_range(start..end, &new_text);
            }
            result.push((path.trim_start_matches("/p/").to_string(), text));
        }
        result.sort();
        result
    }
}
