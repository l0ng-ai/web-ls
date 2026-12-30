mod angular_test;
mod astro_test;
mod harness;
mod library_test;
#[path = "../../../tsrs_lsp/tests/integration/lsptestutil.rs"]
#[expect(dead_code, reason = "shared with tsrs_lsp's tests, which use all of it")]
mod lsptestutil;
mod markup_test;
mod quick_fix_test;
mod refactor_test;
mod routes_test;
mod style_test;
mod svelte_test;
mod tailwind_test;
mod typing_test;
mod vue_test;
