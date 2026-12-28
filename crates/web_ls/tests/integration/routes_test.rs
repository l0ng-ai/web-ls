use tsrs_lsproto::{self as lsproto, Method};

use crate::harness::Project;

const NEXT: &[(&str, &str)] = &[
    ("package.json", r#"{"dependencies":{"next":"16"}}"#),
    ("app/page.tsx", "export {}\n"),
    ("app/(shop)/cart/page.tsx", "export {}\n"),
    ("app/users/[id]/page.tsx", "export {}\n"),
    ("app/users/new/page.tsx", "export {}\n"),
    ("app/docs/[...slug]/page.mdx", ""),
    ("app/users/layout.tsx", "export {}\n"),
    ("app/_lib/page.tsx", "export {}\n"),
];
const NUXT: &[(&str, &str)] = &[
    ("package.json", r#"{"dependencies":{"nuxt":"4"}}"#),
    ("app/pages/index.vue", "<template />\n"),
    ("app/pages/users/[id].vue", "<template />\n"),
];
const KIT: &[(&str, &str)] = &[
    ("package.json", r#"{"devDependencies":{"@sveltejs/kit":"2"}}"#),
    ("src/routes/+page.svelte", "a\n"),
    ("src/routes/(app)/users/[id]/+page.svelte", "a\n"),
    ("src/routes/users/+server.ts", "export {}\n"),
];
const ASTRO: &[(&str, &str)] = &[
    ("package.json", r#"{"dependencies":{"astro":"5"}}"#),
    ("src/pages/index.astro", "a\n"),
    ("src/pages/blog/[slug].astro", "a\n"),
    ("src/pages/about.md", "a\n"),
];

fn project(files: &[(&str, &str)], name: &str, source: &str) -> Project {
    let mut all = vec![(name, source)];
    all.extend_from_slice(files);
    Project::new(&all)
}

#[test]
fn complete_links() {
    let next = ["/", "/cart", "/docs/[...slug]", "/users/[id]", "/users/new"].as_slice();
    for (files, name, source, expected) in [
        (NEXT, "app/a.tsx", "const a = <a href=\"/*|*/\" />", next),
        (NEXT, "app/a.tsx", "const a = <a href={'/us/*|*/'} />", next),
        (NEXT, "app/a.ts", "declare const router: any\nrouter.push('/*|*/')", next),
        (
            NUXT,
            "app/A.vue",
            "<template><NuxtLink to=\"/*|*/\" /></template>\n",
            &["/", "/users/[id]"],
        ),
        (
            NUXT,
            "app/A.vue",
            "<template><NuxtLink :to=\"'/*|*/'\" /></template>\n",
            &["/", "/users/[id]"],
        ),
        (KIT, "src/A.svelte", "<a href=\"/*|*/\">a</a>\n", &["/", "/users/[id]"]),
        (ASTRO, "src/A.astro", "<a href=\"/*|*/\">a</a>\n", &["/", "/about", "/blog/[slug]"]),
    ] {
        let project = project(files, name, source);
        let response: lsproto::CompletionResponse =
            project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
        project.close();
        let labels: Vec<String> =
            response.list.unwrap().items.into_iter().map(|item| item.label).collect();
        assert_eq!(labels, expected, "{name}: {source}");
    }
}

#[test]
fn go_to_page() {
    for (files, name, source, expected) in [
        (
            NEXT,
            "app/a.tsx",
            "const a = <a href=\"/ca/*|*/rt?x=1\" />",
            "app/(shop)/cart/page.tsx:1:",
        ),
        (
            NEXT,
            "app/a.tsx",
            "const a = <a href=\"/users/ne/*|*/w\" />",
            "app/users/new/page.tsx:1:",
        ),
        (NEXT, "app/a.tsx", "const a = <a href=\"/users//*|*/7\" />", "app/users/[id]/page.tsx:1:"),
        (
            NEXT,
            "app/a.tsx",
            "const a = <a href=\"/docs/a//*|*/b\" />",
            "app/docs/[...slug]/page.mdx:1:",
        ),
        (
            KIT,
            "src/A.svelte",
            "<a href=\"/users//*|*/7\">a</a>\n",
            "src/routes/(app)/users/[id]/+page.svelte:1:",
        ),
        (ASTRO, "src/A.astro", "<a href=\"/ab/*|*/out\">a</a>\n", "src/pages/about.md:1:"),
    ] {
        let project = project(files, name, source);
        let response: lsproto::DefinitionResponse =
            project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
        assert_eq!(project.show(response.locations), [expected], "{source}");
        project.close();
    }
    // Other strings, and projects without pages.
    for (files, source) in [
        (NEXT, "const a = '/ca/*|*/rt'"),
        (NEXT, "const a = <a href=\"/no/*|*/thing\" />"),
        (&[][..], "const a = <a href=\"/ca/*|*/rt\" />"),
    ] {
        let project = project(files, "app/a.tsx", source);
        let response: lsproto::DefinitionResponse =
            project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
        assert!(project.show(response.locations).is_empty(), "{source}");
        project.close();
    }
}
