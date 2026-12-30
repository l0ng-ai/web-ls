//! What appears while typing: completion of the languages themselves, inserted text, and tag pairs.

use tsrs_lsproto::{self as lsproto, Method};

use crate::harness::Project;

const CHILD: (&str, &str) = (
    "ChildCard.vue",
    "<script setup lang=\"ts\">\ndefineProps<{ title: string; itemCount: number }>()\ndefineEmits<{ saveAll: [n: \
     number] }>()\ndefineSlots<{ head(props: { n: number }): any }>()\n</script>\n<template><slot name=\"head\" \
     :n=\"1\" /></template>\n",
);
const VUE: (&str, &str) = ("node_modules/vue/index.d.ts", include_str!("vue.d.ts"));
const VUE_CONFIG: (&str, &str) = (
    "tsconfig.json",
    r#"{"compilerOptions":{"strict":true,"module":"esnext","moduleResolution":"bundler","target":"es2022"}}"#,
);

fn items(files: &[(&str, &str)], extra: &str) -> Vec<lsproto::CompletionItem> {
    let project = Project::new(files);
    let response: lsproto::CompletionResponse =
        project.typed(Method::TEXT_DOCUMENT_COMPLETION, extra);
    project.close();
    response.list.map_or_else(Vec::new, |list| list.items)
}

fn inserted(item: &lsproto::CompletionItem) -> &str {
    let edit = item.text_edit.as_ref().and_then(|edit| edit.text_edit.as_ref());
    edit.map_or("", |edit| edit.new_text.as_str())
}

/// Checks that an item is there with the text it inserts; without a text, that it is not there.
fn check(name: &str, cases: &[(&str, &str, Option<&str>)]) {
    for (source, label, expected) in cases {
        let found = items(&[(name, source), CHILD, VUE, VUE_CONFIG], "");
        let item = found.iter().find(|item| item.label == *label);
        let labels: Vec<_> = found.iter().take(12).map(|item| &item.label).collect();
        assert_eq!(item.map(inserted), *expected, "{source}: {label}: {labels:?}");
    }
}

#[test]
fn stylesheet() {
    check(
        "a.scss",
        &[
            (".a { disp/*|*/ }", "display", Some("display: $0;")),
            (".a { disp/*|*/: flex }", "display", Some("display")),
            (".a { display: /*|*/ }", "flex", Some("flex")),
            (".a { color: r/*|*/ }", "rgb()", Some("rgb($0)")),
            (".a { width: ca/*|*/ }", "calc()", Some("calc($0)")),
            (".a { width: 10/*|*/ }", "10px", Some("10px")),
            (".a { margin: 0 -1.5r/*|*/ }", "-1.5rem", Some("-1.5rem")),
            (".a { transition: opacity 20/*|*/ }", "20ms", Some("20ms")),
            (".a { transition: op/*|*/ }", "opacity", Some("opacity")),
            (".a { border: 1px s/*|*/ }", "solid", Some("solid")),
            (".a { inset: /*|*/ }", "auto", Some("auto")),
            (".a { container-type: /*|*/ }", "inline-size", Some("inline-size")),
            (".a { -webkit-/*|*/ }", "-webkit-appearance", Some("-webkit-appearance: $0;")),
            ("di/*|*/", "div", Some("div")),
            ("di/*|*/", "display", None),
            (".a { sp/*|*/ }", "span", Some("span")),
            (".a { a:ho/*|*/ }", "hover", Some("hover")),
            (".a { &::be/*|*/ }", "before", Some("before")),
            ("@media (min-/*|*/)", "min-width", Some("min-width: ")),
            ("@media (orientation: /*|*/)", "portrait", Some("portrait")),
            ("@media sc/*|*/", "screen", Some("screen")),
            ("@media print { .a { disp/*|*/ } }", "display", Some("display: $0;")),
            ("@media print { di/*|*/ }", "div", Some("div")),
            ("@media print { di/*|*/ }", "display", None),
            ("@supports (disp/*|*/)", "display", Some("display: ")),
            (".a { @me/*|*/ }", "@media", Some("@media")),
            ("@keyframes a { fr/*|*/ }", "from", Some("from")),
            ("@use \"sass:/*|*/\";", "sass:math", Some("sass:math")),
            ("@use 'sass:math'; .a { width: math.d/*|*/ }", "div()", Some("div($0)")),
            (".a { background: url(\"./Ch/*|*/\") }", "ChildCard.vue", None),
            ("/* disp/*|*/ */", "display", None),
            ("// a { disp/*|*/", "display", None),
            (".a { color: red; // disp/*|*/\n }", "display", None),
        ],
    );
}

#[test]
fn stylesheet_names_and_paths() {
    let page = ("a.html", "<div id=\"main-menu\" class=\"card\"></div>");
    let image = ("img/logo.svg", "<svg />");
    let partial = ("styles/_theme.scss", "$a: 1;");
    for (source, label, expected) in [
        ("#/*|*/", "main-menu", "main-menu"),
        (".ca/*|*/ {}", "card", "card"),
        (".a { background: url(./img//*|*/) }", "logo.svg", "logo.svg"),
        (".a { background: url(\"/*|*/\") }", "img", "img/"),
        ("@use './styles//*|*/';", "_theme.scss", "theme"),
        ("@use '/*|*/';", "styles", "styles/"),
    ] {
        let found = items(&[("b.scss", source), page, image, partial], "");
        let item = found.iter().find(|item| item.label == label);
        assert_eq!(item.map(inserted), Some(expected), "{source}");
    }
}

#[test]
fn html() {
    check(
        "a.html",
        &[
            ("<p>&nb/*|*/</p>", "&nbsp;", Some("&nbsp;")),
            ("<p oncl/*|*/></p>", "onclick", Some("onclick=\"$0\"")),
            ("<p cla/*|*/=\"\"></p>", "class", Some("class")),
            ("<input dis/*|*/>", "disabled", Some("disabled")),
            ("<p id=\"a\"></p><label for=\"/*|*/\"></label>", "a", Some("a")),
            ("<p id=\"a\"></p><a href=\"#/*|*/\"></a>", "#a", Some("#a")),
            ("<iframe src=\"/*|*/\"></iframe>", "ChildCard.vue", Some("ChildCard.vue")),
            ("<a href=\"x\" /*|*/>", "href", None),
            ("<a title=\"a /*|*/\">", "href", None),
        ],
    );
    let boilerplate = items(&[("a.html", "!/*|*/")], "");
    assert!(inserted(&boilerplate[0]).starts_with("<!DOCTYPE html>"));
    let closing = items(&[("a.html", "<div><p>x<//*|*/")], "");
    assert_eq!(inserted(&closing[0]), "p>");
    let closing = items(&[("a.html", "<div><p>x</p><//*|*/>")], "");
    assert_eq!(inserted(&closing[0]), "div");
}

fn in_template(markup: &str) -> String {
    format!(
        "<script setup lang=\"ts\">\nimport ChildCard from './ChildCard.vue'\n</script>\n<template>\n  \
         <div>{markup}</div>\n</template>\n"
    )
}

#[test]
fn vue_template() {
    for (markup, label, expected) in [
        ("<Chi/*|*/", "ChildCard", Some("ChildCard")),
        ("<child-/*|*/", "child-card", Some("child-card")),
        ("<sp/*|*/", "span", Some("span")),
        ("<Tra/*|*/", "Transition", Some("Transition")),
        ("<p v-/*|*/></p>", "v-if", Some("v-if=\"$0\"")),
        ("<p v-if=\"1\" /*|*/></p>", "v-if", None),
        ("<p @cl/*|*/></p>", "@click", Some("@click=\"$0\"")),
        ("<p @cl/*|*/></p>", "v-if", None),
        ("<p @click./*|*/></p>", "prevent", Some("prevent")),
        ("<p @click.stop./*|*/></p>", "stop", None),
        ("<p :i/*|*/></p>", ":id", Some(":id=\"$0\"")),
        ("<input ty/*|*/ />", "type", Some("type=\"$0\"")),
        ("<input type=\"/*|*/\" />", "checkbox", Some("checkbox")),
        ("<ChildCard /*|*/ />", "title", Some("title=\"$0\"")),
        ("<ChildCard /*|*/ />", ":item-count", Some(":item-count=\"$0\"")),
        ("<ChildCard title=\"a\" /*|*/ />", "title", None),
        ("<ChildCard @/*|*/ />", "@save-all", Some("@save-all=\"$0\"")),
        ("<ChildCard><template #/*|*/></template></ChildCard>", "#head", Some("#head")),
        ("<ChildCard #/*|*/ />", "#default", Some("#default")),
        ("<RouterLink /*|*/ />", "to", Some("to=\"$0\"")),
        ("<p :/*|*/ />", ":key", Some(":key=\"$0\"")),
    ] {
        check("A.vue", &[(&in_template(markup), label, expected)]);
    }
    check(
        "A.vue",
        &[
            (
                "</*|*/",
                "script setup lang=\"ts\"",
                Some("<script setup lang=\"ts\">\n$0\n</script>"),
            ),
            ("te/*|*/", "template", Some("<template>\n\t$0\n</template>")),
            ("<script /*|*/></script>", "setup", Some("setup")),
            ("<style lang=\"/*|*/\"></style>", "scss", Some("scss")),
        ],
    );
}

#[test]
fn component_imports() {
    let nested = ("ui/icon-button.vue", "<template><b /></template>");
    for (source, label, range, expected) in [
        (
            "<script setup lang=\"ts\">\nimport { ref } from 'vue'\n</script>\n<template><Chi/*|*/</template>",
            "ChildCard",
            2,
            "import ChildCard from './ChildCard.vue'\n",
        ),
        (
            "<script setup>\nconst a = 1\n</script>\n<template><Ico/*|*/</template>",
            "IconButton",
            1,
            "import IconButton from \"./ui/icon-button.vue\";\n",
        ),
        (
            "<template><Chi/*|*/</template>",
            "ChildCard",
            0,
            "<script setup lang=\"ts\">\nimport ChildCard from \"./ChildCard.vue\";\n</script>\n\n",
        ),
    ] {
        let found = items(&[("A.vue", source), CHILD, nested, VUE, VUE_CONFIG], "");
        let item = found.iter().find(|item| item.label == label).expect("no such component");
        let edits = item.additional_text_edits.as_ref().expect("no import");
        assert_eq!(edits.len(), 1);
        assert_eq!((edits[0].range.start.line, edits[0].new_text.as_str()), (range, expected));
    }
    let imported = items(&[("A.vue", &in_template("<Chi/*|*/")), CHILD, VUE, VUE_CONFIG], "");
    let item = imported.iter().find(|item| item.label == "ChildCard").unwrap();
    assert!(item.additional_text_edits.is_none());
}

#[test]
#[expect(clippy::literal_string_with_formatting_args, reason = "The texts are snippets.")]
fn svelte_template() {
    check(
        "A.svelte",
        &[
            ("<di/*|*/", "div", Some("div")),
            ("<svelte:/*|*/", "svelte:window", Some("svelte:window")),
            ("{#/*|*/}", "#if", Some("#if ${1:condition}}\n\t$0\n{/if")),
            ("{#/*|*/", "#if", Some("#if ${1:condition}}\n\t$0\n{/if}")),
            ("{#if a}b{:/*|*/}", ":else", Some(":else")),
            ("{#if a}b{:/*|*/}", ":then", None),
            ("{#if a}b{//*|*/}", "/if", Some("/if")),
            ("<input bi/*|*/>", "bind:value", Some("bind:value={$0}")),
            ("<button onc/*|*/></button>", "onclick", Some("onclick={$0}")),
            ("<input type=\"/*|*/\">", "radio", Some("radio")),
        ],
    );
}

#[test]
fn astro_template() {
    check(
        "a.astro",
        &[
            ("---\n---\n<di/*|*/", "div", Some("div")),
            ("---\n---\n<p cla/*|*/></p>", "class:list", Some("class:list={[$0]}")),
            ("---\n---\n<p cla/*|*/></p>", "class", Some("class=\"$0\"")),
            ("---\n---\n<Chi/*|*/", "ChildCard", Some("ChildCard")),
        ],
    );
}

#[test]
#[expect(clippy::literal_string_with_formatting_args, reason = "The texts are snippets.")]
fn angular_template() {
    let component = (
        "a.component.ts",
        "import { Component } from '@angular/core';\nimport { IfAdmin, UserComponent } from './user';\n\
         @Component({ selector: 'app-a', imports: [UserComponent, IfAdmin], templateUrl: './a.component.html' })\n\
         export class A {}\n",
    );
    let user = (
        "user.ts",
        "import { Component, input, Output } from '@angular/core';\n@Component({ selector: 'app-user', template: '' })\n\
         export class UserComponent {\n  name = input.required<string>();\n  @Output() saved = new \
         EventEmitter<number>();\n}\n\
         @Directive({ selector: '[ifAdmin]' })\nexport class IfAdmin { constructor(t: TemplateRef<any>) {} }\n",
    );
    for (source, label, expected) in [
        ("<app-/*|*/", "app-user", "app-user"),
        ("<ng-/*|*/", "ng-container", "ng-container"),
        ("<app-user /*|*/></app-user>", "[name]", "[name]=\"$0\""),
        ("<app-user /*|*/></app-user>", "(saved)", "(saved)=\"$0\""),
        ("<p /*|*/></p>", "*ngIf", "*ngIf=\"$0\""),
        ("<p /*|*/></p>", "*ifAdmin", "*ifAdmin=\"$0\""),
        ("<img [/*|*/>", "[src]", "[src]=\"$0\""),
        ("<p (/*|*/></p>", "(click)", "(click)=\"$0\""),
        ("@i/*|*/", "@if", "@if (${1:condition}) {\n\t$0\n}"),
    ] {
        let found = items(&[("a.component.html", source), component, user], "");
        let item = found.iter().find(|item| item.label == label);
        assert_eq!(item.map(inserted), Some(expected), "{source}");
    }
}

/// Characters that ask for completion only in styles and markup.
#[test]
fn trigger_characters() {
    let trigger = |character: &str| {
        format!(r#","context":{{"triggerKind":2,"triggerCharacter":"{character}"}}"#)
    };
    for (name, source, character, is_offered) in [
        ("a.ts", "const abc = (/*|*/", "(", false),
        ("a.ts", "const abc = { a:/*|*/ }", ":", false),
        ("a.css", ".a { color:/*|*/ }", ":", true),
        ("a.css", ".a { color: /*|*/ }", " ", true),
        ("a.css", ".a /*|*/", " ", false),
        ("a.html", "<p /*|*/></p>", " ", true),
        ("a.html", "<p>a /*|*/</p>", " ", false),
        ("A.vue", "<template><p>{{ 1 ? 2 :/*|*/ }}</p></template>", ":", false),
    ] {
        let found = items(&[(name, source)], &trigger(character));
        assert_eq!(!found.is_empty(), is_offered, "{source}");
    }
}

#[test]
fn inserted_text() {
    for (name, source, character, expected) in [
        ("a.html", "<div>/*|*/", ">", Some("$0</div>")),
        ("a.html", "<div>/*|*/</div>", ">", None),
        ("a.html", "<div><div>/*|*/</div>", ">", Some("$0</div>")),
        ("a.html", "<br>/*|*/", ">", None),
        ("a.html", "<p>a > /*|*/", ">", None),
        ("a.html", "<!-- <p>/*|*/ -->", ">", None),
        ("a.html", "<div><p>x<//*|*/", "/", Some("p>$0")),
        ("a.html", "<p class=/*|*/></p>", "=", Some("\"$0\"")),
        ("a.html", "<p>a =/*|*/</p>", "=", None),
        ("A.vue", "<template>\n<p>/*|*/\n</template>", ">", Some("$0</p>")),
        ("A.vue", "<template><p :a=\"() =>/*|*/\"></p></template>", ">", None),
        ("A.vue", "<script setup lang=\"ts\">\nconst a = 1 </*|*/</script>", "/", None),
        ("A.svelte", "<p>/*|*/", ">", Some("$0</p>")),
        ("A.svelte", "{#if a >/*|*/ b}<p>x</p>{/if}", ">", None),
        ("a.astro", "---\n---\n<p>/*|*/", ">", Some("$0</p>")),
        ("a.tsx", "const a = <p>/*|*/;", ">", Some("$0</p>")),
    ] {
        let project = Project::new(&[(name, source)]);
        let text = project.auto_insert(character);
        project.close();
        assert_eq!(text.as_deref(), expected, "{source}");
    }
}

#[test]
fn tag_pairs() {
    for (name, source, count) in [
        ("a.html", "<di/*|*/v><div>x</div></div>", 2),
        ("a.html", "<div>x</di/*|*/v>", 2),
        ("a.html", "<div>/*|*/x</div>", 0),
        ("A.vue", "<template><p/*|*/>x</p></template>", 2),
        ("A.svelte", "<p/*|*/>x</p>", 2),
        ("a.astro", "---\n---\n<p/*|*/>x</p>", 2),
    ] {
        let project = Project::new(&[(name, source)]);
        let linked: lsproto::LinkedEditingRangeResponse =
            project.typed(Method::TEXT_DOCUMENT_LINKED_EDITING_RANGE, "");
        let highlights: lsproto::DocumentHighlightResponse =
            project.typed(Method::TEXT_DOCUMENT_DOCUMENT_HIGHLIGHT, "");
        project.close();
        let ranges = linked.linked_editing_ranges.map_or(0, |found| found.ranges.len());
        assert_eq!(ranges, count, "{source}");
        if count > 0 {
            assert_eq!(highlights.document_highlights.map_or(0, |found| found.len()), count);
        }
    }
}

#[test]
fn hover_documentation() {
    for (name, source, expected) in [
        ("a.css", ".a { dis/*|*/play: flex }", "type of box"),
        ("a.css", ".a { display: fl/*|*/ex }", "flex container"),
        ("a.css", "@me/*|*/dia print {}", "At-rules/@media"),
        ("a.css", "a:ho/*|*/ver {}", ":hover"),
        ("a.html", "<bu/*|*/tton></button>", "Elements/button"),
        ("a.html", "<a cla/*|*/ss=\"x\"></a>", "classes"),
        ("A.vue", "<template><p v-i/*|*/f=\"1\"></p></template>", "truthy"),
        ("A.vue", "<template><p @cli/*|*/ck=\"1\"></p></template>", "Listens"),
        ("A.svelte", "<input bind:va/*|*/lue={a}>", "both ways"),
    ] {
        let project = Project::new(&[(name, source)]);
        let hover: lsproto::HoverResponse = project.typed(Method::TEXT_DOCUMENT_HOVER, "");
        project.close();
        let text = hover.hover.and_then(|hover| hover.contents.markup_content);
        let text = text.map_or_else(String::new, |content| content.value);
        assert!(text.contains(expected), "{source}: {text}");
    }
}

#[test]
fn completion_item_documentation() {
    let found = items(&[("a.css", ".a { disp/*|*/ }")], "");
    let item = found.into_iter().find(|item| item.label == "display").unwrap();
    assert!(item.documentation.is_none());
    let project = Project::new(&[("a.css", "/*|*/")]);
    let resolved = project.resolve(&item);
    project.close();
    let text = resolved.documentation.unwrap().markup_content.unwrap().value;
    assert!(text.contains("Syntax:") && text.contains("developer.mozilla.org"), "{text}");
}

#[test]
fn folding_and_selection() {
    let markup = "/*|*/<div>\n  <p>\n    x\n  </p>\n</div>\n<!-- a\nb -->\n<style>\n.a {\n  color: red;\n}\n</style>\n";
    let vue = format!("/*|*/<template>\n{}</template>\n", "<p>\nx\n</p>\n");
    for (name, source, expected) in
        [("a.html", markup, vec![0, 1, 5, 7, 8]), ("A.vue", vue.as_str(), vec![0, 1])]
    {
        let project = Project::new(&[(name, source)]);
        let folding: lsproto::FoldingRangeResponse =
            project.typed(Method::TEXT_DOCUMENT_FOLDING_RANGE, "");
        project.close();
        let mut lines: Vec<u32> =
            folding.folding_ranges.unwrap().iter().map(|range| range.start_line).collect();
        lines.sort_unstable();
        assert_eq!(lines, expected, "{name}");
    }
    for (name, source, expected) in [
        (
            "a.css",
            ".a { color: r/*|*/ed }",
            vec!["red", "color: red", " color: red ", ".a { color: red }"],
        ),
        (
            "a.html",
            "<p id=\"a/*|*/b\">x</p>",
            vec!["ab", "id=\"ab\"", "<p id=\"ab\">", "<p id=\"ab\">x</p>"],
        ),
    ] {
        let project = Project::new(&[(name, source)]);
        let selected = project.selections();
        project.close();
        assert_eq!(selected, expected, "{source}");
    }
}

#[test]
fn document_links() {
    let image = ("public/logo.svg", "<svg />");
    let manifest = ("package.json", "{}");
    for (name, source, expected) in [
        ("a.html", "/*|*/<img src=\"/logo.svg\"><img src=\"/none.svg\">", 1),
        ("a.css", "/*|*/@import './b.css'; .a { background: url(/logo.svg) }", 2),
        ("a.ts", "/*|*/export {}", 0),
    ] {
        let project = Project::new(&[(name, source), image, manifest, ("b.css", "")]);
        let links = project.request(lsproto::TEXT_DOCUMENT_DOCUMENT_LINK_INFO.method, "").unwrap();
        project.close();
        let text = tsrs_core::json::marshal(&links).unwrap();
        assert_eq!(text.matches("\"target\"").count(), expected, "{source}: {text}");
    }
}

/// `<ui.Card`: the parts of an imported object.
#[test]
fn component_members() {
    let library =
        ("ui.ts", "export const Table = { Cell: (props: { a: number }) => 1, Row: () => 1 };\n");
    for (name, source) in [
        (
            "A.svelte",
            "<script lang=\"ts\">\nimport { Table } from './ui'\n</script>\n<Table./*|*/></Table.Cell>\n",
        ),
        (
            "A.vue",
            "<script setup lang=\"ts\">\nimport { Table } from './ui'\n</script>\n<template><div><Table./*|*/ \
             /></div></template>\n",
        ),
        ("a.astro", "---\nimport { Table } from './ui'\n---\n<Table./*|*/ />\n"),
    ] {
        let found = items(&[(name, source), library, VUE, VUE_CONFIG], "");
        assert!(found.iter().any(|item| item.label == "Cell"), "{name}: {}", found.len());
    }
}
