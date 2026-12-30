# Notes for coding agents

- `docs/TSRS.md` explains the dependency on the tsrs fork. Prefer a change here to one in the fork.
- Do not update `README.md` unless the user asks. Keep `docs/FEATURES.md` current in the change that alters a feature.
- Do not add unit tests: no `#[test]` or `#[cfg(test)]` in `src`. Add a module under a crate's `tests/integration/`.
  Keep `test = false` on every `[lib]` and `[[bin]]`.
- Before a change lands, run `cargo fmt --all --check`, `cargo clippy --all-targets --config 'build.warnings="deny"'` and
  `cargo test`. If flagged code is intended, use `#[expect(clippy::<lint>, reason = "...")]` on the smallest item.
- Before a performance change, read the notes (`notes/`), including what was rejected. Bring numbers.
- Write scripts in JavaScript.
- When you run web-ls on private code, say only that it was run on a large private project.
