mod angular_test;
mod astro_test;
mod formatting_test;
mod harness;
mod library_test;
#[expect(dead_code, reason = "a copy of the client in tsrs_lsp's tests, which use all of it")]
mod lsptestutil;
mod markup_test;
mod quick_fix_test;
mod refactor_test;
mod routes_test;
mod shutdown_test;
mod style_test;
mod svelte_test;
mod tailwind_test;
mod typing_test;
mod vue_test;
