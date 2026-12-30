// tsrs-only: content mappers that run inside the process, for a server built with support for other languages
// (tsrs_lsp extension.rs). They need no permission to run external code. A project's own mapper for a file extension
// takes the place of the built-in one.

use std::fmt;
use std::sync::Arc;

use tsrs_ast::SourceFile;
use tsrs_core::{Locale, P};
use tsrs_tsoptions::Mapper;

use crate::{
    Error, Host, MappedResult, OptionDiagnostic, Project, ProjectSpec, Request, Timings,
    TransformResultFiles,
};

#[derive(Clone)]
pub struct BuiltinContentMappers {
    pub mappers: Vec<Mapper>,
    pub host: Arc<dyn Host>,
    /// Finds code in another language inside an ordinary source file, such as a template in a string, and translates
    /// it to files that are checked along with that file. The file itself stays as it is.
    pub embedded: Option<fn(P<SourceFile>) -> Vec<MappedResult>>,
    /// Names the files an ordinary source file refers to without importing them, such as a template. Those with a
    /// `referenced_only` mapper join its program if they exist.
    pub referenced: Option<fn(P<SourceFile>) -> Vec<String>>,
}

impl fmt::Debug for BuiltinContentMappers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BuiltinContentMappers")
            .field("mappers", &self.mappers)
            .finish_non_exhaustive()
    }
}

impl BuiltinContentMappers {
    fn has(&self, mapper: &Mapper) -> bool {
        self.mappers.iter().any(|own| own.manifest == mapper.manifest)
    }
}

/// A host for built-in mappers and, if external code may run, for the projects' own.
pub struct CombinedHost {
    pub builtin: BuiltinContentMappers,
    pub external: Option<Arc<dyn Host>>,
}

struct CombinedProject {
    owner: BuiltinContentMappers,
    mappers: Vec<&'static Mapper>,
    builtin: Arc<dyn Project>,
    external: Option<Arc<dyn Project>>,
}

impl Host for CombinedHost {
    fn timings(&self) -> Timings {
        self.external.as_ref().map_or_else(Timings::default, |host| host.timings())
    }

    fn project(&self, spec: ProjectSpec) -> Option<Arc<dyn Project>> {
        let (own, others): (Vec<_>, Vec<_>) =
            spec.mappers.iter().copied().partition(|mapper| self.builtin.has(mapper));
        let external = match &self.external {
            Some(host) if !others.is_empty() => {
                Some(host.project(ProjectSpec { mappers: others, ..spec.clone() })?)
            }
            _ => None,
        };
        let mappers = spec.mappers.clone();
        let builtin = self.builtin.host.project(ProjectSpec { mappers: own, ..spec })?;
        Some(Arc::new(CombinedProject { owner: self.builtin.clone(), mappers, builtin, external }))
    }

    fn acquire(&self, mappers: &[&Mapper]) -> Box<dyn Fn() + Send + Sync> {
        let others: Vec<&Mapper> =
            mappers.iter().copied().filter(|mapper| !self.builtin.has(mapper)).collect();
        match &self.external {
            Some(host) if !others.is_empty() => host.acquire(&others),
            _ => Box::new(|| {}),
        }
    }

    fn set_locale(&self, locale: Locale) {
        if let Some(host) = &self.external {
            host.set_locale(locale);
        }
    }

    fn transform(
        &self,
        mapper: &'static Mapper,
        request: Request<'_>,
    ) -> Result<TransformResultFiles, Error> {
        if self.builtin.has(mapper) {
            return self.builtin.host.transform(mapper, request);
        }
        self.external.as_ref().ok_or(Error::ProjectUnavailable)?.transform(mapper, request)
    }

    fn close(&self) -> Result<(), Error> {
        self.external.as_ref().map_or(Ok(()), |host| host.close())
    }
}

impl CombinedProject {
    fn project_of(&self, mapper: &Mapper) -> Result<&dyn Project, Error> {
        if self.owner.has(mapper) {
            return Ok(&*self.builtin);
        }
        self.external.as_deref().ok_or(Error::ProjectUnavailable)
    }
}

impl Project for CombinedProject {
    fn refresh(&self) -> Result<(), Error> {
        self.external.as_ref().map_or(Ok(()), |project| project.refresh())
    }

    fn identities(&self) -> Result<Vec<String>, Error> {
        // A mapper that may not run is identified by its configuration.
        self.mappers
            .iter()
            .map(|mapper| match self.project_of(mapper) {
                Ok(project) => project.identity(mapper),
                Err(_) => Ok(format!("{:032x}", mapper.transform_identity(None))),
            })
            .collect()
    }

    fn identity(&self, mapper: &Mapper) -> Result<String, Error> {
        self.project_of(mapper)?.identity(mapper)
    }

    fn watched_files(&self) -> Result<Vec<String>, Error> {
        self.external.as_ref().map_or_else(|| Ok(Vec::new()), |project| project.watched_files())
    }

    fn diagnostics(&self) -> Vec<OptionDiagnostic> {
        self.external.as_ref().map_or_else(Vec::new, |project| project.diagnostics())
    }

    fn transform(
        &self,
        mapper: &Mapper,
        request: Request<'_>,
    ) -> Result<TransformResultFiles, Error> {
        self.project_of(mapper)?.transform(mapper, request)
    }

    fn close(&self) -> Result<(), Error> {
        self.external.as_ref().map_or(Ok(()), |project| project.close())
    }
}
