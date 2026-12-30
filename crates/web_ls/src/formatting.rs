//! Whole-document formatting for standalone markup and stylesheets.

use tsrs_lsproto::{FormattingOptions, TextEdit, TextEditsOrNull};
use web_index::FileKind;
use web_syntax::Span;
use web_syntax::css::Dialect;

use crate::document::Document;

pub fn format(document: &Document, options: FormattingOptions) -> TextEditsOrNull {
    let text = &*document.text;
    let crlf = text.split_once('\n').is_some_and(|(first, _)| first.ends_with('\r'));
    let width = options.tab_size.clamp(1, 16) as usize;
    let formatted = match document.kind {
        FileKind::Style(dialect) => {
            let syntax = match dialect {
                Dialect::Css => malva::Syntax::Css,
                Dialect::Scss => malva::Syntax::Scss,
                Dialect::Less => malva::Syntax::Less,
            };
            let mut config = malva::config::FormatOptions::default();
            config.layout.indent_width = width;
            config.layout.use_tabs = !options.insert_spaces;
            if crlf {
                config.layout.line_break = malva::config::LineBreak::Crlf;
            }
            malva::format_text(text, syntax, &config).ok()
        }
        FileKind::Markup => {
            let mut config = markup_fmt::config::FormatOptions::default();
            config.layout.indent_width = width;
            config.layout.use_tabs = !options.insert_spaces;
            if crlf {
                config.layout.line_break = markup_fmt::config::LineBreak::Crlf;
            }
            markup_fmt::format_text(text, markup_fmt::Language::Html, &config, |code, _| {
                Ok(code.into())
            })
            .ok()
        }
        FileKind::Script => None,
    };
    let text_edits = formatted.map(|new_text| {
        if new_text == text {
            return Vec::new();
        }
        vec![TextEdit { range: document.range(Span::new(0, text.len())), new_text }]
    });
    TextEditsOrNull { text_edits }
}
