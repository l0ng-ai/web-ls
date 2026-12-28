//! The pages of frameworks whose routes are files: Next.js, Nuxt, `SvelteKit` and Astro. Links to them complete, and go
//! to the page's file.

use tsrs_core::tspath;
use tsrs_ls::lsconv::file_name_to_document_uri;
use tsrs_lsproto::{self as lsproto, CompletionItemKind};
use web_syntax::Span;

use crate::Workspace;
use crate::document::Document;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    /// `app/users/[id]/page.tsx`
    NextApp,
    /// `pages/users/[id].tsx`
    Next,
    /// `pages/users/[id].vue`
    Nuxt,
    /// `src/routes/users/[id]/+page.svelte`
    SvelteKit,
    /// `src/pages/users/[id].astro`
    Astro,
}

/// A dependency, and the directories with its pages.
const FRAMEWORKS: &[(&str, &[(&str, Style)])] = &[
    (
        "\"next\"",
        &[
            ("app", Style::NextApp),
            ("src/app", Style::NextApp),
            ("pages", Style::Next),
            ("src/pages", Style::Next),
        ],
    ),
    ("\"nuxt\"", &[("app/pages", Style::Nuxt), ("pages", Style::Nuxt), ("src/pages", Style::Nuxt)]),
    ("\"@sveltejs/kit\"", &[("src/routes", Style::SvelteKit)]),
    ("\"astro\"", &[("src/pages", Style::Astro)]),
];

/// Attributes and functions that take a path of the site.
const ATTRIBUTES: [&str; 3] = ["href", "to", "action"];
const FUNCTIONS: [&str; 8] = [
    "push",
    "replace",
    "prefetch",
    "redirect",
    "permanentRedirect",
    "navigateTo",
    "goto",
    "preloadData",
];

const MAX_ROUTES: usize = 5000;
const MAX_DEPTH: usize = 20;

struct Route {
    /// `/users/[id]`
    path: String,
    file: String,
}

/// The part of the string around `offset` that is a path of the site: `"/users?a=1"` without the query.
pub fn link_at(text: &str, offset: u32) -> Option<Span> {
    let offset = offset as usize;
    let line = text[..offset].rfind('\n').map_or(0, |n| n + 1);
    let before = &text[line..offset];
    let start = line + before.rfind(['"', '\'', '`'])? + 1;
    let quote = text[..start].chars().next_back()?;
    let rest = &text[start..];
    let end = start + rest.find([quote, '\n', '?', '#']).unwrap_or(rest.len());
    let path = &text[start..end.max(offset)];
    if offset > end || !(path.is_empty() || path.starts_with('/')) || path.contains("${") {
        return None;
    }
    // `href="`, `href={"`, `:to="'`, `push("`
    let mut head = text[line..start - 1].trim_end();
    if let Some(call) = head.strip_suffix('(') {
        let name = call.rsplit(|c: char| !c.is_alphanumeric()).next()?;
        return FUNCTIONS.contains(&name).then(|| Span::new(start, end));
    }
    head = head.trim_end_matches(['{', '"', '\'']).trim_end();
    let name = head.strip_suffix('=')?.trim_end();
    let name = name.rsplit(|c: char| !(c.is_alphanumeric() || c == '-')).next()?;
    ATTRIBUTES.contains(&name).then(|| Span::new(start, end))
}

/// The URL segment of a file or directory name; none if it adds nothing to the URL.
fn segment(style: Style, name: &str) -> Option<&str> {
    match style {
        // Groups and slots.
        Style::NextApp if name.starts_with('(') || name.starts_with('@') => None,
        Style::SvelteKit | Style::Nuxt if name.starts_with('(') && name.ends_with(')') => None,
        _ => Some(name),
    }
}

/// The last segment of the page in the file, empty for an index page; none if the file is not a page.
fn page(style: Style, name: &str) -> Option<&str> {
    let (stem, extension) = name.rsplit_once('.')?;
    let is_script = matches!(extension, "tsx" | "ts" | "jsx" | "js" | "mdx" | "md");
    let stem = match style {
        Style::NextApp => return (is_script && stem == "page").then_some(""),
        Style::SvelteKit => {
            let is_page = extension == "svelte" && stem.split('@').next() == Some("+page");
            return is_page.then_some("");
        }
        Style::Next if is_script && !stem.starts_with('_') => stem,
        Style::Nuxt if extension == "vue" => stem,
        Style::Astro if matches!(extension, "astro" | "md" | "mdx") && !stem.starts_with('_') => {
            stem
        }
        _ => return None,
    };
    Some(if stem == "index" { "" } else { stem })
}

/// How well a route matches the segments of a path: static segments count more than parameters.
fn matches(route: &str, path: &[&str]) -> Option<usize> {
    let mut path = path.iter();
    let mut score = 0;
    for segment in route.split('/').filter(|segment| !segment.is_empty()) {
        if segment.contains("[...") {
            // `[[...slug]]` can be empty, and so can SvelteKit's and Astro's `[...slug]`.
            return Some(score);
        }
        let is_optional = segment.starts_with("[[");
        match path.next() {
            Some(name) if *name == segment => score += 3,
            Some(_) if segment.contains('[') => score += 1,
            None if is_optional => {}
            _ => return None,
        }
    }
    path.next().is_none().then_some(score + 1)
}

impl Workspace {
    /// The site's pages, for a file of its project.
    fn routes(&self, path: &str) -> Vec<Route> {
        let mut directory = tspath::get_directory_path(path);
        loop {
            let manifest = tspath::combine_paths(&directory, &["package.json"]);
            let manifest = self.index.text(&manifest).unwrap_or_default();
            if let Some((_, places)) = FRAMEWORKS.iter().find(|(name, _)| manifest.contains(name)) {
                let mut routes = Vec::new();
                for (place, style) in *places {
                    let root = tspath::combine_paths(&directory, &[place]);
                    self.collect(*style, &root, "", 0, &mut routes);
                }
                return routes;
            }
            let parent = tspath::get_directory_path(&directory);
            if parent == directory {
                return Vec::new();
            }
            directory = parent;
        }
    }

    fn collect(
        &self,
        style: Style,
        directory: &str,
        prefix: &str,
        depth: usize,
        routes: &mut Vec<Route>,
    ) {
        if depth > MAX_DEPTH {
            return;
        }
        let entries = self.index.entries(directory);
        for name in &entries.files {
            if routes.len() >= MAX_ROUTES {
                return;
            }
            if let Some(last) = page(style, name) {
                let path = match (prefix, last) {
                    ("", "") => "/".to_string(),
                    (prefix, "") => prefix.to_string(),
                    (prefix, last) => format!("{prefix}/{last}"),
                };
                routes.push(Route { path, file: tspath::combine_paths(directory, &[name]) });
            }
        }
        for name in &entries.directories {
            let is_private = name.starts_with('_') && style != Style::Nuxt
                || name.starts_with('.')
                || name == "api" && style == Style::Next && depth == 0;
            if is_private {
                continue;
            }
            let prefix = match segment(style, name) {
                Some(segment) => format!("{prefix}/{segment}"),
                None => prefix.to_string(),
            };
            let directory = tspath::combine_paths(directory, &[name]);
            self.collect(style, &directory, &prefix, depth + 1, routes);
        }
    }

    pub(crate) fn complete_route(
        &self,
        document: &Document,
        position: lsproto::Position,
    ) -> Option<lsproto::CompletionResponse> {
        let link = link_at(&document.text, document.offset(position))?;
        let mut paths: Vec<String> =
            self.routes(&document.path).into_iter().map(|route| route.path).collect();
        paths.sort_unstable();
        paths.dedup();
        if paths.is_empty() {
            return None;
        }
        let range = document.range(link);
        let items = paths
            .into_iter()
            .map(|path| lsproto::CompletionItem {
                kind: Some(CompletionItemKind::FILE),
                text_edit: Some(lsproto::TextEditOrInsertReplaceEdit {
                    text_edit: Some(lsproto::TextEdit { range, new_text: path.clone() }),
                    ..Default::default()
                }),
                label: path,
                ..Default::default()
            })
            .collect();
        let list = lsproto::CompletionList { items, ..Default::default() };
        Some(lsproto::CompletionResponse { list: Some(list), ..Default::default() })
    }

    pub(crate) fn route_definition(
        &self,
        document: &Document,
        position: lsproto::Position,
    ) -> Option<lsproto::DefinitionResponse> {
        let link = link_at(&document.text, document.offset(position))?;
        let path = link.text(&document.text);
        if path.is_empty() {
            return None;
        }
        let segments: Vec<&str> = path.split('/').filter(|segment| !segment.is_empty()).collect();
        let route = self
            .routes(&document.path)
            .into_iter()
            .filter_map(|route| Some((matches(&route.path, &segments)?, route)))
            .max_by_key(|(score, _)| *score)?
            .1;
        Some(lsproto::DefinitionResponse {
            locations: Some(vec![lsproto::Location {
                uri: file_name_to_document_uri(&route.file),
                range: lsproto::Range::default(),
            }]),
            ..Default::default()
        })
    }
}
