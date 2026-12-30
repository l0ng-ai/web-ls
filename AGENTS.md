# Notes for coding agents

- `docs/TSRS.md` explains `vendor/tsrs`. Prefer a change in `crates/` to one there, and commit those separately.
- Never commit to the branch `tsrs-upstream` by hand; `tools/vendor-tsrs.mjs` does.
- Do not update `README.md` unless the user asks. Keep `docs/FEATURES.md` current in the change that alters a feature.
- Do not add unit tests: no `#[test]` or `#[cfg(test)]` in `src`. Add a module under a crate's `tests/integration/`.
  Keep `test = false` on every `[lib]` and `[[bin]]`.
- Before a change lands, run `cargo fmt --check` (not `--all`, which fails on `vendor`), `cargo clippy --all-targets --config 'build.warnings="deny"'` and
  `cargo test`. If flagged code is intended, use `#[expect(clippy::<lint>, reason = "...")]` on the smallest item.
- Before a performance change, read the notes (`notes/`), including what was rejected. Bring numbers.
- Write scripts in JavaScript.
- When you run web-ls on private code, say only that it was run on a large private project.
