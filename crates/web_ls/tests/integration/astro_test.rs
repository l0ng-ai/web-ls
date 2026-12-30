use tsrs_lsproto::{self as lsproto, Method};

use crate::harness::Project;
use crate::vue_test::{CONFIG, errors};

const ASTRO: &str = "declare module \"astro\" {
  export interface AstroGlobal<P, S> { props: P; url: URL; self: S; redirect(path: string): Response }
}
declare module \"astro/jsx-runtime\" {
  export namespace JSX {
    interface IntrinsicAttributes { slot?: string; children?: any; [name: `client:${string}`]: any }
    interface HTMLAttributes { id?: string; children?: any; [name: `${string}:${string}`]: any }
    interface IntrinsicElements { p: HTMLAttributes; br: HTMLAttributes; img: HTMLAttributes; slot: HTMLAttributes; script: any; style: any }
  }
}
";
const CARD: &str = "---
interface Props { title: string; count?: number }
const { title, count = 1 } = Astro.props
if (!title) return Astro.redirect('/')
---
<!doctype html><!-- it's -->
<p id={title}>it's {count > 1 && <br><img>}{[1].map((n) => <p>{n + count}</p>)}</p><slot />
<style>p { color: red }</style><script>if (1 < 2) {}</script>
";

fn project(files: &[(&str, &str)]) -> Project {
    let mut all = vec![("astro.d.ts", ASTRO), ("tsconfig.json", CONFIG), ("Card.astro", CARD)];
    all.extend_from_slice(files);
    Project::new(&all)
}

#[test]
fn template_types() {
    let marked = format!("/*|*/{CARD}");
    assert_eq!(errors(project(&[("Card2.astro", &marked)])), Vec::<String>::new());
    for (template, expected) in [
        ("<Card title={1} />", vec!["2322 title"]),
        ("<Card />", vec!["2322 Card"]),
        ("<Card title=\"a\" client:load>x</Card>", vec![]),
        (
            "<p id={1}>{user.name}{user && <b>{user.name.nope}</b>}</p>",
            vec!["2322 id", "18047 user", "2339 nope"],
        ),
        ("<p @click=\"x\" {id}>{Astro.url.nope}{missing}</p>", vec!["2339 nope", "2304 missing"]),
    ] {
        let source = format!(
            "/*|*/---\nimport Card from './Card.astro'\nconst id = 'a'\nconst user = Math.random() > 1 ? {{ name: '' \
             }} : null\n---\n{template}\n"
        );
        let mut found = errors(project(&[("index.astro", &source)]));
        // The test's types have no element for it.
        found.retain(|error| !error.ends_with(" b") && !error.ends_with("<b>"));
        assert_eq!(found, expected, "{template}");
    }
}

#[test]
fn rename_expands_shorthand_attributes() {
    let source = "---\nconst /*|*/id = 'a'\n---\n<p {id}>{id}</p>\n";
    let project = project(&[("index.astro", source)]);
    let edit: lsproto::WorkspaceEdit =
        project.typed(Method::TEXT_DOCUMENT_RENAME, r#","newName":"key""#);
    let expected = "---\nconst key = 'a'\n---\n<p id={key}>{key}</p>\n";
    assert_eq!(project.apply(edit), [("index.astro".to_string(), expected.to_string())]);
    project.close();
}

#[test]
fn local_props_without_astro_types() {
    let source = "---\ninterface Props { title: string }\n---\n<h1>{Astro.props.ti/*|*/}</h1>";
    let project = Project::new(&[("tsconfig.json", CONFIG), ("Post.astro", source)]);
    let response: lsproto::CompletionResponse = project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
    project.close();
    assert!(response.list.is_some_and(|list| list.items.iter().any(|item| item.label == "title")));
}

#[test]
fn go_to_definition() {
    for (template, expected) in [
        ("<Ca/*|*/rd title=\"a\" />", "Card.astro:1:"),
        ("<Card ti/*|*/tle=\"a\" />", "Card.astro:2:title"),
        ("{Astro.pro/*|*/ps}", "astro.d.ts:2:props"),
    ] {
        let source = format!("---\nimport Card from './Card.astro'\n---\n{template}\n");
        let project = project(&[("index.astro", &source)]);
        let response: lsproto::DefinitionResponse =
            project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
        assert_eq!(project.show(response.locations), [expected], "{template}");
        project.close();
    }
}
