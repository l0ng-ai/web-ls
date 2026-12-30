# web-ls

One language server for TypeScript, JavaScript, stylesheets, HTML, and Vue, Svelte, Astro and Angular templates. It is
built on [tsrs](https://github.com/oxc-project/tsrs), a Rust port of the TypeScript 7 compiler and language server.

[What it does and doesn't do](docs/FEATURES.md) · [How it uses tsrs](docs/TSRS.md)

## Build

```sh
cargo build --release -p web_cli   # target/release/web-ls
node tools/vsix.mjs                # target/web-ls-<platform>-<version>.vsix
```

## Use

Start it as `web-ls --stdio` for scripts, `vue`, `svelte`, `astro`, `html`, `css`, `scss` and `less`.

For VS Code, install the `.vsix` (Extensions view, "Install from VSIX…"); `web-ls.path` names another binary. Disable
the built-in extensions for the same languages ("TypeScript and JavaScript Language Features", "CSS Language Features",
"HTML Language Features"; search for `@builtin`) and any others, or both answer.

The extension highlights `.vue`, `.svelte` and `.astro` files, and asks the server for closing tags and quotes while the
user types (`web-ls.autoInsert`); other editors can send `textDocument/_vs_onAutoInsert` after `>`, `/` or `=` for the
same. The server has no abbreviations such as `ul>li*3`: VS Code's Emmet has them, and the extension turns it on for
component files.

## Crates

| Crate | |
| --- | --- |
| `web_cli` | the `web-ls` binary |
| `web_ls` | language features; implements `tsrs_lsp::extension::Extension` |
| `web_mapper` | translates components and templates to TypeScript |
| `web_index` | the names files share |
| `web_refactor` | refactorings and quick fixes |
| `web_syntax` | parses stylesheets and markup |

## License

Apache-2.0. See [NOTICE](NOTICE) for the software it includes.
