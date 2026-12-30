use tsrs_lsproto::{self as lsproto, Method};

use crate::harness::Project;

pub const CONFIG: &str = r#"{"compilerOptions":{"lib":["es2020","dom"],"strict":true,"module":"esnext","moduleResolution":"bundler"}}"#;

const VUE: (&str, &str) = ("node_modules/vue/index.d.ts", include_str!("vue.d.ts"));
const CHILD: &str = "<script setup lang=\"ts\">
const { title, size = 1 } = defineProps<{ title: string; size?: number }>()
const emit = defineEmits<{ change: [id: number]; close: [] }>()
const open = defineModel<boolean>('open')
defineExpose({ reset: () => 1 })
emit
</script>
<template><p>{{ title.length + size }}</p><slot name=\"item\" :row=\"size\" /></template>
";

fn project(files: &[(&str, &str)]) -> Project {
    let mut all = vec![VUE, ("tsconfig.json", CONFIG)];
    all.extend_from_slice(files);
    Project::new(&all)
}

fn problems(files: &[(&str, &str)]) -> Vec<String> {
    errors(project(files))
}

/// The problems in the file with the cursor, as the source they mark and the code.
pub fn errors(project: Project) -> Vec<String> {
    let report: lsproto::RelatedFullDocumentDiagnosticReport =
        project.typed(Method::TEXT_DOCUMENT_DIAGNOSTIC, "");
    let result = report
        .items
        .iter()
        .filter(|item| item.severity == Some(lsproto::DiagnosticSeverity::ERROR))
        .map(|item| {
            let code = item.code.as_ref().and_then(|code| code.integer).unwrap_or_default();
            format!("{code} {}", project.marked(item.range))
        })
        .collect();
    project.close();
    result
}

fn in_template(script: &str, template: &str) -> String {
    format!(
        "/*|*/<script setup lang=\"ts\">\n{script}\n</script>\n<template>\n{template}\n</template>\n"
    )
}

#[test]
fn template_types() {
    let script = "import { ref } from 'vue'\nimport Child from './Child.vue'\nconst count = ref(1)\nconst user = \
                  ref<{ name: string } | null>(null)\nconst list = ref([{ id: 1 }])\nfunction del(id: number) { \
                  return id }\nconst show = (name: string) => name";
    for (template, expected) in [
        (
            "<p>{{ count.toFixed() }} {{ count.nope }} {{ missing }}</p>",
            vec!["2339 nope", "2339 missing"],
        ),
        ("<p>{{ user.name }}</p>", vec!["18047 user"]),
        (
            "<p v-if=\"user\" @click=\"show(user.name)\">{{ user.name }}</p><p v-else>{{ user.name }}</p>",
            vec!["18047 user"],
        ),
        (
            "<p v-for=\"(item, i) in list\" :key=\"item.id\">{{ item.nope }}{{ i.toFixed() }}</p>",
            vec!["2339 nope"],
        ),
        (
            "<p v-for=\"n in 3\">{{ n.toFixed() }}</p><p v-for=\"(v, k) in { a: 1 }\">{{ k.nope }}</p>",
            vec!["2339 nope"],
        ),
        (
            "<div @click=\"$event.clientX.nope()\" @click.once=\"count++\" class=\"a\" :class=\"{ b: count }\" />",
            vec!["2339 nope"],
        ),
        (
            "<button @click=\"del('a')\" /><button @click=\"count = 'a'\" />",
            vec!["2345 'a'", "2322 count"],
        ),
        ("<Child title=\"a\" size=\"b\" data-x=\"1\" />", vec!["2322 size"]),
        ("<Child />", vec!["2345 Child"]),
        (
            "<child title=\"a\" @change=\"del\" @close=\"count++\" v-model:open=\"count\" />",
            vec!["2322 open"],
        ),
        (
            "<Child title=\"a\" @change=\"(id) => id.nope\"><template #item=\"{ row }\">{{ row.nope }}</template></Child>",
            vec!["2339 nope", "2339 nope"],
        ),
        (
            "<KeepAlive :max=\"'a'\"><p /></KeepAlive><unknown-thing :a=\"count.nope\" />",
            vec!["2322 max", "2339 nope"],
        ),
        ("<p>{{ Math.max(count, 1) }}{{ $attrs.id }}{{ [1].map(x => x + count) }}</p>", vec![]),
    ] {
        let source = in_template(script, template);
        assert_eq!(problems(&[("App.vue", &source), ("Child.vue", CHILD)]), expected, "{template}");
    }
}

#[test]
fn component_types() {
    for (script, expected) in [
        (
            "import C from './Child.vue'\nnew C().reset()\nnew C().title.nope\nnew C().hidden",
            vec!["2339 nope", "2339 hidden"],
        ),
        (
            "import G from './Generic.vue'\nG({ items: [1], pick: (item) => item.nope })",
            vec!["2339 nope"],
        ),
        ("import O from './Options.vue'\nnew O().label.nope", vec!["2339 nope"]),
    ] {
        let source = format!("/*|*/{script}\nexport {{}}\n");
        let files = [
            ("a.ts", source.as_str()),
            ("Child.vue", CHILD),
            (
                "Generic.vue",
                "<script setup lang=\"ts\" generic=\"T extends number | string\">\nimport { ref } from \
                             'vue'\ndefineProps<{ items: T[]; pick?: (item: T) => void }>()\nconst first = \
                             ref(1)\n</script>\n<template><slot :item=\"items[0]\" :first=\"first\" /></template>\n",
            ),
            (
                "Options.vue",
                "<script lang=\"ts\">\nexport default {\n  props: { label: String },\n  data() { return { n: \
                             1 } },\n}\n</script>\n<template>{{ n.toFixed() }}</template>\n",
            ),
        ];
        assert_eq!(problems(&files), expected, "{script}");
    }
    for (name, source, expected) in [
        (
            "Generic.vue",
            "/*|*/<script setup lang=\"ts\" generic=\"T extends { id: number }\">\nimport { ref } from \
                         'vue'\nconst { items } = defineProps<{ items: T[] }>()\nconst n = ref(1)\n</script>\n\
                         <template>{{ items[0].id.nope }}{{ n.nope }}</template>\n",
            vec!["2339 nope", "2339 nope"],
        ),
        (
            "Options.vue",
            "/*|*/<script lang=\"ts\">\nimport Child from './Child.vue'\nexport default {\n  components: { \
                         Child },\n  data() { return { n: 1 } },\n}\n</script>\n<template>{{ n.nope }}<Child \
                         /></template>\n",
            vec!["2339 nope", "2345 Child"],
        ),
        // The other script comes first, wherever it is written.
        (
            "Two.vue",
            "/*|*/<script setup lang=\"ts\">\ncreate().nope\n</script>\n<script lang=\"ts\">\nexport const create = \
             () => ({ a: 1 })\n</script>\n",
            vec!["2339 nope"],
        ),
        // Properties whose type depends on a parameter.
        (
            "Spread.vue",
            "/*|*/<script setup lang=\"ts\" generic=\"T\">\nconst props = withDefaults(defineProps<{ value: T; \
             as?: string }>(), { as: 'a' })\n</script>\n<template><p v-bind=\"{ ...props, id: props.as.nope \
             }\">{{ as.length }}</p></template>\n",
            vec!["2339 nope"],
        ),
        (
            "Events.vue",
            "/*|*/<script setup lang=\"ts\">\nimport A from './Emits.vue'\nimport B from './Emits2.vue'\nconst \
             list = { a: 1 }\nconst key: string = 'a'\n</script>\n<template><A @update:start-value=\"(id) => \
             id.nope\" /><component :is=\"key ? A : B\" @update:start-value=\"(id) => id.nope\" \
             />{{ list[key as keyof typeof list].nope }}</template>\n",
            vec!["2339 nope", "2339 nope", "2339 nope"],
        ),
        (
            "Plain.vue",
            "/*|*/<script setup>\nconst a = 1\na.nope\n</script>\n<template>{{ a.nope }}</template>\n",
            vec![],
        ),
    ] {
        let emits = "<script setup lang=\"ts\">\ndefineEmits<{ 'update:startValue': [id: number] }>()\n</script>\n";
        let files =
            [(name, source), ("Child.vue", CHILD), ("Emits.vue", emits), ("Emits2.vue", emits)];
        assert_eq!(problems(&files), expected, "{source}");
    }
}

#[test]
fn names_connect_script_and_template() {
    let app = "<script setup lang=\"ts\">\nimport { ref } from 'vue'\nimport Child from './Child.vue'\nconst \
               /*|*/count = ref(1)\ncount.value\n</script>\n<template>\n  <Child :title=\"`${count}`\">{{ { count } \
               }}</Child>\n</template>\n";
    let project = project(&[("App.vue", app), ("Child.vue", CHILD)]);
    let edit: lsproto::WorkspaceEdit =
        project.typed(Method::TEXT_DOCUMENT_RENAME, r#","newName":"total""#);
    let expected = app
        .replace("/*|*/", "")
        .replace("{ count }", "{ count: total }")
        .replace("count =", "total =")
        .replace("count.value", "total.value")
        .replace("${count}", "${total}");
    assert_eq!(project.apply(edit), [("App.vue".to_string(), expected)]);
    project.close();
}

#[test]
fn rename_at_start_of_interpolation() {
    for usage in ["{{ /*|*/count }}", "{{/*|*/count}}", "{{\n  /*|*/count\n}}"] {
        let source = format!(
            "<script setup lang=\"ts\">const count = 1;</script>\n<template>{usage}</template>\n"
        );
        let project = project(&[("App.vue", &source)]);
        let prepared: lsproto::PrepareRenamePlaceholder =
            project.typed(Method::TEXT_DOCUMENT_PREPARE_RENAME, "");
        assert_eq!(prepared.placeholder, "count");
        let edit: lsproto::WorkspaceEdit =
            project.typed(Method::TEXT_DOCUMENT_RENAME, r#","newName":"total""#);
        let expected = source.replace("/*|*/", "").replace("count", "total");
        assert_eq!(project.apply(edit), [("App.vue".to_string(), expected)]);
        project.close();
    }
}

#[test]
fn rename_keeps_kebab_case() {
    let files = [
        (
            "MyItem.vue",
            "<script setup lang=\"ts\">\ndefineProps<{ my/*|*/Title: string }>()\n</script>\n<template>{{ myTitle \
             }}</template>\n",
        ),
        (
            "App.vue",
            "<script setup lang=\"ts\">\nimport MyItem from './MyItem.vue'\n</script>\n<template>\n<my-item \
             my-title=\"a\"></my-item><MyItem :myTitle=\"'a'\" />\n</template>\n",
        ),
    ];
    let project = project(&files);
    let edit: lsproto::WorkspaceEdit =
        project.typed(Method::TEXT_DOCUMENT_RENAME, r#","newName":"newName""#);
    let mut expected: Vec<(String, String)> = files
        .iter()
        .map(|(name, text)| {
            let text = text.replace("/*|*/", "").replace("myTitle", "newName");
            ((*name).to_string(), text.replace("my-title", "new-name"))
        })
        .collect();
    expected.sort();
    assert_eq!(project.apply(edit), expected);
    project.close();

    let app = files[1].1.replace("import MyItem", "import My/*|*/Item");
    let project = super::vue_test::project(&[("App.vue", &app), ("MyItem.vue", CHILD)]);
    let edit: lsproto::WorkspaceEdit =
        project.typed(Method::TEXT_DOCUMENT_RENAME, r#","newName":"OtherName""#);
    let expected = app
        .replace("/*|*/", "")
        .replace("import MyItem", "import OtherName")
        .replace("<MyItem", "<OtherName")
        .replace("my-item", "other-name");
    assert_eq!(project.apply(edit), [("App.vue".to_string(), expected)]);
    project.close();
}

#[test]
fn a_bar_is_an_operator() {
    for (template, expected) in [
        ("<p :title=\"flags | other\" />{{ (flags | other).toFixed() }}/*|*/", vec![]),
        (
            "<p :title=\"flags as string | undefined\" />/*|*/",
            vec!["2352 flags as string | undefined"],
        ),
        ("{{ flags | nope }}/*|*/", vec!["2339 nope"]),
    ] {
        let source = in_template("const flags = 1\nconst other = 2", template);
        assert_eq!(problems(&[("App.vue", &source)]), expected, "{template}");
    }
}

#[test]
fn events_of_an_interface_with_calls() {
    let child = "<script setup lang=\"ts\">
interface Emits { (e: 'update', id: number): void; (e: 'close'): void }
const emit = defineEmits<Emits>()
</script>
<template><p @click=\"emit('close')\" /></template>";
    let source = "<script setup lang=\"ts\">
import Row from './Row.vue'
</script>
<template><Row @update=\"id => id./*|*/nope\" @close=\"() => {}\" /></template>";
    assert_eq!(problems(&[("App.vue", source), ("Row.vue", child)]), ["2339 nope"]);
}

#[test]
fn definition_of_a_global_component() {
    let source = "<template><Keep/*|*/Alive /></template>\n";
    let project = project(&[("App.vue", source)]);
    let response: lsproto::DefinitionResponse = project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
    assert_eq!(project.show(response.locations), ["node_modules/vue/index.d.ts:40:KeepAlive"]);
    project.close();
}

#[test]
fn go_to_definition() {
    for (app, expected) in [
        (
            "const count = ref(1)\n</script>\n<template>{{ co/*|*/unt }}</template>",
            "App.vue:3:count",
        ),
        ("</script>\n<template><Chi/*|*/ld title=\"a\" /></template>", "Child.vue:1:"),
        ("</script>\n<template><Child ti/*|*/tle=\"a\" /></template>", "Child.vue:2:title"),
        (
            "defineProps<{ label: string }>()\n</script>\n<template>{{ la/*|*/bel }}</template>",
            "App.vue:3:label",
        ),
    ] {
        let source = format!(
            "<script setup lang=\"ts\">\nimport {{ ref }} from 'vue'; import Child from './Child.vue'\n{app}\n"
        );
        let project = project(&[("App.vue", &source), ("Child.vue", CHILD)]);
        let response: lsproto::DefinitionResponse =
            project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
        assert_eq!(project.show(response.locations), [expected], "{app}");
        project.close();
    }
}

#[test]
fn complete_template_expressions() {
    for (template, expected) in [
        ("<p>{{ /*|*/ }}</p>", "count"),
        ("<p>{{ cou/*|*/ }}</p>", "count"),
        ("<p>{{ count.toF/*|*/ }}</p>", "toFixed"),
        ("<p :id=\"/*|*/\" />", "count"),
        ("<Child :ti/*|*/ />", ":title"),
    ] {
        let source = in_template(
            "import { ref } from 'vue'\nimport Child from './Child.vue'\nconst count = ref(1)",
            template,
        )
        .replacen("/*|*/", "", 1);
        let project = project(&[("App.vue", &source), ("Child.vue", CHILD)]);
        let response: lsproto::CompletionResponse =
            project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
        let labels: Vec<String> = response
            .list
            .map_or_else(Vec::new, |list| list.items.into_iter().map(|item| item.label).collect());
        assert!(labels.iter().any(|label| label == expected), "{template}: {labels:?}");
        project.close();
    }
}
