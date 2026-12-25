//! 番茄 awesome-font PUA 字体解密。
//!
//! 映射表只由离线生成器从官方 WOFF2 的 cmap 重新生成（见
//! [`crate::font_map`]）。运行时不会下载字体，也不依赖 TS 插件的映射表。

use crate::font_map::FONT_MAP;

/// 将 PUA 字符还原为真实字符，未命中的字符保持原样。
pub fn decrypt_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match lookup(ch) {
            Some(real) => out.push(real),
            None => out.push(ch),
        }
    }
    out
}

/// 将 PUA 字符还原为真实字符，未命中的字符丢弃。
///
/// 用于扫榜场景，避免前端显示豆腐块。
pub fn decrypt_text_drop_unmapped(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match lookup(ch) {
            Some(real) => out.push(real),
            None if is_pua(ch) => {}
            None => out.push(ch),
        }
    }
    out
}

/// 统计文本中仍未映射的私用区字符数量。
///
/// 调用方通常在 [`decrypt_text`] 之后使用；已映射的字符已经变成普通字符，
/// 因此这里只统计仍留在 PUA 区间的字符。
pub fn remaining_pua(input: &str) -> usize {
    input.chars().filter(|ch| is_pua(*ch) && lookup(*ch).is_none()).count()
}

/// 字体映射条目数（用于生成物校验）。
pub fn mapping_len() -> usize {
    FONT_MAP.len()
}

fn lookup(ch: char) -> Option<char> {
    let code = ch as u32;
    if !(0xE000..=0xF8FF).contains(&code) {
        return None;
    }
    FONT_MAP
        .binary_search_by_key(&code, |(pua, _)| *pua)
        .ok()
        .map(|idx| FONT_MAP[idx].1)
}

fn is_pua(ch: char) -> bool {
    matches!(ch, '\u{e000}'..='\u{f8ff}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_is_sorted_and_expected_size() {
        assert_eq!(mapping_len(), 362);
        assert!(FONT_MAP.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn decrypts_generated_font_sample() {
        assert_eq!(decrypt_text("\u{e3e8}\u{e3e9}\u{e442}"), "D在士");
        assert_eq!(decrypt_text("普通文本"), "普通文本");
    }

    #[test]
    fn keeps_or_drops_unknown_pua() {
        assert_eq!(decrypt_text("A\u{e000}B"), "A\u{e000}B");
        assert_eq!(decrypt_text_drop_unmapped("A\u{e000}B"), "AB");
        assert_eq!(remaining_pua("A\u{e000}B\u{e3e8}"), 1);
    }
}
