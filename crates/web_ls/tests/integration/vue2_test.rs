//! Version 2 of Vue, whose types and templates differ.

use tsrs_lsproto::{self as lsproto, Method};

use crate::harness::Project;
use crate::vue_test::{CONFIG, errors};

const CHILD: &str = "<template><p /></template>
<script lang=\"ts\">
import Vue from 'vue'
export default Vue.extend({ props: ['title'] })
</script>
";

fn project(template: &str) -> Project {
    let source = format!(
        "<template><div>{template}</div></template>
<script lang=\"ts\">
import Vue from 'vue'
import Child from './Child.vue'
export default Vue.extend({{
  components: {{ Child }},
  filters: {{ money(value: number, sign: string) {{ return sign + value }} }},
  data() {{ return {{ count: 1, text: 'a' }} }},
}})
</script>
"
    );
    Project::new(&[
        ("node_modules/vue/index.d.ts", include_str!("vue2.d.ts")),
        ("tsconfig.json", CONFIG),
        ("Child.vue", CHILD),
        ("App.vue", &source),
    ])
}

#[test]
fn template_types() {
    for (template, expected) in [
        ("{{ count | money('$') }}/*|*/", vec![]),
        ("{{ count | money('$') | upper }}<p :title=\"text | other(1, 2)\" />/*|*/", vec![]),
        ("{{ text | money('$') }}/*|*/", vec!["2345 text"]),
        ("{{ nope | upper }}/*|*/", vec!["2339 nope"]),
        ("{{ count || text }}/*|*/", vec![]),
        (
            "<Child><p slot=\"a\" slot-scope=\"{ row }\" v-if=\"row.a\">{{ row.b }}</p></Child>/*|*/",
            vec![],
        ),
        ("<Child><template scope=\"own\">{{ own.b }}</template></Child>/*|*/", vec![]),
        ("<Child title=\"a\" @pick=\"n => (text = n)\" @done=\"count++\" />/*|*/", vec![]),
        ("{{ row }}/*|*/", vec!["2339 row"]),
    ] {
        assert_eq!(errors(project(template)), expected, "{template}");
    }
}

#[test]
fn definition_of_a_filter() {
    let project = project("{{ count | mo/*|*/ney('$') }}");
    let response: lsproto::DefinitionResponse = project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
    assert_eq!(project.show(response.locations), ["App.vue:7:money"]);
    project.close();
}

#[test]
fn completion_of_filters() {
    let project = project("{{ count | /*|*/ }}");
    let response: lsproto::CompletionResponse = project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
    project.close();
    let items = response.list.map(|list| list.items).or(response.items).unwrap_or_default();
    let labels: Vec<_> = items.iter().take(20).map(|item| &item.label).collect();
    assert!(items.iter().any(|item| item.label == "money"), "{labels:?}");
}

#[test]
fn class_components() {
    let row = "<template><p>{{ size.nope }}</p></template>
<script lang=\"ts\">
import Vue from 'vue'
function Component(options: any) { return (target: any) => {} }
@Component({ name: 'Row' })
export default class extends Vue {
  private size = 1
  public reset() {}
}
</script>
";
    let page = "<template><Row v-if=\"isOpen\" @done=\"clo/*|*/se\" />{{ count | twice }}{{ nope }}</template>
<script lang=\"ts\">
import Vue from 'vue'
import Row from './Row.vue'
function Component(options: any) { return (target: any) => {} }
@Component({ components: { Row }, filters: { twice(value: number) { return value * 2 } } })
export default class Page extends Vue {
  private isOpen = false
  protected count = 1
  private close() { ({} as Row).reset() }
}
</script>
";
    let config = CONFIG.replacen("\"strict\"", "\"experimentalDecorators\": true, \"strict\"", 1);
    let project = |page: &str, row: &str| {
        Project::new(&[
            ("node_modules/vue/index.d.ts", include_str!("vue2.d.ts")),
            ("tsconfig.json", &config),
            ("Row.vue", row),
            ("Page.vue", page),
        ])
    };
    assert_eq!(errors(project(page, &row.replace(".nope", ""))), ["2339 nope"]);
    let unmarked = page.replace("/*|*/", "");
    assert_eq!(errors(project(&unmarked, &format!("{row}/*|*/"))), ["2339 nope"]);
    let project = project(page, row);
    let response: lsproto::DefinitionResponse = project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
    assert_eq!(project.show(response.locations), ["Page.vue:10:close"]);
    project.close();
}

#[test]
fn jsx_in_a_script_without_a_language() {
    let source = "<script>
export default { render() { return <p class={['a']}>{this.a}</p> } }
</script>/*|*/
";
    assert_eq!(
        errors(Project::new(&[("tsconfig.json", CONFIG), ("App.vue", source)])),
        Vec::<String>::new()
    );
}
