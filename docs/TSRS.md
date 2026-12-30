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
6. code embedded in source files, and files they refer to without importing them
7. a successful end of `tsrs_lsp`'s server when `exit` follows `shutdown`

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
