//! Paths of files in stylesheets and markup.

use tsrs_core::tspath;
use tsrs_lsproto::CompletionItemKind;
use web_syntax::Span;

use crate::Workspace;
use crate::document::Document;
use crate::items::Items;

/// What a path can lead to.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Use {
    Stylesheet,
    /// Written without the extension and the leading underscore.
    SassModule,
    Image,
    Script,
    Page,
    Media,
    Any,
}

impl Use {
    fn accepts(self, name: &str) -> bool {
        let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
        let list = match self {
            Use::Stylesheet => "css scss less pcss",
            Use::SassModule => "scss sass css",
            Use::Image => "png jpg jpeg gif svg webp avif ico bmp",
            Use::Script => "js mjs cjs ts mts tsx jsx",
            Use::Page => "html htm",
            Use::Media => "mp4 webm ogg mp3 wav m4a vtt png jpg jpeg webp avif",
            Use::Any => return true,
        };
        list.split(' ').any(|accepted| extension.eq_ignore_ascii_case(accepted))
    }
}

/// The path of an attribute's value.
pub fn use_of_attribute(tag: &str, attribute: &str) -> Option<Use> {
    Some(match (tag, attribute) {
        ("script", "src") => Use::Script,
        ("img" | "image" | "input", "src") | (_, "poster") => Use::Image,
        ("source" | "video" | "audio" | "track", "src") => Use::Media,
        ("a" | "area", "href") | ("template", "src") => Use::Page,
        ("link", "href") | ("iframe" | "embed", "src") | ("object", "data") => Use::Any,
        // `<script src>`, `<template src>` and `<style src>` of a component.
        ("style", "src") => Use::Stylesheet,
        _ => return None,
    })
}

impl Workspace {
    /// The directories that a path can start in.
    fn bases(&self, document: &Document, path: &str) -> Vec<(String, usize)> {
        let directory = tspath::get_directory_path(&document.path);
        let project = || {
            let mut directory = directory.clone();
            loop {
                let entries = self.index.entries(&directory);
                if entries.files.iter().any(|name| name == "package.json") {
                    return directory;
                }
                let parent = tspath::get_directory_path(&directory);
                if parent == directory {
                    return tspath::get_directory_path(&document.path);
                }
                directory = parent;
            }
        };
        if path.starts_with("@/") || path.starts_with("~/") {
            let project = project();
            let source = tspath::combine_paths(&project, &["src"]);
            return vec![(source, 2), (project, 2)];
        }
        if path.starts_with('/') {
            let project = project();
            return ["public", "static", ""]
                .iter()
                .map(|name| (tspath::combine_paths(&project, &[name]), 1))
                .collect();
        }
        vec![(directory, 0)]
    }

    /// Adds the files and directories that can follow `path`, up to its last slash.
    pub(crate) fn add_paths(&self, items: &mut Items, document: &Document, path: &str, kind: Use) {
        let written = &path[..path.rfind('/').map_or(0, |slash| slash + 1)];
        for (base, skipped) in self.bases(document, path) {
            let rest = written.get(skipped..).unwrap_or_default();
            let directory = tspath::resolve_path(&base, &[rest]);
            let entries = self.index.entries(&directory);
            for name in &entries.directories {
                if !name.starts_with('.') && name != "node_modules" {
                    items
                        .push(name.as_str(), format!("{name}/"), CompletionItemKind::FOLDER)
                        .rank(1);
                }
            }
            for name in &entries.files {
                let own = tspath::combine_paths(&directory, &[name]);
                if name.starts_with('.') || *own == *document.path || !kind.accepts(name) {
                    continue;
                }
                let text = if kind == Use::SassModule {
                    let stem = name.rsplit_once('.').map_or(name.as_str(), |(stem, _)| stem);
                    stem.strip_prefix('_').unwrap_or(stem)
                } else {
                    name
                };
                items.push(name.as_str(), text, CompletionItemKind::FILE).filter(text).rank(0);
            }
        }
    }

    /// The file a path leads to.
    pub(crate) fn file_at(&self, document: &Document, path: &str) -> Option<String> {
        let path = path.split(['?', '#']).next()?;
        if path.is_empty() || path.contains("://") {
            return None;
        }
        self.bases(document, path).into_iter().find_map(|(base, skipped)| {
            let file = tspath::resolve_path(&base, &[path.get(skipped..)?]);
            let (directory, name) = file.rsplit_once('/')?;
            self.index.entries(directory).files.iter().any(|entry| entry == name).then_some(file)
        })
    }
}

/// The path that `offset` is in: in a string of the statement or in `url(...)`.
pub fn style_path_at(source: &str, statement_start: usize, offset: usize) -> Option<Span> {
    let before = &source[statement_start..offset];
    let opening = before.rfind(['"', '\'', '('])?;
    let is_string = !before[opening..].starts_with('(');
    let start = statement_start + opening + 1;
    let is_path = if is_string {
        let quote = &before[opening..=opening];
        let head = before[..opening].trim_end();
        let is_open = before.matches(quote).count() % 2 == 1;
        let is_rule = ["@import", "@use", "@forward"].iter().any(|rule| head.starts_with(rule));
        is_open && (is_rule || head.ends_with("url("))
    } else {
        before[..opening].ends_with("url")
    };
    let end =
        source[offset..].find(['"', '\'', ')', '\n', ';']).map_or(source.len(), |n| offset + n);
    is_path.then(|| Span::new(start, end))
}
