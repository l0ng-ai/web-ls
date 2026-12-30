//! Files as they are while being written.

use web_mapper::generate;

/// Every mapped range must be in both texts, and copied text must be the same in both.
fn check(file_name: &str, source: &str) {
    let output = generate(file_name, source).unwrap();
    let map = output.code.span_map();
    assert_eq!(map.validate(&output.code.text, source).map(|e| e.error()), None, "{source}");
}

/// Checks the source cut off at each place, from both sides, and without each of its characters.
fn check_parts(file_name: &str, source: &str) {
    check(file_name, source);
    for (i, c) in source.char_indices() {
        check(file_name, &source[..i]);
        check(file_name, &source[i..]);
        check(file_name, &format!("{}{}", &source[..i], &source[i + c.len_utf8()..]));
    }
}

#[test]
fn vue() {
    check_parts(
        "/p/Test.vue",
        "<script setup lang=\"ts\">\nimport A from './A.vue'\nconst { a, b: [c] } = f()\nconst props = \
        defineProps<{ x?: string }>()\n</script>\n<template>\n  <A v-for=\"(i, k) in list\" :key=\"i.é\" v-if=\"a\" \
        @click=\"c = $event; del({ a })\" v-model:my-title.trim=\"b\"><template #x=\"{ y = a }\">{{ y | }}</template>\
        </A>\n  <p v-else :class=\"[a, `${c}`]\" class='k\"' :b>{{ x => x + a }}</p>\n</template>\n<style>\na { color: \
        v-bind(c); b: v-bind('a.b') }\n</style>\n",
    );
}

#[test]
fn svelte() {
    check_parts(
        "/p/Test.svelte",
        "<script module>export const q = 1</script>\n<script lang=\"ts\" generics=\"T\">\nimport A from './A.svelte'\n\
        let { a = $bindable(1), ...rest }: { a: T } = $props()\nexport let c = 1, d;\n$: e = $c + 1\n</script>\n\
        <!-- é -->{#if a}<p class=\"a {b} c\" on:click|once={() => d++} {...rest} {c} bind:this={el}>é {a}</p>\n\
        {:else if $c}{@const x = 1}{:else}<A.B bind:c let:item={i} style:color=\"r\">{#snippet s(x, y = 1)}{x}\
        {/snippet}</A.B>{/if}\n{#each [1] as { x }, i (x.k)}{@html `${x}`}{:else}<br>{/each}{#await p then v}{v}\
        {:catch e}{e}{/await}\n{#key a}<svelte:window onkeydown='{f}' />{/key}{@render s?.(a)}\n",
    );
}

#[test]
fn astro() {
    check_parts(
        "/p/Test.astro",
        "---\nimport A from './A.astro'\ninterface Props { a: string }\nconst { a } = Astro.props\nif (!a) return \
        Astro.redirect('/')\n---\n<!doctype html>\n<!-- é --><html {a} {...b} class:list={[a, { b }]} @click=\"x\" d=e \
        f=`${a}`>\n<br><img src=\"a\"> it's } > {a && <A client:load b={<b>'</b>}>é</A><i />} {/* c */}{// d\n}\
        {[1].map((x) => { return <li>{x < 2}</li> })}<style>a { b: c }</style><script>if (a < b) {}</script></html>\n",
    );
}

#[test]
fn angular() {
    check_parts(
        "/p/a.component.html",
        "<!-- é --><p *ngIf=\"a | async as b; else c\" [x]=\"{ a: (b | date: 'é') }\" (keyup.enter)=\"d = $event; \
        f()\" #r>{{ a ? b : c | slice: 0:(e | x) }}</p>\n<ng-template #c let-i=\"index\"><li *ngFor=\"let q of qs; \
        trackBy: t; index as i\" title=\"a {{ q }} b\" [(m)]=\"n\">{{ i }}</li></ng-template>\n@if (a; as z) { {{ z }} \
        } @else if (b) { x@y.z } @else { <br> }\n@for (u of us; track u.id; let k = $index, l = $last) { {{ k }} } \
        @empty { 0 }\n@switch (s) { @case (1) { a } @default { b } }\n@let v = a['x'] || b; {{ { é: [a ? b | c : d, `|${e | f: 'é\\é'}`] } | g }} @defer (when v) { {{ v }} } \
        @placeholder { }\n",
    );
    for source in [
        format!("{{{{ {}a | b{} }}}}", "(".repeat(1000), ")".repeat(1000)),
        format!("{{{{ a{} }}}}", " | b".repeat(1000)),
        format!("{{{{ {}a | b }}}}", "a ? b : ".repeat(1000)),
    ] {
        check("/p/a.component.html", &source);
    }
}
