use tsrs_lsproto::{self as lsproto, Method};

use crate::harness::Project;
use crate::vue_test::{CONFIG, errors};

const CHILD: &str = "<script module lang=\"ts\">
export interface Item { id: number }
</script>
<script lang=\"ts\">
import type { Snippet } from 'svelte'
let { title, open = $bindable(false), row, onpick }: { title: string; open?: boolean; row?: Snippet<[Item]>; onpick?: \
(item: Item) => void } = $props()
export function reset() { return 1 }
</script>
{title.length}{open}{@render row?.({ id: 1 })}{onpick}
";
const LEGACY: &str = "<script lang=\"ts\">
export let name: string
export let size = 1
$: double = size * 2
</script>
{name}{double.toFixed()}<slot />
";
const GENERIC: &str = "<script lang=\"ts\" generics=\"T extends { id: number }\">
import type { Snippet } from 'svelte'
let { rows, cell }: { rows: T[]; cell?: Snippet<[T]> } = $props()
</script>
{#each rows as row (row.id)}{@render cell?.(row)}{/each}
";

fn project(files: &[(&str, &str)]) -> Project {
    let mut all = vec![
        ("svelte.d.ts", include_str!("svelte.d.ts")),
        ("tsconfig.json", CONFIG),
        ("Child.svelte", CHILD),
        ("Legacy.svelte", LEGACY),
        ("Generic.svelte", GENERIC),
    ];
    all.extend_from_slice(files);
    Project::new(&all)
}

const SCRIPT: &str = "<script lang=\"ts\">
import Child from './Child.svelte'
import Legacy from './Legacy.svelte'
import Generic from './Generic.svelte'
let user = $state<{ name: string } | null>(null)
let count = $state(1)
const store = { subscribe(run: (value: number) => void) { return () => run(1) } }
function tooltip(node: HTMLElement, text: string) {}
</script>
";

#[test]
fn markup_types() {
    for (markup, expected) in [
        ("{count.nope}{missing}{$store.nope}", vec!["2339 nope", "2304 missing", "2339 nope"]),
        ("{#if user}{user.name}{:else}{user.name}{/if}", vec!["18047 user"]),
        (
            "{#each [{ id: 1 }] as { id }, i (id)}{id.nope}{i.toFixed()}{:else}{count}{/each}",
            vec!["2339 nope"],
        ),
        (
            "{#await Promise.resolve(1)}{count}{:then v}{v.nope}{:catch e}{e.any}{/await}",
            vec!["2339 nope"],
        ),
        (
            "{#snippet row(n: number)}{n.nope}{/snippet}{@render row('a')}",
            vec!["2345 'a'", "2339 nope"],
        ),
        ("{@const n = 1}{n.nope}{@html count.nope}", vec!["2339 nope", "2339 nope"]),
        (
            "<div onclick={(e) => e.nope} class:a={count} class=\"a {count.nope}\" />",
            vec!["2339 nope", "2339 nope"],
        ),
        ("<p use:tooltip={1} bind:this={count} />", vec!["2345 1", "2322 count"]),
        ("<Child title={1} bind:open={count} />", vec!["2322 title", "2322 open"]),
        ("<Child />", vec!["2741 Child"]),
        (
            "<Child title=\"a\" onpick={(i) => i.nope}>{#snippet row(i)}{i.nope}{/snippet}</Child>",
            vec!["2339 nope", "2339 nope"],
        ),
        ("<Child title=\"a\" nope />", vec!["2353 nope"]),
        ("<Legacy name=\"a\" size=\"b\" on:save={(e) => e.detail}>x</Legacy>", vec!["2322 size"]),
        (
            "<Generic rows={[{ id: 1, tag: 'a' }]}>{#snippet cell(r)}{r.tag.nope}{/snippet}</Generic>",
            vec!["2339 nope"],
        ),
    ] {
        let source = format!("/*|*/{SCRIPT}{markup}\n");
        assert_eq!(errors(project(&[("App.svelte", &source)])), expected, "{markup}");
    }
}

#[test]
fn components_have_no_problems() {
    for (name, source) in [("Child", CHILD), ("Legacy", LEGACY), ("Generic", GENERIC)] {
        let marked = format!("/*|*/{source}");
        let file = format!("{name}2.svelte");
        assert_eq!(errors(project(&[(&file, &marked)])), Vec::<String>::new(), "{name}");
    }
}

#[test]
fn names_connect_script_and_markup() {
    let source = "<script lang=\"ts\">
const /*|*/store = { subscribe(run: (value: number) => void) { return () => run(1) } }
$store
</script>
<div id={`${$store}`}>{store}</div>
";
    let project = project(&[("App.svelte", source)]);
    let edit: lsproto::WorkspaceEdit =
        project.typed(Method::TEXT_DOCUMENT_RENAME, r#","newName":"total""#);
    let expected = source.replace("/*|*/", "").replace("store", "total");
    assert_eq!(project.apply(edit), [("App.svelte".to_string(), expected)]);
    project.close();
}

#[test]
fn rename_expands_shorthand_attributes() {
    let source =
        "<script lang=\"ts\">\nlet /*|*/id = 'a'\nf({ id })\n</script>\n<div {id}>{id}</div>\n";
    let project = project(&[("App.svelte", source)]);
    let edit: lsproto::WorkspaceEdit =
        project.typed(Method::TEXT_DOCUMENT_RENAME, r#","newName":"key""#);
    let expected = "<script lang=\"ts\">\nlet key = 'a'\nf({ id: key })\n</script>\n<div id={key}>{key}</div>\n";
    assert_eq!(project.apply(edit), [("App.svelte".to_string(), expected.to_string())]);
    project.close();
}

#[test]
fn javascript_props() {
    for (script, property, expected) in [
        ("/** @type {{ pages: number }} */\nconst { pages } = $props()", "pages", "toFixed"),
        (
            "/** @type {{\n * pages: number\n * }} */\nconst { pages = 1 } = $props()",
            "pages",
            "toFixed",
        ),
        (
            "/** @type {{\n * size: string, // how large\n * pages: number\n * }} */\nconst { pages } = $props()",
            "pages",
            "toFixed",
        ),
        ("const { pages = 10 } = $props()", "pages", "toFixed"),
        ("let { label: text = 'a', ...rest } = $props()", "text", "toUpperCase"),
        ("let { active = false } = $props()", "active", "valueOf"),
    ] {
        let source = format!("<script>\n{script}\n</script>\n<p>{{{property}./*|*/}}</p>");
        let project = project(&[("Page.svelte", &source)]);
        let response: lsproto::CompletionResponse =
            project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
        project.close();
        assert!(
            response.list.is_some_and(|list| list.items.iter().any(|item| item.label == expected)),
            "{script}"
        );
    }
}

#[test]
fn type_comments_on_props() {
    let any = "/*|*/<script>\n/** @type {*} */\nconst { pages } = $props()\n</script>\n{pages.any}";
    assert_eq!(errors(project(&[("Page.svelte", any)])), Vec::<String>::new());
    // TypeScript ignores them.
    let source = "<script lang=\"ts\">\n/** @type {{ pages: number }} */\nconst { pages } = $props()\n</script>\n{pages/*|*/}";
    let project = project(&[("Page.svelte", source)]);
    let response: lsproto::HoverResponse = project.typed(Method::TEXT_DOCUMENT_HOVER, "");
    project.close();
    let text = response.hover.and_then(|hover| hover.contents.markup_content).map(|c| c.value);
    assert!(text.as_ref().is_some_and(|text| text.contains("const pages: any")), "{text:?}");
}

#[test]
fn go_to_definition() {
    for (markup, expected) in [
        ("{cou/*|*/nt}", "App.svelte:6:count"),
        ("<Chi/*|*/ld title=\"a\" />", "Child.svelte:1:"),
        ("<Child ti/*|*/tle=\"a\" />", "Child.svelte:6:title"),
    ] {
        let source = format!("{SCRIPT}{markup}\n");
        let project = project(&[("App.svelte", &source)]);
        let response: lsproto::DefinitionResponse =
            project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
        assert_eq!(project.show(response.locations), [expected], "{markup}");
        project.close();
    }
}
