use web_mapper::vue::generate;

/// Every mapped range must be in both texts, and copied text must be the same in both.
fn check(source: &str) -> String {
    let output = generate("/p/Test.vue", source);
    let map = output.code.span_map();
    assert_eq!(map.validate(&output.code.text, source).map(|e| e.error()), None, "{source}");
    output.code.text
}

#[test]
fn incomplete_files_keep_valid_mappings() {
    let source = "<script setup lang=\"ts\">\nimport A from './A.vue'\nconst { a, b: [c] } = f()\nconst props = \
        defineProps<{ x?: string }>()\n</script>\n<template>\n  <A v-for=\"(i, k) in list\" :key=\"i.é\" v-if=\"a\" \
        @click=\"c = $event; del({ a })\" v-model:my-title.trim=\"b\"><template #x=\"{ y = a }\">{{ y | }}</template>\
        </A>\n  <p v-else :class=\"[a, `${c}`]\" class='k\"' :b>{{ x => x + a }}</p>\n</template>\n<style>\na { color: \
        v-bind(c); b: v-bind('a.b') }\n</style>\n";
    check(source);
    for (i, _) in source.char_indices() {
        check(&source[..i]);
        check(&source[i..]);
        let next = i + source[i..].chars().next().unwrap().len_utf8();
        check(&format!("{}{}", &source[..i], &source[next..]));
    }
}
