//! What the template languages of the frameworks add to HTML.

use web_syntax::markup::Language;

/// Something to write, the snippet for it, and what it means.
pub struct Word {
    pub name: &'static str,
    pub snippet: &'static str,
    description: &'static str,
}

const fn word(name: &'static str, snippet: &'static str, description: &'static str) -> Word {
    Word { name, snippet, description }
}

const VUE_DIRECTIVES: &[Word] = &[
    word("v-if", "v-if=\"$0\"", "Renders the element only while the expression is truthy."),
    word("v-else-if", "v-else-if=\"$0\"", "The next condition of a chain that starts with `v-if`."),
    word("v-else", "v-else", "Renders the element when the conditions before it do not hold."),
    word(
        "v-for",
        "v-for=\"${1:item} in ${2:items}\" :key=\"${3:$1}\"",
        "Renders the element once for each item. `key` identifies the items.",
    ),
    word(
        "v-show",
        "v-show=\"$0\"",
        "Hides the element with `display: none` while the expression is falsy.",
    ),
    word("v-model", "v-model=\"$0\"", "Binds the value of a form control or component both ways."),
    word(
        "v-bind",
        "v-bind:$1=\"$0\"",
        "Binds an attribute or property to an expression. Short: `:name`.",
    ),
    word("v-on", "v-on:$1=\"$0\"", "Listens to an event. Short: `@name`."),
    word("v-slot", "v-slot:$1=\"$0\"", "Fills a slot of the component. Short: `#name`."),
    word("v-html", "v-html=\"$0\"", "Sets `innerHTML`. Only for content that is trusted."),
    word("v-text", "v-text=\"$0\"", "Sets the text content."),
    word("v-pre", "v-pre", "Leaves the element and its children uncompiled."),
    word("v-once", "v-once", "Renders the element once and never updates it."),
    word("v-memo", "v-memo=\"[$0]\"", "Updates the element only when one of the values changes."),
    word("v-cloak", "v-cloak", "Stays on the element until it is compiled."),
];

const VUE_ATTRIBUTES: &[Word] = &[
    word(":key", ":key=\"$0\"", "Identifies the element among its siblings."),
    word("ref", "ref=\"$0\"", "Registers a reference to the element or component."),
    word(":ref", ":ref=\"$0\"", "Registers a reference to the element or component."),
];

const SVELTE_DIRECTIVES: &[Word] = &[
    word("bind:value", "bind:value={$0}", "Binds the value both ways."),
    word("bind:checked", "bind:checked={$0}", "Binds whether the control is checked."),
    word("bind:group", "bind:group={$0}", "Binds a group of radio buttons or checkboxes."),
    word("bind:files", "bind:files={$0}", "Binds the chosen files."),
    word("bind:open", "bind:open={$0}", "Binds whether `<details>` or `<dialog>` is open."),
    word("bind:this", "bind:this={$0}", "Gets a reference to the element or component."),
    word("bind:clientWidth", "bind:clientWidth={$0}", "Reads the width of the element."),
    word("bind:clientHeight", "bind:clientHeight={$0}", "Reads the height of the element."),
    word("bind:innerHTML", "bind:innerHTML={$0}", "Binds the content of an editable element."),
    word("bind:textContent", "bind:textContent={$0}", "Binds the text of an editable element."),
    word("class:", "class:$1={$0}", "Adds the class while the expression is truthy."),
    word("style:", "style:$1={$0}", "Sets a property of the element's style."),
    word("use:", "use:$0", "Runs an action with the element when it is created."),
    word("transition:", "transition:$0", "Animates the element when it enters and leaves."),
    word("in:", "in:$0", "Animates the element when it enters."),
    word("out:", "out:$0", "Animates the element when it leaves."),
    word("animate:", "animate:$0", "Animates the element when the list it is in is reordered."),
    word("{@attach}", "{@attach $0}", "Runs a function with the element when it is created."),
];

const ASTRO_DIRECTIVES: &[Word] = &[
    word(
        "class:list",
        "class:list={[$0]}",
        "Builds the class attribute from strings, objects and arrays.",
    ),
    word("set:html", "set:html={$0}", "Sets the HTML inside of the element. It is not escaped."),
    word("set:text", "set:text={$0}", "Sets the text inside of the element."),
];

const ASTRO_CLIENT: &[Word] = &[
    word("client:load", "client:load", "Hydrates the component as soon as the page loads."),
    word("client:idle", "client:idle", "Hydrates the component when the page is idle."),
    word("client:visible", "client:visible", "Hydrates the component when it becomes visible."),
    word(
        "client:media",
        "client:media=\"$0\"",
        "Hydrates the component when the media query matches.",
    ),
    word("client:only", "client:only=\"$0\"", "Renders the component only in the browser."),
    word("server:defer", "server:defer", "Renders the component on the server after the page."),
];

const ANGULAR_DIRECTIVES: &[Word] = &[
    word("*ngIf", "*ngIf=\"$0\"", "Renders the element only while the expression is truthy."),
    word(
        "*ngFor",
        "*ngFor=\"let ${1:item} of ${2:items}\"",
        "Renders the element once for each item.",
    ),
    word("*ngSwitchCase", "*ngSwitchCase=\"$0\"", "Renders the element if the value matches."),
    word("*ngTemplateOutlet", "*ngTemplateOutlet=\"$0\"", "Renders a template."),
    word("[ngClass]", "[ngClass]=\"$0\"", "Adds classes from an expression."),
    word("[ngStyle]", "[ngStyle]=\"$0\"", "Sets styles from an expression."),
    word("[class]", "[class.$1]=\"$0\"", "Adds the class while the expression is truthy."),
    word("[style]", "[style.$1]=\"$0\"", "Sets a property of the element's style."),
    word("[attr]", "[attr.$1]=\"$0\"", "Sets an attribute from an expression."),
    word("[(ngModel)]", "[(ngModel)]=\"$0\"", "Binds the value of a form control both ways."),
    word("[formGroup]", "[formGroup]=\"$0\"", "Binds the form to a form group."),
    word("formControlName", "formControlName=\"$0\"", "The name of the control in its form group."),
    word("[routerLink]", "[routerLink]=\"$0\"", "Goes to a route when clicked."),
    word("[queryParams]", "[queryParams]=\"$0\"", "The query parameters of the route."),
    word(
        "[routerLinkActiveOptions]",
        "[routerLinkActiveOptions]=\"$0\"",
        "How the active route is matched.",
    ),
    word("[formControl]", "[formControl]=\"$0\"", "Binds the element to a form control."),
    word("(ngSubmit)", "(ngSubmit)=\"$0\"", "Listens to the submission of the form."),
    word("(keyup.enter)", "(keyup.enter)=\"$0\"", "Listens to the Enter key."),
    word("(keydown.escape)", "(keydown.escape)=\"$0\"", "Listens to the Escape key."),
    word(
        "[innerHTML]",
        "[innerHTML]=\"$0\"",
        "Sets the HTML inside of the element. It is sanitized.",
    ),
    word("[textContent]", "[textContent]=\"$0\"", "Sets the text inside of the element."),
    word("routerLink", "routerLink=\"$0\"", "Goes to a route when clicked."),
    word(
        "routerLinkActive",
        "routerLinkActive=\"$0\"",
        "Classes for when the link's route is active.",
    ),
];

pub fn directives(language: Language, is_angular: bool) -> impl Iterator<Item = &'static Word> {
    let (directives, attributes): (&[Word], &[Word]) = match language {
        Language::Vue => (VUE_DIRECTIVES, VUE_ATTRIBUTES),
        Language::Svelte => (SVELTE_DIRECTIVES, &[]),
        Language::Astro => (ASTRO_DIRECTIVES, &[]),
        Language::Html if is_angular => (ANGULAR_DIRECTIVES, &[]),
        Language::Html => (&[], &[]),
    };
    directives.iter().chain(attributes)
}

/// The directives of Astro that only components have.
pub fn hydration() -> impl Iterator<Item = &'static Word> {
    ASTRO_CLIENT.iter()
}

/// Elements that only the framework knows.
const VUE_ELEMENTS: &[Word] = &[
    word("template", "template", "Groups elements without rendering one."),
    word("slot", "slot", "Where the content passed to the component goes."),
    word("component", "component :is=\"$0\"", "Renders the component that `is` names."),
    word("Transition", "Transition", "Animates one element when it enters and leaves."),
    word("TransitionGroup", "TransitionGroup", "Animates the elements of a list."),
    word("KeepAlive", "KeepAlive", "Keeps the state of components that are switched away."),
    word("Teleport", "Teleport to=\"$0\"", "Renders its content elsewhere in the document."),
    word("Suspense", "Suspense", "Shows a fallback until its content is ready."),
    word("RouterLink", "RouterLink to=\"$0\"", "A link to a page of the application."),
    word("RouterView", "RouterView", "Where the component of the active route goes."),
];

const SVELTE_ELEMENTS: &[Word] = &[
    word("svelte:window", "svelte:window", "Listeners and bindings of `window`."),
    word("svelte:document", "svelte:document", "Listeners and bindings of `document`."),
    word("svelte:body", "svelte:body", "Listeners of `document.body`."),
    word("svelte:head", "svelte:head", "Puts its content into the head of the document."),
    word("svelte:element", "svelte:element this={$0}", "An element whose name is an expression."),
    word("svelte:options", "svelte:options", "Options of the compiler for this component."),
    word("svelte:boundary", "svelte:boundary", "Handles errors of its content."),
];

const ASTRO_ELEMENTS: &[Word] = &[
    word("Fragment", "Fragment", "Groups elements without rendering one."),
    word("slot", "slot", "Where the content passed to the component goes."),
];

const ANGULAR_ELEMENTS: &[Word] = &[
    word("ng-container", "ng-container", "Groups elements without rendering one."),
    word("ng-template", "ng-template", "A template that is rendered on demand."),
    word("ng-content", "ng-content", "Where the content passed to the component goes."),
    word("router-outlet", "router-outlet", "Where the component of the active route goes."),
];

pub fn elements(language: Language, is_angular: bool) -> &'static [Word] {
    match language {
        Language::Vue => VUE_ELEMENTS,
        Language::Svelte => SVELTE_ELEMENTS,
        Language::Astro => ASTRO_ELEMENTS,
        Language::Html if is_angular => ANGULAR_ELEMENTS,
        Language::Html => &[],
    }
}

const VUE_BLOCKS: &[Word] = &[
    word("template", "<template>\n\t$0\n</template>", "The markup of the component."),
    word(
        "script setup lang=\"ts\"",
        "<script setup lang=\"ts\">\n$0\n</script>",
        "The code of the component.",
    ),
    word("script setup", "<script setup>\n$0\n</script>", "The code of the component."),
    word(
        "script lang=\"ts\"",
        "<script lang=\"ts\">\n$0\n</script>",
        "Code that runs once for all instances.",
    ),
    word("style scoped", "<style scoped>\n$0\n</style>", "Styles for this component only."),
    word(
        "style scoped lang=\"scss\"",
        "<style scoped lang=\"scss\">\n$0\n</style>",
        "Styles for this component only.",
    ),
    word("style", "<style>\n$0\n</style>", "Styles for the whole document."),
];

const SVELTE_BLOCKS: &[Word] = &[
    word(
        "script lang=\"ts\"",
        "<script lang=\"ts\">\n\t$0\n</script>",
        "The code of the component.",
    ),
    word(
        "script module",
        "<script module lang=\"ts\">\n\t$0\n</script>",
        "Code that runs once for all instances.",
    ),
    word("style", "<style>\n\t$0\n</style>", "Styles for this component only."),
];

const ASTRO_BLOCKS: &[Word] =
    &[word("style", "<style>\n\t$0\n</style>", "Styles for this component only.")];

/// The parts of a component file, which are not in another element.
pub fn blocks(language: Language) -> &'static [Word] {
    match language {
        Language::Vue => VUE_BLOCKS,
        Language::Svelte => SVELTE_BLOCKS,
        Language::Astro => ASTRO_BLOCKS,
        Language::Html => &[],
    }
}

/// The attributes of those parts.
pub fn block_attributes(language: Language, tag: &str) -> &'static [Word] {
    match (language, tag) {
        (Language::Vue, "script") => {
            const {
                &[
                    word(
                        "setup",
                        "setup",
                        "The code runs for each instance; its names are in the template.",
                    ),
                    word("lang", "lang=\"${0:ts}\"", "The language of the code."),
                    word("generic", "generic=\"$0\"", "The type parameters of the component."),
                    word("src", "src=\"$0\"", "The file with the code."),
                ]
            }
        }
        (Language::Vue, "style") => {
            const {
                &[
                    word("scoped", "scoped", "The styles apply to this component only."),
                    word("lang", "lang=\"${0:scss}\"", "The language of the styles."),
                    word("module", "module", "The classes are in `$style`."),
                    word("src", "src=\"$0\"", "The file with the styles."),
                ]
            }
        }
        (Language::Svelte, "script") => {
            const {
                &[
                    word("lang", "lang=\"${0:ts}\"", "The language of the code."),
                    word("module", "module", "The code runs once for all instances."),
                    word("generics", "generics=\"$0\"", "The type parameters of the component."),
                ]
            }
        }
        (Language::Svelte, "style") => {
            const { &[word("lang", "lang=\"${0:scss}\"", "The language of the styles.")] }
        }
        (Language::Astro, "style") => {
            const {
                &[
                    word("is:global", "is:global", "The styles apply to the whole document."),
                    word(
                        "define:vars",
                        "define:vars={{ $0 }}",
                        "Passes values to the styles as custom properties.",
                    ),
                    word("lang", "lang=\"${0:scss}\"", "The language of the styles."),
                ]
            }
        }
        (Language::Astro, "script") => {
            const {
                &[
                    word("is:inline", "is:inline", "The script is left in the page as it is."),
                    word("define:vars", "define:vars={{ $0 }}", "Passes values to the script."),
                ]
            }
        }
        _ => &[],
    }
}

/// The attributes of components whose types can be unknown to the project.
pub fn component_attributes(language: Language, tag: &str) -> &'static [Word] {
    match (language, tag) {
        (Language::Vue, "RouterLink" | "router-link") => {
            const {
                &[
                    word("to", "to=\"$0\"", "The route to go to."),
                    word(":to", ":to=\"$0\"", "The route to go to."),
                    word("replace", "replace", "Leaves no entry in the history."),
                    word(
                        "active-class",
                        "active-class=\"$0\"",
                        "The class while the route is active.",
                    ),
                    word(
                        "exact-active-class",
                        "exact-active-class=\"$0\"",
                        "The class while exactly this route is active.",
                    ),
                    word("custom", "custom", "Renders no link of its own."),
                ]
            }
        }
        _ => &[],
    }
}

pub fn languages(tag: &str) -> &'static [&'static str] {
    match tag {
        "script" => &["ts", "tsx", "js", "jsx"],
        "style" => &["scss", "less", "css", "postcss", "sass", "stylus"],
        "template" => &["pug", "html"],
        _ => &[],
    }
}

/// The modifiers of an event, `v-model` or `v-bind`.
pub fn modifiers(name: &str) -> &'static str {
    if name.starts_with("v-model") {
        return "lazy number trim";
    }
    if name.starts_with([':', 'v']) && !name.starts_with("v-on") {
        return "sync prop attr camel";
    }
    let event = name.trim_start_matches("v-on:").trim_start_matches('@');
    if event.starts_with("key") {
        "enter tab esc space delete up down left right ctrl shift alt meta exact stop prevent self once capture passive"
    } else if event.starts_with("click")
        || event.starts_with("mouse")
        || event.starts_with("pointer")
    {
        "stop prevent self once capture passive left right middle ctrl shift alt meta exact native"
    } else {
        "stop prevent self once capture passive native"
    }
}

/// The blocks of Svelte after `{#`, `{:` and `{@`. The brace that closes the first line is left out.
pub const SVELTE_BLOCK_TAGS: &[Word] = &[
    word(
        "#if",
        "#if ${1:condition}}\n\t$0\n{/if",
        "Renders its content while the expression is truthy.",
    ),
    word(
        "#each",
        "#each ${1:items} as ${2:item} (${3:$2})}\n\t$0\n{/each",
        "Renders its content once for each item. The key in parentheses identifies the items.",
    ),
    word(
        "#await",
        "#await ${1:promise}}\n\t$2\n{:then ${3:value}}\n\t$0\n{/await",
        "Shows the states of a promise.",
    ),
    word(
        "#key",
        "#key ${1:expression}}\n\t$0\n{/key",
        "Creates its content anew when the value changes.",
    ),
    word(
        "#snippet",
        "#snippet ${1:name}($2)}\n\t$0\n{/snippet",
        "Markup that can be rendered in several places.",
    ),
    word(":else", ":else", "Renders its content when the conditions before it do not hold."),
    word(":else if", ":else if ${0:condition}", "The next condition of the block."),
    word(":then", ":then ${0:value}", "Shown when the promise is fulfilled."),
    word(":catch", ":catch ${0:error}", "Shown when the promise is rejected."),
    word("@render", "@render ${1:name}($0)", "Renders a snippet."),
    word("@html", "@html $0", "Inserts HTML. It is not escaped."),
    word("@const", "@const ${1:name} = $0", "Defines a constant for the block."),
    word("@debug", "@debug $0", "Logs the values when they change."),
];

/// The control flow of Angular's templates.
pub const ANGULAR_BLOCKS: &[Word] = &[
    word(
        "@if",
        "@if (${1:condition}) {\n\t$0\n}",
        "Renders its content while the expression is truthy.",
    ),
    word(
        "@else",
        "@else {\n\t$0\n}",
        "Renders its content when the conditions before it do not hold.",
    ),
    word("@else if", "@else if (${1:condition}) {\n\t$0\n}", "The next condition of the block."),
    word(
        "@for",
        "@for (${1:item} of ${2:items}; track ${3:$1}) {\n\t$0\n}",
        "Renders its content once for each item. `track` identifies the items.",
    ),
    word("@empty", "@empty {\n\t$0\n}", "Rendered when the list has no items."),
    word(
        "@switch",
        "@switch (${1:value}) {\n\t@case (${2:value}) {\n\t\t$0\n\t}\n}",
        "Renders the case that matches the value.",
    ),
    word("@case", "@case (${1:value}) {\n\t$0\n}", "A case of `@switch`."),
    word("@default", "@default {\n\t$0\n}", "The case of `@switch` when no other matches."),
    word("@defer", "@defer {\n\t$0\n}", "Loads the code of its content later."),
    word("@placeholder", "@placeholder {\n\t$0\n}", "Shown before `@defer` starts to load."),
    word("@loading", "@loading {\n\t$0\n}", "Shown while `@defer` loads."),
    word("@error", "@error {\n\t$0\n}", "Shown when `@defer` fails to load."),
    word("@let", "@let ${1:name} = $0;", "Defines a value for the template."),
];

pub const HTML_DOCUMENT: &str = "<!DOCTYPE html>\n<html lang=\"${1:en}\">\n<head>\n\t<meta charset=\"UTF-8\">\n\t\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\">\n\t<title>${2:Document}</title>\n</head>\n\
<body>\n\t$0\n</body>\n</html>";

impl Word {
    pub fn documentation(&self) -> String {
        self.description.to_string()
    }
}

/// What a directive means, by its name without the argument: `v-on`.
pub fn explain(name: &str) -> Option<String> {
    let name = match name.as_bytes().first()? {
        b':' if name.len() > 1 => "v-bind",
        b'@' if name.len() > 1 && !name.contains(' ') => {
            let block = ANGULAR_BLOCKS.iter().find(|word| word.name == name);
            return block.or_else(|| find("v-on")).map(Word::documentation);
        }
        b'#' if name.len() > 1 => "v-slot",
        b'v' => name.split([':', '.']).next()?,
        _ => name,
    };
    find(name).map(Word::documentation)
}

fn find(name: &str) -> Option<&'static Word> {
    let is_same =
        |word: &&Word| word.name == name || word.name.ends_with(':') && name.starts_with(word.name);
    [
        VUE_DIRECTIVES,
        SVELTE_DIRECTIVES,
        ASTRO_DIRECTIVES,
        ASTRO_CLIENT,
        ANGULAR_DIRECTIVES,
        VUE_ELEMENTS,
        SVELTE_ELEMENTS,
        ASTRO_ELEMENTS,
        ANGULAR_ELEMENTS,
    ]
    .into_iter()
    .flatten()
    .find(is_same)
}
