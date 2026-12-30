# How web-ls uses tsrs

The `tsrs_*` crates are git dependencies on the branch `web-ls-patches` of a fork, pinned by `rev` in `Cargo.toml`. The
branch is a commit of `oxc-project/tsrs` with one commit for each patch:

1. more public items in `tsrs_ls` and `tsrs_lsproto`
2. `tsrs_ls::importable`: a query of the auto-import index
3. `tsrs_lint::engine::lint_program_file`
4. `tsrs_contentmapper::BuiltinContentMappers`: mappers that run inside the process
5. `tsrs_lsp::extension`: the seam `web_ls` plugs into
6. code embedded in source files, and files they refer to without importing them

The patches know nothing about a framework: that belongs in `web_mapper`. Do not mix in tsrs crates from crates.io, whose
types are different ones to the compiler.

## Change a patch

Commit to `web-ls-patches` in the fork, as a fixup of the patch it belongs to, and push. Then:

```sh
node tools/tsrs-rev.mjs <full commit hash>
cargo test
```

To try a change before pushing it, point cargo at a checkout, and do not commit the `Cargo.lock` this makes. List every
`tsrs_*` crate of `Cargo.toml` in `patch.toml`:

```toml
[patch."https://github.com/l0ng-ai/tsrs"]
tsrs_core = { path = "../tsrs/crates/tsrs_core" }
```

```sh
cargo --config patch.toml test
```

## Move to a newer tsrs

```sh
git fetch upstream
git rebase --onto <new upstream commit> <old upstream commit> web-ls-patches
```

Run tsrs's tests, push, and change the `rev` as above. Also compare `rust-toolchain.toml`, `mimalloc-safe` in
`Cargo.toml` and `NOTICE` with tsrs's, and `crates/web_ls/tests/integration/lsptestutil.rs` with the file of the same name
in `crates/tsrs_lsp`, which it is a copy of. Keep commits a released `rev` names reachable: tag them before a rebase.
