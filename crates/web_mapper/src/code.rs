//! Generated TypeScript with the source range each part came from.

use crate::expression::quoted;
use rustc_hash::FxHashSet;
use tsrs_core::P;
use tsrs_spanmap::{Feature, Kind, Segment, SpanMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Span {
        Span { start: start as u32, end: end as u32 }
    }

    pub fn text(self, source: &str) -> &str {
        &source[self.start as usize..self.end as usize]
    }

    /// The span without surrounding whitespace.
    #[must_use]
    pub fn trimmed(self, source: &str) -> Span {
        let text = self.text(source);
        let start = self.start as usize + (text.len() - text.trim_start().len());
        Span::new(start, start + text.trim().len())
    }
}

/// Everything that finds a declaration or its uses.
pub const LINK: Feature = Feature::Definition
    .union(Feature::TypeDefinition)
    .union(Feature::Implementation)
    .union(Feature::References)
    .union(Feature::DocumentHighlights)
    .union(Feature::Rename)
    .union(Feature::CallHierarchy);

/// The names that generated code declares, wherever they are in the text.
fn names(text: &str) -> impl Iterator<Item = &str> {
    memchr::memmem::find_iter(text.as_bytes(), "__VLS_").map(|start| {
        let name = &text[start..];
        &name[..name.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(name.len())]
    })
}

/// A part of a replacement.
#[derive(Clone, Debug)]
pub enum Piece {
    Text(String),
    Source { text: String, span: Span, kind: Kind, features: Feature },
}

/// Replaces a range of generated text.
#[derive(Clone, Debug)]
pub struct Edit {
    pub start: u32,
    pub end: u32,
    pub pieces: Vec<Piece>,
}

#[derive(Clone, Debug, Default)]
pub struct Code {
    pub text: String,
    pub segments: Vec<Segment>,
}

impl Code {
    pub fn len(&self) -> u32 {
        self.text.len() as u32
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Text with no counterpart in the source.
    pub fn push(&mut self, text: &str) {
        self.text.push_str(text);
    }

    /// Source text, copied.
    pub fn copy(&mut self, source: &str, span: Span, features: Feature) {
        self.mapped(span.text(source), span, Kind::VERBATIM, features);
    }

    /// Text that stands for the source range as a whole.
    pub fn mapped(&mut self, text: &str, span: Span, kind: Kind, features: Feature) {
        let start = self.len();
        self.text.push_str(text);
        self.segments.push(Segment {
            virtual_start: start,
            virtual_end: self.len(),
            original_start: span.start,
            original_end: span.end,
            kind,
            features,
        });
    }

    /// Writes a string that is `span` in the source.
    pub fn string(&mut self, text: &str, span: Span) {
        if text.contains(['"', '\\', '\n', '\r']) {
            self.mapped(&quoted(text), span, Kind::ATOM, Feature::None);
        } else {
            self.push("\"");
            self.mapped(text, span, Kind::VERBATIM, Feature::All);
            self.push("\"");
        }
    }

    fn piece(&mut self, piece: &Piece) {
        match piece {
            Piece::Text(text) => self.push(text),
            Piece::Source { text, span, kind, features } => {
                self.mapped(text, *span, *kind, *features);
            }
        }
    }

    /// The source range of generated text inside one copied segment.
    pub fn source_of(&self, start: u32, end: u32) -> Option<(Span, Feature)> {
        let index = self.segments.partition_point(|segment| segment.virtual_end < end);
        let segment = self.segments.get(index)?;
        if segment.kind != Kind::VERBATIM || segment.virtual_start > start {
            return None;
        }
        let to_source = |position: u32| segment.original_start + (position - segment.virtual_start);
        Some((Span { start: to_source(start), end: to_source(end) }, segment.features))
    }

    /// Leaves out the declarations at the start, one on each line up to `end`, that nothing uses: the checker looks at
    /// all of them after every edit, and some go through the types of the whole DOM.
    #[must_use]
    pub fn without_unused(mut self, end: usize) -> Code {
        let (declarations, code) = self.text.split_at(end);
        let mut used: FxHashSet<&str> = names(code).collect();
        let lines: Vec<&str> = declarations.split_inclusive('\n').collect();
        let mut is_kept = vec![false; lines.len()];
        // One that is kept can use others, before or after it.
        loop {
            let mut has_changed = false;
            for (line, is_kept) in lines.iter().zip(&mut is_kept) {
                if !*is_kept && names(line).next().is_none_or(|name| used.contains(name)) {
                    *is_kept = true;
                    has_changed = true;
                    used.extend(names(line));
                }
            }
            if !has_changed {
                break;
            }
        }
        let mut text = String::with_capacity(self.text.len());
        text.extend(
            lines.iter().zip(is_kept).filter(|(_, is_kept)| *is_kept).map(|(line, _)| *line),
        );
        let removed = (end - text.len()) as u32;
        text.push_str(code);
        self.text = text;
        for segment in &mut self.segments {
            segment.virtual_start -= removed;
            segment.virtual_end -= removed;
        }
        self
    }

    /// Applies edits that do not overlap. A copied segment around an edit is split.
    #[must_use]
    pub fn edited(self, mut edits: Vec<Edit>) -> Code {
        // Stable: insertions at one place stay in the order they were made.
        edits.sort_by_key(|edit| (edit.start, edit.end));
        let mut result = Code {
            text: String::with_capacity(self.text.len() + edits.len() * 16),
            segments: Vec::with_capacity(self.segments.len() + edits.len() * 2),
        };
        let mut segments = self.segments.iter().copied().peekable();
        let mut position = 0;
        // Copies unchanged text up to `end`, with its segments.
        let mut copy_until = |result: &mut Code, position: &mut u32, end: u32, skip: bool| {
            while let Some(segment) = segments.peek_mut() {
                if segment.virtual_start >= end && segment.virtual_end > end {
                    break;
                }
                if !skip && segment.virtual_start > *position {
                    result.push(&self.text[*position as usize..segment.virtual_start as usize]);
                }
                *position = (*position).max(segment.virtual_start);
                let stop = segment.virtual_end.min(end);
                let is_whole = stop == segment.virtual_end;
                if !skip {
                    let text = &self.text[segment.virtual_start as usize..stop as usize];
                    let length = stop - segment.virtual_start;
                    let original_end = if segment.kind == Kind::VERBATIM {
                        segment.original_start + length
                    } else {
                        segment.original_end
                    };
                    let span = Span { start: segment.original_start, end: original_end };
                    result.mapped(text, span, segment.kind, segment.features);
                }
                *position = stop;
                if is_whole {
                    segments.next();
                } else {
                    // Only copied text can be split; the rest of the segment is left for later.
                    segment.original_start += stop - segment.virtual_start;
                    segment.virtual_start = stop;
                    break;
                }
            }
            if *position < end {
                if !skip {
                    result.push(&self.text[*position as usize..end as usize]);
                }
                *position = end;
            }
        };
        for edit in &edits {
            if edit.start < position {
                debug_assert!(false, "overlapping edits at {}", edit.start);
                continue;
            }
            copy_until(&mut result, &mut position, edit.start, false);
            for piece in &edit.pieces {
                result.piece(piece);
            }
            copy_until(&mut result, &mut position, edit.end, true);
        }
        let end = self.text.len() as u32;
        copy_until(&mut result, &mut position, end, false);
        result
    }

    pub fn span_map(&self) -> P<SpanMap> {
        tsrs_spanmap::new(&self.segments)
    }
}
