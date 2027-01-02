# How web-ls uses tsrs

`vendor/tsrs` has the crates of [tsrs](https://github.com/oxc-project/tsrs) this server needs, without their tests, and
with patches. `vendor/tsrs/UPSTREAM` names the commit. The branch `tsrs-upstream` has the same files without the patches:
push it along with `main`, since updates start from it.

```sh
git diff tsrs-upstream:vendor/tsrs main:vendor/tsrs   # all patches
```

They add:

1. more public items in `tsrs_ls` and `tsrs_lsproto`
2. `tsrs_ls::importable`: a query of the auto-import index
3. `tsrs_lint::engine::lint_program_file`
4. `tsrs_contentmapper::BuiltinContentMappers`: mappers that run inside the process
5. `tsrs_lsp::extension`: the seam `web_ls` plugs into
6. code embedded in source files, and files they refer to without importing them: these are checked, but not emitted, and need
   not be in a list of the project; embedded code can have names for declarations of the file around it, exported or not
7. a successful end of `tsrs_lsp`'s server when `exit` follows `shutdown`
8. the text of the embedded libraries for the client (`workspace/textDocumentContent`)
9. the requests of the type hierarchy, and formatting, answered by the extension
10. `LanguageService::add_missing_imports`; a default export that a file uses under two names is imported under the first
11. unfinished code does not stop a request: tokens (`tsrs_astnav`, the token cache of `tsrs_ast`), and an import that is
   added to a file with only a comment
12. moving a file: an import that a mapper generated does not cost the file its other edits
13. the parameter that a `@param` names, if the function is the value of a variable or property
14. auto-imports of `export { a as b }`, where the file has another `b`, and in JavaScript of what a file exports both by
   name and as the default
15. `tsrs_project`: a configuration that does not set `strict` gets `false` if a version of TypeScript before 6 is installed
16. an end of `tsrs_lsp`'s server within seconds of the end of its input, a signal or `exit`, also if work goes on that does
   not look at its context
17. `baseUrl`, which TypeScript 7 removed, still takes part in resolving modules, as `paths`; with it and
   `moduleResolution: node`, an import also finds what the `exports` of a package do not list; its error 5102 stays
18. renaming: the extension can refuse a rename, preparing one tries it, names that only a mapper wrote are refused, and
    so is what the check of the first project refuses; a value such as `"small"` is renamed in the project, not in libraries
19. `LanguageService::declare_members`, which declares members in a class and imports their types, and
   `Checker::get_base_constructors`; a setter with a pattern as its parameter can be declared
20. going to implementations: the searches of one request share what they have in common
21. the errors of a file stay what its check found, as in TypeScript's program, so the diagnostics checker can also answer
    questions about types, and the fixes of a whole file take their errors from it: a checker that answered other requests
    can have errors that the editor does not show
22. the text of files that only closed projects had is released 30 seconds after the last change
23. after that, the threads return the memory that was freed to the system

## Change a patch

Each change makes updates harder, so prefer one in `crates/`. The patches know nothing about a framework: that belongs in
`web_mapper`. Commit changes to `vendor/tsrs` separately from others.

After a larger one, run tsrs's own tests in a checkout of it. `vendor/tsrs-tests.patch` has what the patches change in
those tests; update it if they need more.

```sh
cd ../tsrs && git worktree add --detach ../tsrs-test <commit in UPSTREAM> && cd ../tsrs-test
git -C ../web-ls diff --binary tsrs-upstream:vendor/tsrs main:vendor/tsrs | git apply
git apply ../web-ls/vendor/tsrs-tests.patch
cargo test -p tsrs_lsp -p tsrs_ls -p tsrs_project -p tsrs_compiler   # and the others that changed
```

## Update tsrs

```sh
git -C ../tsrs fetch origin
node tools/vendor-tsrs.mjs ../tsrs <commit>   # commits the new version to tsrs-upstream
git merge tsrs-upstream
cargo test
```

Conflicts are only where a patch and tsrs changed the same lines. Never commit anything else to `tsrs-upstream`, and do
not squash or rebase its merges: the next update would conflict everywhere.

Also compare `rust-toolchain.toml`, `mimalloc-safe` in `Cargo.toml` and `NOTICE` with the ones in `vendor/tsrs`, and
`crates/web_ls/tests/integration/lsptestutil.rs` with the file of the same name in `crates/tsrs_lsp`, which it is a copy
of.
