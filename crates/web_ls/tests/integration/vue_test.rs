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
    let result = current_errors(&project);
    project.close();
    result
}

pub fn current_errors(project: &Project) -> Vec<String> {
    let report: lsproto::RelatedFullDocumentDiagnosticReport =
        project.typed(Method::TEXT_DOCUMENT_DIAGNOSTIC, "");
    report
        .items
        .iter()
        .filter(|item| item.severity == Some(lsproto::DiagnosticSeverity::ERROR))
        .map(|item| {
            let code = item.code.as_ref().and_then(|code| code.integer).unwrap_or_default();
            format!("{code} {}", project.marked(item.range))
        })
        .collect()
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
        ("<p>{{ /[(]/.nope }}{{ [/a|b/, /\\)/].nope }}</p>", vec!["2339 nope", "2339 nope"]),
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
        (
            "Computed.vue",
            "/*|*/<script lang=\"ts\">\nimport Child from './Child.vue'\nconst key = 'name'\nexport default {\n  \
                         [key]: 'a',\n  components: { Child },\n  data() { return { n: 1 } },\n}\n</script>\n\
                         <template>{{ n.nope }}<Child /></template>\n",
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
fn template_refs_have_the_type_of_their_element() {
    let generic = "<script setup lang=\"ts\" generic=\"T\">\ndefineProps<{ items: T[] }>()\ndefineExpose({ \
                   first: 1 })\n</script>\n<template><p /></template>\n";
    for (script, template, expected) in [
        (
            "const el = useTemplateRef('el')\nel.value?.align.nope\nel.value.align",
            "<div ref=\"el\" />",
            vec!["2339 nope", "18047 el.value"],
        ),
        (
            "const child = useTemplateRef('child')\nchild.value?.reset().toFixed()\nchild.value?.nope",
            "<Child ref=\"child\" :title=\"child ? 'a' : 'b'\" />",
            vec!["2339 nope"],
        ),
        (
            "const list = useTemplateRef('list')\nlist.value?.first.toFixed()\nlist.value?.nope",
            "<Generic ref=\"list\" :items=\"[1]\" />",
            vec!["2339 nope"],
        ),
        (
            "const rows = useTemplateRef('rows')\nconst items = useTemplateRef('items')\n\
             rows.value?.[0].align.nope\nitems.value?.[0].reset()",
            "<div v-for=\"n in 3\"><p ref=\"rows\" /><Child ref=\"items\" title=\"a\" /></div>",
            vec!["2339 nope", "2531 items.value?.[0]"],
        ),
        (
            "const either = useTemplateRef('either')\neither.value?.hidden\neither.value?.checked",
            "<input v-if=\"either\" ref=\"either\" /><p v-else ref=\"either\" />",
            vec!["2339 checked"],
        ),
        (
            "const el = useTemplateRef<HTMLInputElement>('el')\nel.value?.checked",
            "<p ref=\"el\" />",
            vec![],
        ),
        // The variable is not the component, though its name is one of the tag.
        (
            "import MyChild from './Child.vue'\nconst myChild = useTemplateRef('myChild')\n\
             myChild.value?.reset()\nmyChild.value?.nope",
            "<my-child ref=\"myChild\" title=\"a\" />",
            vec!["2339 nope"],
        ),
        (
            "import MyChild from './Child.vue'\nconst myChild = useTemplateRef('myChild')!\n\
             if (myChild) {\n  const Child = useTemplateRef('a')\n  Child.value\n}",
            "<my-child ref=\"myChild\" title=\"a\" /><Child :title=\"1\" />",
            vec!["2322 title"],
        ),
        (
            "defineProps({ el: { type: Object, default: useTemplateRef('el') } })",
            "<p ref=\"el\" />",
            vec![],
        ),
        (
            "const lost = useTemplateRef('lost')\nlost.value?.align",
            "<p ref=\"other\" />",
            vec!["2339 align"],
        ),
    ] {
        let script = format!(
            "import {{ useTemplateRef }} from 'vue'\nimport Child from './Child.vue'\nimport Generic from \
             './Generic.vue'\n{script}"
        );
        let source = in_template(&script, template);
        let files = [("App.vue", source.as_str()), ("Child.vue", CHILD), ("Generic.vue", generic)];
        assert_eq!(problems(&files), expected, "{script}");
    }
}

#[test]
fn slots_with_the_same_name() {
    let pane = "<script setup lang=\"ts\">\ndefineProps<{ wide?: boolean }>()\n</script>\n<template>/*|*/<slot \
                v-if=\"wide\" name=\"title\" :size=\"1\" /><slot v-else name=\"title\" :size=\"2\" /></template>\n";
    assert_eq!(problems(&[("Pane.vue", pane)]), Vec::<String>::new());
    let source = in_template(
        "import Pane from './Pane.vue'",
        "<Pane><template #title=\"{ size }\">{{ size.nope }}</template></Pane>",
    );
    let pane = pane.replace("/*|*/", "");
    assert_eq!(problems(&[("App.vue", &source), ("Pane.vue", &pane)]), ["2339 nope"]);
}

#[test]
fn required_properties_of_an_object() {
    let card = "<script setup lang=\"ts\">\ndefineProps({\n  user: { type: Object as () => { name: string }, \
                required: true },\n  size: { type: Number, validator: (value) => value !== 1 },\n  \
                title: { type: String, required: true, default: '', description: '' },\n})\n</script>\n\
                <template>/*|*/{{ user.name }}{{ size.toFixed() }}{{ title.length }}</template>\n";
    assert_eq!(problems(&[("Card.vue", card)]), ["18048 size"]);
    let card = card.replace("/*|*/", "");
    for (template, expected) in
        [("<Card :user=\"{ name: 'a' }\" />", vec![]), ("<Card :size=\"1\" />", vec!["2345 Card"])]
    {
        let source = in_template("import Card from './Card.vue'", template);
        assert_eq!(problems(&[("App.vue", &source), ("Card.vue", &card)]), expected, "{template}");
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
        ("<p @click=\"/*|*/\" />", "count"),
        ("<p v-if=\"/*|*/\" />", "count"),
        ("<p v-if=\"cou/*|*/\" />", "count"),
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

#[test]
fn events_named_by_constants() {
    let names = "export const CHANGE = 'change'\n";
    let child = "<script setup lang=\"ts\">\nimport { CHANGE } from './names'\nconst more = ['open', 'close'] as \
                 const\ndefineEmits([CHANGE, 'blur', ...more])\n</script>\n<template>{{ $emit(CHANGE, 1) }}{{ \
                 $emit('blur') }}{{ $emit('close') }}/*|*/{{ $emit('nope') }}</template>\n";
    let files = [("names.ts", names), ("Child.vue", child)];
    assert_eq!(problems(&files), ["2345 'nope'"]);
    let app = in_template(
        "import Child from './Child.vue'",
        "<Child @change=\"(value) => value\" @open=\"() => {}\" /><Child :onChange=\"1\" />",
    );
    let files =
        [("names.ts", names), ("Child.vue", &child.replace("/*|*/", "")), ("App.vue", &app)];
    assert_eq!(problems(&files), ["2322 onChange"]);
    let source = in_template(
        "// @ts-expect-error\nconst emit = defineEmits(['a', LOST])",
        "{{ emit('a') }}",
    );
    assert_eq!(problems(&[("App.vue", &source)]), [""; 0]);
}

#[test]
fn expected_errors_of_unused_variables() {
    let config = CONFIG.replacen("\"strict\"", "\"noUnusedLocals\": true, \"strict\"", 1);
    assert_ne!(config, CONFIG);
    for (script, template, expected) in [
        ("// @ts-expect-error unused\nconst lost = 1", "<p />", vec![]),
        // Another comment can be between, and only one of the names has to be unused.
        (
            "// @ts-expect-error unused\n\n// more\nconst { a, b } = { a: 1, b: 2 }",
            "{{ b }}",
            vec![],
        ),
        (
            "const {\n  // @ts-expect-error unused\n  a,\n  b,\n} = { a: 1, b: 2 }",
            "{{ b }}",
            vec![],
        ),
        // An error for all of the names is where the pattern starts.
        (
            "const {\n  // @ts-expect-error\n  a,\n  b,\n} = { a: 1, b: 2 }",
            "<p />",
            vec!["6198 {\n  // @ts-expect-error\n  a,\n  b,\n}", "2578 // @ts-expect-error"],
        ),
        ("// @ts-expect-error unused\nconst {\n  a,\n  b,\n} = { a: 1, b: 2 }", "<p />", vec![]),
        (
            "const Child = (p: { fooBar: string }) => p.fooBar\n// @ts-expect-error\nconst fooBar = 1",
            "<Child :foo-bar />",
            vec!["2322 foo-bar", "2578 // @ts-expect-error"],
        ),
        (
            "// @ts-expect-error\nconst used = 1",
            "{{ used.toFixed() }}",
            vec!["2578 // @ts-expect-error"],
        ),
        (
            "// @ts-expect-error\nconst used = 1",
            "{{ used.nope }}",
            vec!["2339 nope", "2578 // @ts-expect-error"],
        ),
        (
            "// @ts-expect-error\nconst used = 1\nused.toFixed()",
            "<p />",
            vec!["2578 // @ts-expect-error"],
        ),
        (
            "// @ts-expect-error\nconst vFocus = {}",
            "<p v-focus />",
            vec!["2578 // @ts-expect-error"],
        ),
        (
            "// @ts-expect-error\nconst side = 'a'",
            "<p v-focus:[side] />",
            vec!["2578 // @ts-expect-error"],
        ),
        (
            "// @ts-expect-error\nconst side = 'a'",
            "<slot :name=\"side\" />",
            vec!["2578 // @ts-expect-error"],
        ),
        (
            "// @ts-expect-error\nconst name = 'a'",
            "<slot :name />",
            vec!["2578 // @ts-expect-error"],
        ),
        (
            "import Child from './Child.vue'\n// @ts-expect-error\nconst side = 'a'",
            "<Child title=\"a\"><template #[side] /></Child>",
            vec!["2578 // @ts-expect-error"],
        ),
        (
            "// @ts-expect-error\nconst emit = defineEmits<{ a: [] }>()",
            "<p />",
            vec!["2578 // @ts-expect-error"],
        ),
        (
            "// @ts-expect-error\nimport Child from './Child.vue'",
            "<Child title=\"a\" />",
            vec!["2578 // @ts-expect-error"],
        ),
    ] {
        let source = in_template(script, template);
        let files =
            [VUE, ("tsconfig.json", config.as_str()), ("App.vue", &source), ("Child.vue", CHILD)];
        assert_eq!(errors(Project::new(&files)), expected, "{script} {template}");
    }
    let source = in_template("// @ts-expect-error\nconst lost = 1", "<p />");
    assert_eq!(problems(&[("App.vue", &source)]), ["2578 // @ts-expect-error"]);
}

#[test]
fn css_modules() {
    let config = CONFIG.replacen(
        "\"strict\"",
        "\"noPropertyAccessFromIndexSignature\": true, \"strict\"",
        1,
    );
    assert_ne!(config, CONFIG);
    for (template, style, expected) in [
        ("{{ $style.red.length }}{{ $style.red.nope }}", "<style module>", vec!["2339 nope"]),
        (
            "{{ $style.inner.length }}{{ $style['a-b'].length }}",
            "<style module lang=\"scss\">",
            vec![],
        ),
        // As in vue-tsc, a class that is not there is an error only with this option.
        ("{{ $style.lost }}{{ $style['lost'] }}", "<style module>", vec!["4111 lost"]),
        ("{{ $style.other }}", "<style module>", vec!["4111 other"]),
        ("{{ box.red.length }}{{ $style.red }}", "<style module=\"box\">", vec!["2339 $style"]),
        ("{{ $style.red }}", "<style>", vec!["2339 $style"]),
        (
            "<Child :title=\"$style.red\" /><Child :title=\"$style\" />",
            "<style module>",
            vec!["2322 title"],
        ),
    ] {
        let source = format!(
            "{}{style}\n.red {{ .inner {{ color: red }} }}\n.a-b {{ composes: other from global }}\n.red {{ top: 0 }}\n</style>\n",
            in_template("import Child from './Child.vue'", template)
        );
        let files =
            [VUE, ("tsconfig.json", config.as_str()), ("App.vue", &source), ("Child.vue", CHILD)];
        assert_eq!(errors(Project::new(&files)), expected, "{template} {style}");
    }
}

#[test]
fn text_that_is_not_code() {
    for (template, expected) in [
        ("<p @click.stop=\"\" /><p @click=\" \" /><p v-on=\"\" /><p @[name]=\"\" />", vec![]),
        ("<p v-if=\"\" /><p v-show=\"\" /><p v-html=\"\" /><p v-focus=\"\" />", vec![]),
        ("<input v-model=\"\"><p v-for=\"\" /><p v-for=\"a in \" /><component :is=\"\" />", vec![]),
        ("{{ }}{{}}{{ /* later */ }}{{ // later\n }}", vec![]),
        ("<p v-if=\"/* later */\" @click=\"name.length; name.nope\" />", vec!["2339 nope"]),
        ("<p @click=\"/* later */\" />", vec![]),
        // A property without a value is an error in Vue.
        ("<p :id=\"\" />", vec!["1003 "]),
        ("<p v-bind=\"\" />", vec!["1003 "]),
        ("<p :id=\"// its name\r'a'\" />", vec![]),
        ("<template v-for=\"n in [1]\" :key=\"8 | n\"><p /></template>", vec![]),
        ("<Child v-model:title=\"\" />", vec!["1003 "]),
        ("<template :key=\"\"><p /></template>", vec!["1003 "]),
        ("<p :[]=\"1\" />", vec!["1003 "]),
        ("<twemoji:sleeping-face /><x:y :z=\"nope\"></x:y>", vec!["2339 nope"]),
        ("<Child title=\"a\" x:y=\"1\" :x:z=\"nope\" />", vec!["2339 nope"]),
        ("<label :for /><p :title :default />", vec!["2339 title"]),
        ("<label :class />", vec!["2339 class"]),
    ] {
        let source = in_template(
            "import Child from './Child.vue'\ndefineProps<{ for: string; default: string; name: string }>()",
            template,
        );
        let files = [("App.vue", source.as_str()), ("Child.vue", CHILD)];
        assert_eq!(problems(&files), expected, "{template}");
    }
}

#[test]
fn global_components_without_index_signatures() {
    let config = CONFIG.replacen(
        "\"strict\"",
        "\"noPropertyAccessFromIndexSignature\": true, \"strict\"",
        1,
    );
    assert_ne!(config, CONFIG);
    let source = in_template("", "<RouterView />");
    let files = [VUE, ("tsconfig.json", config.as_str()), ("App.vue", &source)];
    assert_eq!(errors(Project::new(&files)), Vec::<String>::new());
}

#[test]
fn components_that_are_functions() {
    for (template, expected) in [
        (
            "<component :is=\"icon\" title=\"a\" /><component :is=\"icon\" /><icon title=\"a\" />",
            vec![],
        ),
        ("<component :is=\"() => 'a'\" title=\"a\" />", vec![]),
        ("<component :is=\"sized\" :size=\"1\" />", vec![]),
        ("<component :is=\"sized\" size=\"a\" />", vec!["2322 size"]),
        ("<component :is=\"sized\" />", vec!["2741 component"]),
        ("<sized size=\"a\" />", vec!["2322 size"]),
        ("<component :is=\"Child\" :title=\"1\" />", vec!["2322 title"]),
        ("<component :is=\"icon\" :title=\"nope\" />", vec!["2339 nope"]),
    ] {
        let script = "import Child from './Child.vue'\nconst icon = () => 'a'\nconst sized = (props: { size: number \
                      }) => props.size";
        let source = in_template(script, template);
        assert_eq!(problems(&[("App.vue", &source), ("Child.vue", CHILD)]), expected, "{template}");
    }
}

#[test]
fn classes_before_an_object_with_others() {
    for (template, expected) in [
        (
            "<p class=\"x\" v-bind=\"all\" /><Child title=\"a\" :class=\"1\" style=\"top: 0\" v-bind=\"all\" />",
            vec![],
        ),
        ("<p id=\"x\" v-bind=\"all\" />", vec!["2783 id=\"x"]),
        ("<p :class=\"nope\" v-bind=\"all\" />", vec!["2339 nope"]),
    ] {
        let script =
            "import Child from './Child.vue'\nconst all = { class: 'a', style: 'b', id: 'c' }";
        let source = in_template(script, template);
        assert_eq!(problems(&[("App.vue", &source), ("Child.vue", CHILD)]), expected, "{template}");
    }
}

#[test]
fn models_with_a_default() {
    let model = in_template("const open = defineModel({ default: false })", "{{ open }}");
    for (template, expected) in [
        (
            "<Model v-model=\"on\" /><Model :model-value=\"on\" @update:model-value=\"(v: boolean) => v\" />",
            vec![],
        ),
        ("<Model :model-value=\"1\" />", vec!["2322 model-value"]),
    ] {
        let script =
            "import { ref } from 'vue'\nimport Model from './Model.vue'\nconst on = ref(false)";
        let source = in_template(script, template);
        assert_eq!(
            problems(&[("Model.vue", &model), ("App.vue", &source)]),
            expected,
            "{template}"
        );
    }
    let source = in_template("const open = defineModel({ ['default']: false })", "{{ open.nope }}");
    assert_eq!(problems(&[("App.vue", &source)]), ["2339 nope"]);
}
