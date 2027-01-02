//! Translates component files to TypeScript, for the language server to run on.
//!
//! These are content mappers (`tsrs_contentmapper`) that work inside the process: no process to start and no text to
//! send. A project that configures a mapper for a file extension gets that one instead.

mod angular;
mod angular_instances;
pub mod angular_names;
mod angular_types;
mod astro;
pub mod binding;
mod code;
mod expression;
mod scope;
mod svelte;
mod vue;

use std::sync::Arc;

use tsrs_ast::{
    MappedDiagnosticDirective, MappedDiagnosticDirectivePolicy, SourceFile, SourceFileParseOptions,
    unregister_source_text,
};
use tsrs_contentmapper::BUILTIN_MAPPER_PREFIX;
use tsrs_contentmapper::{
    Definition, Error, Host, Manifest, MappedResult, Mapper, OptionDiagnostic, Project,
    ProjectSpec, Request, Timings, TransformResultFiles,
};
use tsrs_core::arena::Region;
use tsrs_core::{Locale, P, ScriptKind, TextRange, tspath};
use tsrs_spanmap::{Feature, Kind};

pub use angular::{
    inline_templates, is_before_pipe_name, is_of_context, is_pipe, pipe_names, uses_of_context,
};
use code::Piece;
pub use code::{Code, Span};
pub use expression::{camelize, capitalize};
pub use vue::events::{Events, Outside, events};
pub use vue::is_native;

/// A translated component.
pub struct Output {
    pub code: Code,
    pub extension: &'static str,
    /// Whether the component is written in TypeScript, so that its types are checked.
    pub is_checked: bool,
    /// Scripts in the markup that are modules of their own.
    pub scripts: Vec<Output>,
}

/// A component language, by its file extension.
struct Language {
    extension: &'static str,
    generate: fn(&str, &str) -> Output,
}

const LANGUAGES: [Language; 4] = [
    Language { extension: ".vue", generate: vue::generate },
    Language { extension: ".svelte", generate: svelte::generate },
    Language { extension: ".astro", generate: astro::generate },
    Language { extension: ".html", generate: angular::generate },
];

/// The mappers this crate has.
pub fn mappers() -> Vec<Mapper> {
    LANGUAGES
        .iter()
        .map(|language| Mapper {
            definition: Definition {
                extensions: vec![language.extension.to_string()],
                // HTML is Angular's only where a component says so.
                referenced_only: language.extension == ".html",
                ..Default::default()
            },
            manifest: Manifest {
                name: format!("{BUILTIN_MAPPER_PREFIX}web-ls{}", language.extension),
                // Part of the key translated files are kept under.
                version: env!("CARGO_PKG_VERSION").to_string(),
                ..Default::default()
            },
            ..Default::default()
        })
        .collect()
}

/// Translates a component; None if the file is not one.
pub fn generate(file_name: &str, source: &str) -> Option<Output> {
    let language = LANGUAGES.iter().find(|language| file_name.ends_with(language.extension))?;
    Some((language.generate)(file_name, source))
}

/// The name of the component's variable: going to an imported component goes there, which is its file.
fn export_name() -> Piece {
    Piece::Source {
        text: "__VLS_export".to_string(),
        span: Span { start: 0, end: 0 },
        kind: Kind::ATOM,
        features: Feature::Definition | Feature::TypeDefinition,
    }
}

/// Exports the component. As an expression, because the references of an exported name are only those of the file that
/// was asked about. Going to an imported component goes here, too.
fn export() -> Piece {
    Piece::Source {
        text: "export default null! as typeof __VLS_export;".to_string(),
        span: Span { start: 0, end: 0 },
        kind: Kind::ATOM,
        features: Feature::Definition | Feature::TypeDefinition,
    }
}

/// Exports the component and the type of its instances.
fn export_with_type() -> Piece {
    Piece::Source {
        text: "type __VLS_export = InstanceType<__VLS_Component>;\nexport default __VLS_export;"
            .to_string(),
        span: Span { start: 0, end: 0 },
        kind: Kind::ATOM,
        features: Feature::Definition | Feature::TypeDefinition,
    }
}

/// Parses generated text for as long as `action` runs, whose result must not refer to the tree.
pub fn with_syntax_tree<T>(
    file_name: &str,
    text: &str,
    extension: &str,
    kind: ScriptKind,
    action: impl FnOnce(P<SourceFile>) -> T,
) -> T {
    let region = Region::new(text.len() * 8);
    let result = {
        let _scope = region.enter();
        let file_name = format!("{file_name}{extension}");
        let options = SourceFileParseOptions {
            path: tspath::to_path(&file_name, "/", true),
            file_name,
            ..Default::default()
        };
        let file = tsrs_parser::parse_source_file(options, text, kind);
        let text_index = file.text_index.get();
        region.on_free(Box::new(move || unregister_source_text(text_index)));
        action(file)
    };
    drop(region);
    result
}

fn transform(request: Request<'_>) -> TransformResultFiles {
    let Some(output) = generate(request.file_name, request.content) else {
        return TransformResultFiles {
            mappings: Some(Code::default().span_map()),
            ..Default::default()
        };
    };
    TransformResultFiles {
        mappings: Some(output.code.span_map()),
        diagnostic_directives: diagnostic_directives(&output),
        text: output.code.text,
        virtual_extension: output.extension.to_string(),
        supplemental: output.scripts.into_iter().map(mapped).collect(),
        ..Default::default()
    }
}

/// Names the templates that the Angular components in a script refer to, and `x.html` for `x.ts` if it is mentioned: the
/// `templateUrl` can be more than a string.
pub fn referenced(file: P<SourceFile>) -> Vec<String> {
    if !file.imports().iter().any(|import| import.text() == "@angular/core")
        || !file.text().contains("templateUrl")
    {
        return Vec::new();
    }
    let Some(stem) = file.file_name().strip_suffix(".ts") else {
        return Vec::new();
    };
    let mut templates = angular_types::templates(file);
    let usual = format!("{stem}.html");
    if !templates.contains(&usual) && file.text().contains(&tspath::get_base_file_name(&usual)) {
        templates.push(usual);
    }
    templates
}

/// The templates that the components in the text of a script have in the program, whatever they are called.
pub fn templates(path: &str, text: &str) -> Vec<String> {
    path.strip_suffix(".ts").map_or_else(Vec::new, |stem| {
        with_syntax_tree(stem, text, ".ts", ScriptKind::TS, referenced)
    })
}

/// The classes of a script with the names that Angular's templates use.
pub fn angular_classes(path: &str, text: &str) -> Vec<angular_names::Class> {
    path.strip_suffix(".ts").map_or_else(Vec::new, |stem| {
        with_syntax_tree(stem, text, ".ts", ScriptKind::TS, angular_names::classes)
    })
}

/// Where a script has a member of the instances of its own classes (`angular_instances::uses`).
pub fn angular_uses(
    path: &str,
    text: &str,
    classes: &[&str],
    is_found: &dyn Fn(&str) -> Option<bool>,
    name: &str,
) -> Result<Vec<usize>, usize> {
    path.strip_suffix(".ts").map_or(Ok(Vec::new()), |stem| {
        with_syntax_tree(stem, text, ".ts", ScriptKind::TS, |file| {
            angular_instances::uses(file, classes, is_found, name)
        })
    })
}

/// Translates the templates in the file's Angular components.
pub fn embedded(file: P<SourceFile>) -> Vec<MappedResult> {
    let templates = angular::inline(file).into_iter();
    let templates =
        templates.map(|(output, declarations)| MappedResult { declarations, ..mapped(output) });
    angular_types::declarations(file).map(mapped).into_iter().chain(templates).collect()
}

fn mapped(output: Output) -> MappedResult {
    MappedResult {
        mappings: Some(output.code.span_map()),
        diagnostic_directives: diagnostic_directives(&output),
        text: output.code.text,
        virtual_extension: output.extension.to_string(),
        declarations: Vec::new(),
    }
}

fn diagnostic_directives(output: &Output) -> Vec<MappedDiagnosticDirective> {
    let ignore = |start: u32, end: u32| MappedDiagnosticDirective {
        original_range: TextRange::new(0, 0),
        virtual_range: TextRange::new(start, end),
        policy: MappedDiagnosticDirectivePolicy::Ignore,
        ..Default::default()
    };
    let end = output.code.len();
    let mut diagnostic_directives = Vec::new();
    if output.is_checked {
        // What this crate wrote is not the user's to fix.
        let mut position = 0;
        for segment in &output.code.segments {
            // A problem with the user's expression can start at what precedes it here.
            let gap = &output.code.text[position as usize..segment.virtual_start as usize];
            let gap = gap.strip_suffix('(').unwrap_or(gap);
            if !gap.is_empty() {
                diagnostic_directives.push(ignore(position, position + gap.len() as u32));
            }
            position = segment.virtual_end;
        }
        diagnostic_directives.push(ignore(position, end));
        let mut position = 0;
        while let Some(start) = output.code.text[position..].find(angular::UNCHECKED.0) {
            let start = position + start;
            let length = output.code.text[start..].find(angular::UNCHECKED.1);
            position = length.map_or(output.code.text.len(), |length| start + length);
            diagnostic_directives.push(ignore(start as u32, position as u32));
        }
    } else {
        diagnostic_directives.push(ignore(0, end));
    }
    diagnostic_directives
}

/// Runs this crate's mappers.
#[derive(Default)]
pub struct BuiltinHost;

struct BuiltinProject {
    mappers: Vec<&'static Mapper>,
}

fn identity(mapper: &Mapper) -> String {
    format!("{:032x}", mapper.transform_identity(None))
}

impl Host for BuiltinHost {
    fn timings(&self) -> Timings {
        Timings::default()
    }

    fn project(&self, spec: ProjectSpec) -> Option<Arc<dyn Project>> {
        Some(Arc::new(BuiltinProject { mappers: spec.mappers }))
    }

    fn acquire(&self, _mappers: &[&Mapper]) -> Box<dyn Fn() + Send + Sync> {
        Box::new(|| {})
    }

    fn set_locale(&self, _locale: Locale) {}

    fn transform(
        &self,
        _mapper: &'static Mapper,
        request: Request<'_>,
    ) -> Result<TransformResultFiles, Error> {
        Ok(transform(request))
    }

    fn close(&self) -> Result<(), Error> {
        Ok(())
    }
}

impl Project for BuiltinProject {
    fn refresh(&self) -> Result<(), Error> {
        Ok(())
    }

    fn identities(&self) -> Result<Vec<String>, Error> {
        Ok(self.mappers.iter().map(|mapper| identity(mapper)).collect())
    }

    fn identity(&self, mapper: &Mapper) -> Result<String, Error> {
        Ok(identity(mapper))
    }

    fn watched_files(&self) -> Result<Vec<String>, Error> {
        Ok(Vec::new())
    }

    fn diagnostics(&self) -> Vec<OptionDiagnostic> {
        Vec::new()
    }

    fn transform(
        &self,
        _mapper: &Mapper,
        request: Request<'_>,
    ) -> Result<TransformResultFiles, Error> {
        Ok(transform(request))
    }

    fn close(&self) -> Result<(), Error> {
        Ok(())
    }
}
