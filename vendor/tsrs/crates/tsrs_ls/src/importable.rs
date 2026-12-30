//! The exports a file can import, for documents whose completion is not TypeScript's (tsrs-only, no Go counterpart).

use tsrs_core::context::Context;
use tsrs_lsproto as lsproto;

use crate::LanguageService;
use crate::autoimport::{Export, QueryKind};

/// An export with the import declaration that makes it available.
pub struct Importable {
    pub name: String,
    pub module_specifier: String,
    /// Whether it is the default export of the module.
    pub is_default: bool,
}

impl LanguageService {
    /// The exports that match one of the queries, the closest matches first, and whether there are more than `limit`.
    /// With `is_exact` a query is a name, otherwise the letters of one in their order.
    ///
    /// Fails like completion does while the exports are not indexed; the server then indexes them and asks again.
    pub fn importable_exports(
        &self,
        ctx: &Context,
        uri: &lsproto::DocumentUri,
        queries: &[&str],
        is_exact: bool,
        limit: usize,
        is_wanted: &dyn Fn(&Export) -> bool,
    ) -> Result<(Vec<Importable>, bool), lsproto::Error> {
        let (program, file) = self.get_program_and_file(uri);
        let mut checker = program.get_type_checker_for_file(ctx, file);
        let view = self.get_prepared_auto_import_view(file, &mut checker)?;
        let kind = if is_exact { QueryKind::ExactMatch } else { QueryKind::WordPrefix };
        let mut found = Vec::new();
        for query in queries {
            let mut exports = view.search(query, kind);
            exports.retain(|export| is_wanted(export));
            if !is_exact {
                let query = query.to_lowercase();
                exports.sort_by_cached_key(|export| {
                    let name = export.name().to_lowercase();
                    (!name.starts_with(&query), !name.contains(&query), name)
                });
            }
            found.extend(exports);
        }
        let is_cut = found.len() > limit;
        found.truncate(limit);
        let importable = view
            .get_fixes_of(found, None, false, false)
            .into_iter()
            .filter(|found| {
                let kind = found.fix.import_kind;
                kind == lsproto::ImportKind::NAMED || kind == lsproto::ImportKind::DEFAULT
            })
            .map(|found| Importable {
                name: found.fix.name.clone(),
                module_specifier: found.fix.module_specifier.clone(),
                is_default: found.fix.import_kind == lsproto::ImportKind::DEFAULT,
            })
            .collect();
        Ok((importable, is_cut))
    }
}
