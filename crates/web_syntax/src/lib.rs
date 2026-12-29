//! Error-tolerant parsing of stylesheets and markup.
//!
//! The parsers accept any text, because an editor sends text that is being typed. They keep offsets only, and report
//! the names a file defines and uses (`Fact`), which is all the workspace index stores.

pub mod css;
pub mod html;
mod line_index;
pub mod markup;

pub use line_index::{LineIndex, PositionEncoding};

/// A byte range.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Span {
        Span { start: start as u32, end: end as u32 }
    }

    pub fn text(self, source: &str) -> &str {
        source.get(self.start as usize..self.end as usize).unwrap_or_default()
    }

    pub fn is_empty(self) -> bool {
        self.start >= self.end
    }

    /// Whether a cursor at `offset` touches the range (its end counts).
    pub fn touches(self, offset: u32) -> bool {
        self.start <= offset && offset <= self.end
    }

    #[must_use]
    pub fn shifted(self, by: u32) -> Span {
        Span { start: self.start + by, end: self.end + by }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NameKind {
    Class,
    Id,
    /// `--name`
    CustomProperty,
    /// SCSS `$name`, Less `@name`; the name includes the sigil.
    Variable,
    /// SCSS `%name`; the name has no sigil.
    Placeholder,
    Mixin,
    Function,
    Keyframes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    Definition,
    Use,
}

/// One place where a file defines or uses a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    pub kind: NameKind,
    pub role: Role,
    pub span: Span,
    pub name: Box<str>,
    /// Whether `span` holds exactly `name`. SCSS `.a { &-b {} }` defines `a-b` without writing it, so it cannot be
    /// renamed in place.
    pub exact: bool,
    /// For a name looked up in one stylesheet (CSS Modules, `composes ... from`): the index of its specifier in the
    /// file's imports.
    pub import: Option<u32>,
}
