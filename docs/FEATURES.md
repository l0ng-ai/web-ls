# What web-ls does and doesn't do

`web-ls` is the TypeScript language server of [tsrs](https://github.com/oxc-project/tsrs) with support for other web
languages. Keep this page current when a change adds a feature or closes or finds a gap.

## Stylesheets, markup and refactorings

Status: partial. CSS property and value completion also works in static HTML `style` attributes.

Stylesheets, the `<style>` elements of HTML and component files, and `style` attributes are checked for missing punctuation, names and conditions, and for unknown properties, units, colors, keywords, pseudo-classes and at-rules, with fixes for misspelled names and missing semicolons. HTML is checked for elements that are not closed and closing tags without an element. Text with template syntax such as `{{ }}` is not checked. Not checked: values of more than one word.

Paths in `url()`, `@import`, `@use`, `href` and `src` lead to their files, and follow them when a stylesheet, an image, a component or a directory is renamed ([tests](../crates/web_ls/tests/integration/paths_test.rs)). Classes, ids, mixins and variables of stylesheets are symbols of the workspace, and names in `querySelector()`, `classList` and `getElementById()` lead to their rules and elements.

`crates/web_cli` runs the language server with an extension (`tsrs_lsp::extension`); `tsrs --lsp` is unchanged. CSS, SCSS, Less and HTML class/id names: diagnostics, completion, hover, definition, references, rename, highlights, outline and folding, connected with JSX `className` values and CSS Modules imports. Tailwind CSS classes: completion and the CSS on hover, in markup, `className` and `@apply`, with the variables of the project's `@theme`; the names in a JavaScript configuration file are not read. The table of classes is made from Tailwind CSS 4 ([script](../tools/tailwind-data.mjs)). Stylesheets also complete properties, values, functions, units, selectors (elements, classes and ids of the workspace), `@media`, `@container` and `@supports` conditions, `sass:` modules and paths in `url()`, `@import` and `@use`. HTML: completion of elements, attributes, their values, ids, file paths, character references and a document skeleton. Hover and completion explain CSS and HTML names with the data of `@vscode/web-custom-data` ([script](../tools/web-data.mjs)). Folding, selection ranges, links to files, tag pairs (highlighted and edited together) and inserted closing tags and quotes work in HTML and component files ([tests](../crates/web_ls/tests/integration/typing_test.rs)). Colors in stylesheets and `<style>` blocks (hexadecimal, named, `rgb()`, `hsl()`) are shown and can be picked. TypeScript and JavaScript: extract to constant, function or method, inline variable, move to a new file with its imports (from a component, only what does not depend on its instance), remove a parameter with its arguments, delete unused declarations, conversions between equivalent forms, about 25 quick fixes, and the type-aware lint rules as diagnostics with their fixes (configured by `.oxlintrc.json`). Covered by [web_ls integration tests](../crates/web_ls/tests/integration); there is no upstream reference for these features. On a TypeScript project without stylesheets it uses 0.6% more instructions and 0.5% more memory than `tsrs --lsp` (a session of 25 files, medians of 20 runs). Whole-document formatting of standalone HTML, CSS, SCSS and Less respects the client's indentation settings and the file's line endings. The indented Sass syntax is not supported.

## Vue, Svelte and Astro components

Status: partial.

Svelte `$props()` recognizes `@type` annotations and string, number and boolean literal defaults. A binding without any type information can still be `any`.

`web-ls` translates `.vue`, `.svelte` and `.astro` files inside the process ([web_mapper](../crates/web_mapper/src/lib.rs)), without `contentMappers` or permission to run external code; a mapper the project configures for the extension is used instead. Templates are type-checked, and hover, completion, definition, references and rename work between templates and scripts. Vue: `<script setup>` (also generic) and the Options API. Svelte: runes, `export let`, stores, snippets and generic components, with the types of Svelte 5. Astro: templates with components of other frameworks. Templates complete elements, components (of the project and of the packages it depends on, with the import if they have none yet, or without one where a build tool or `GlobalComponents` registers them), directives, properties, events with modifiers, slots, Svelte blocks and the parts of a component file. Exports of a package are offered if the package depends on the framework and they can be a component by name and kind; their type is not checked ([tests](../crates/web_ls/tests/integration/library_test.rs)). Checked by tests ([Vue](../crates/web_ls/tests/integration/vue_test.rs), [Svelte](../crates/web_ls/tests/integration/svelte_test.rs), [Astro](../crates/web_ls/tests/integration/astro_test.rs)) and on open source projects: in a Vue component library of 1,299 files, `web-ls` and `vue-tsc` (with TypeScript 5.8) report the same problems except for 10 only `web-ls` has and 7 only `vue-tsc` has; in a Svelte library of 525 files it reports one, in a `.ts` file; in an Astro site only the ones that come from types the project had not generated. Not supported: diagnostics in Vue and Svelte components written in plain JavaScript, Pug templates, properties of components with the types of Svelte 4, and unused-variable hints for names in Vue's `<script setup>`.

Classes in static and dynamic attributes (`:class`, `class={}`, `class:list`, `[ngClass]`) belong to the rules of the file's styles and are renamed with them, the tags of an element are renamed together, a slot of Vue leads to its `<slot>` in the component, and the outline has the template and the styles ([tests](../crates/web_ls/tests/integration/template_test.rs)). Each `<script>` of an Astro template is a module with its types checked.

Astro components retain the type of `Astro.props` from a local `Props` declaration even before the framework types are installed; without one, the type comes from `getStaticPaths`. The modules and assets that Astro knows (`astro:content`, images, `import.meta.env`) have types before `astro sync` ran, and `Astro` leads to its declaration.

Projects of Vue 2 (2.6 and 2.7) work without a setting: filters, `slot-scope`, class components, `Vue.extend` and options in JavaScript, and JSX in plain scripts ([tests](../crates/web_ls/tests/integration/vue2_test.rs)). Not checked there: the properties and events of components, and global filters.

The properties of a Svelte component in JavaScript are those it takes from `$props()`. In pages and layouts of SvelteKit `data`, `form`, `params` and `children` have the types of the route. Components that a Vue application registers for all, such as `<RouterView>`, lead to their package.

## Angular templates

Status: partial.

`web-ls` translates templates ([mapper](../crates/web_mapper/src/angular.rs)): those in `@Component({ template })`, which are checked along with their file, and `name.html` files that the component in `name.ts` names in `templateUrl`. Expressions are checked against the class, with the pipes of `@angular/common` wherever an expression can have one (in parentheses, arrays, objects, arguments, either side of a condition and template strings; what they take and return with `strictTemplates`), `*ngIf`, `*ngFor`, the `@if`, `@for`, `@switch`, `@defer` and `@let` blocks, template variables and DOM events; inputs and outputs of components and directives, those of the project and of packages (inputs and `$event` with `strictTemplates` or the options for each, like Angular), and the project's pipes are checked, too; a pipe that the component does not import is reported if all of its imports are known. Completion, definition, references and rename work between template and class, definition and rename also for inputs and outputs. The references of a component, directive or pipe include the templates that use it, and those of packages lead to their class.

Templates and styles in the decorator have what template files and stylesheets have: completion and help for elements, attributes and blocks, closing tags, tag pairs, problems with the markup, and an outline, in which the blocks, `@let` and `#name` are, too. Completion offers the components and directives in the scope of the component, also through modules and from packages, with their inputs and outputs, the common directives of Angular and the control flow blocks; standalone components and directives that are not imported yet are added to the component's file and its `imports` ([tests](../crates/web_ls/tests/integration/library_test.rs)). Checked by [tests](../crates/web_ls/tests/integration/angular_test.rs) and on an open source application (Angular 21), whose templates have no false errors and where `ngc` reports the same five mistakes put in on purpose. Not supported: strings with escapes or substitutions, classes that are not exported, a template file with another name than its class file, checking the types of the pipes of packages, the inputs and outputs of the project's generic classes and of base classes, those of classes whose selector has more than an element or an attribute (`button[mat-button]`), inputs whose setter takes more than their getter returns (unless the package says so with `ngAcceptInputType_`) and the values of inputs without brackets, and importing what a module declares.

## Scripts in HTML

Status: partial.

The inline scripts of HTML files have the features of JavaScript files: hover, completion, definition, references, rename and problems ([scripts](../crates/web_ls/src/scripts.rs)). All scripts of a page are one file. Not supported: imports added by completion or a fix, scripts in the templates of Angular, and names from `<script src>`.

## TypeScript and JavaScript

Status: yes, in addition to what tsrs has.

Type hierarchy of classes and interfaces ([test](../crates/web_ls/tests/integration/hierarchy_test.rs)); `source.addMissingImports`; extract to type alias or interface, add the inferred return type, generate accessors, convert to optional chaining, and conversions between named, namespace and default imports and exports ([tests](../crates/web_ls/tests/integration/refactor_test.rs)). Not supported: `workspace/diagnostic`.

## Configuration files

Status: partial.

`package.json` and `tsconfig.json` (also `jsconfig.json` and `tsconfig.*.json`) complete and explain fields and options, also those inside of `exports`, `engines`, `publishConfig`, `watchOptions` and the like, and lead from dependencies, `extends`, `references` and paths to files ([tests](../crates/web_ls/tests/integration/config_test.rs)). Versions are those installed: nothing is read from the network. The VS Code extension leaves these files to VS Code, which has their schemas.

## TypeScript's libraries

Status: yes.

The libraries, such as `lib.dom.d.ts`, are inside the binary, and definitions in them have `bundled:///libs/…` URIs. Editors get their text with `workspace/textDocumentContent` (LSP 3.18), as the VS Code extension does; hover, definition, references and the outline work in them ([test](../crates/web_ls/tests/integration/embedded_library_test.rs)). For an editor without that request, set `TSRS_LIB_PATH` to a directory with the `lib.*.d.ts` files.

## Links to file-based routes

Status: yes.

In projects of Next.js (`app` and `pages`), Nuxt, SvelteKit and Astro, paths in `href`, `to` and `action` and in calls such as `router.push()`, `redirect()`, `navigateTo()` and `goto()` complete with the pages of the site and go to the page's file, dynamic and catch-all segments included ([routes](../crates/web_ls/src/routes.rs), [tests](../crates/web_ls/tests/integration/routes_test.rs)). Routes made in configuration or code are not known.

## How it is compared and tested

[`tools/compare.mjs`](../tools/compare.mjs) asks `web-ls` and the language servers made for Vue, Svelte, Astro, Angular, Tailwind CSS and TypeScript, and the services of VS Code for CSS, HTML and JSON (with [the schemas](../tools/compare/schemas) of `package.json` and `tsconfig.json`), about every name in the files of [a small project](../tools/compare/project/src), and for completion in [about 230 places](../tools/compare/cases.mjs). It fails if one of them answers something that `web-ls` lacks and that is not in [accepted.json](../tools/compare/accepted.json); [known.json](../tools/compare/known.json) has the reasons, and marks the gaps. [`tools/fuzz.mjs`](../tools/fuzz.mjs) edits the same files at random and compares the answers with those of a server that opens the result. [`tools/compare-projects.mjs`](../tools/compare-projects.mjs) compares the problems and definitions in [four open source applications](../tools/compare/projects.mjs) made with Vue, Svelte, Astro and Angular; [projects.json](../tools/compare/projects.json) has the differences that are accepted, with their reasons.
