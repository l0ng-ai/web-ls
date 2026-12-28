//! Translates component files to TypeScript, for the language server to run on.
//!
//! These are content mappers (`tsrs_contentmapper`) that work inside the process: no process to start and no text to
//! send. A project that configures a mapper for a file extension gets that one instead.

mod code;
mod expression;
mod scope;
pub mod vue;

use std::sync::Arc;

use tsrs_ast::{MappedDiagnosticDirective, MappedDiagnosticDirectivePolicy};
use tsrs_contentmapper::{
    Definition, Error, Host, Manifest, Mapper, OptionDiagnostic, Project, ProjectSpec, Request,
    Timings, TransformResultFiles,
};
use tsrs_core::{Locale, TextRange};

pub use code::{Code, Span};

const VUE: &str = "vue (built in)";

/// The mappers this crate has.
pub fn mappers() -> Vec<Mapper> {
    vec![Mapper {
        definition: Definition { extensions: vec![".vue".to_string()], ..Default::default() },
        manifest: Manifest {
            name: VUE.to_string(),
            // Part of the key translated files are kept under.
            version: env!("CARGO_PKG_VERSION").to_string(),
            ..Default::default()
        },
        ..Default::default()
    }]
}

/// Whether the mapper is one of this crate's.
pub fn is_builtin(mapper: &Mapper) -> bool {
    mapper.manifest.name == VUE && mapper.definition.package.is_empty()
}

fn transform(request: Request<'_>) -> TransformResultFiles {
    let output = vue::generate(request.file_name, request.content);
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
    } else {
        diagnostic_directives.push(ignore(0, end));
    }
    TransformResultFiles {
        mappings: Some(output.code.span_map()),
        text: output.code.text,
        virtual_extension: output.extension.to_string(),
        diagnostic_directives,
        ..Default::default()
    }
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
