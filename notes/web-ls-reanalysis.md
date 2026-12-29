# web-ls: re-analysis after an edit

Target: under 5 ms from an edit of a stylesheet, template or component to its diagnostics.

Measured on an Apple M4 with `web-ls` at d100682: the median of 16 edits for each file, machine idle, the auto-import
index already built. Two rounds.

| files | median | files under 5 ms |
| --- | --- | --- |
| CSS (9) | 0.2 ms | 100% |
| Astro, astro-paper (32) | 1.4 / 2.4 ms | 100% |
| Angular templates, angular-realworld-example-app (11) | 2.9 / 2.8 ms | 100% |
| Vue, vitesse (10) | 3.5 / 3.8 ms | 90% / 60% |
| Svelte, bits-ui (61 of 229) | 4.1 / 4.1 ms | 95% |
| Vue, reka-ui (60 of 772) | 5.7 / 5.4 ms | 48% |

**The target is not met for the source of the reka-ui component library** (p90 11.4 / 11.7 ms, max 16 ms). In
`Label.vue`, 56M of the 74M instructions of an edit infer the type of the `Primitive` it imports, a `defineComponent`
call in the library's own source. A `.ts` file that uses it pays the same. An application gets such types from
declaration files. Going lower needs a checker that keeps inferred types from one edit to the next, which the Go
implementation does not do either.

## How to measure

- Edit once and wait for a few seconds first. The first edit starts building the auto-import index, each further edit
  cancels and restarts that, and the two compete for the cores: times double.
- Edit without pauses. After 30 ms or more without work the cores clock down, and the same work takes longer (reka-ui:
  30 to 50 ms after 200 ms). This is what a user sees, but says nothing about the code.
- To compare variants of generated code, save them as `.ts` files in the project and count instructions for each edit.

## What helped

- No undeclared names in generated code. The checker compares each to every global name to suggest a similar one, even
  if the problem is not shown: Angular templates went from 14 to 4 ms.
- Only the helper types that a component uses: 15M of 52M instructions in a small Svelte component.

## Measured and rejected (do not redo)

- The user-interactive quality of service class for the server's threads: no difference with any pause.
- No `ComponentPublicInstance` in the context of Vue templates that use no `$` name: p90 -8%, median unchanged, and
  `$attrs` and the like are no longer completed from a part of the name.
