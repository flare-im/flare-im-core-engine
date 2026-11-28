use super::*;

#[test]
fn search_collapses_space() {
    assert_eq!(normalize_for_search("  Hello   World\n\t"), "hello world");
}

#[test]
fn search_folds_compatibility_forms() {
    // 全角字母和数字、表意空格、连字、带圈数字、单位符号都折成基本形式。
    assert_eq!(normalize_for_search("ＡＢＣ\u{3000}１２３"), "abc 123");
    assert_eq!(
        normalize_for_search("\u{fb01}le \u{2460} \u{338f}"),
        "file 1 kg"
    );
    // 组合字符合成，分解形式和预组合形式检索到同一个串。
    assert_eq!(
        normalize_for_search("cafe\u{301}"),
        normalize_for_search("caf\u{e9}")
    );
}
