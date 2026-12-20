//! Lucide 图标组件（SVG，数据来自生成的 [`super::icons`]）。
//!
//! 对应 React 版的 `<Users size={18}/>` 用法：`<Icon name="users" size=18/>`。
//! 未收录的名字返回空 SVG（不 panic），便于插件注册表里出现新图标时降级。
//!
//! 实现说明：Leptos 0.8 不支持把 `HashMap<String,String>` 展开成属性，
//! 而图标属性是**构建期已知的静态数据**，故直接拼 SVG 字符串用 `inner_html`
//! 注入（无用户输入，无 XSS 面）。

use leptos::prelude::*;

use super::icons::icon_paths;

/// 把运行时图标名映射到编译期静态名。
///
/// `<Icon name=...>` 收 `&'static str`（Leptos 组件参数），而注册表里的图标名
/// 是 `String`；这些名字来自内置插件定义，是有限集合，这里做一次静态映射。
/// 未收录的名字回落到 `"file"`（一个中性占位），不会 panic。
pub fn icon_static(name: &str) -> &'static str {
    const NAMES: &[&str] = &[
        "users", "map-pin", "network", "clock", "align-left", "sticky-note", "book-open",
        "bar-chart-3", "coins", "lightbulb", "database", "download", "wand-2", "workflow",
        "message-square", "messages-square", "shield-check", "activity", "book-open-text",
        "pen-tool", "settings", "arrow-left", "moon", "sun", "search", "plus", "trash-2",
        "x", "send", "map", "clipboard-list", "type", "zap", "sparkles", "wrench", "book-marked", "construction",
        "calendar", "bookmark", "highlighter", "ellipsis", "github", "chevron-left", "chevron-right",
        "chevron-down", "compass", "keyboard", "plug", "maximize-2", "minimize-2", "pen-line",
    ];
    NAMES.iter().copied().find(|n| *n == name).unwrap_or("book-open")
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[component]
pub fn Icon(
    name: &'static str,
    #[prop(default = 18)] size: u32,
    #[prop(optional)] class: Option<&'static str>,
) -> impl IntoView {
    let classes = class
        .map(str::to_string)
        .unwrap_or_else(|| format!("lucide lucide-{name}"));

    let mut markup = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{size}\" height=\"{size}\" \
         viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" \
         stroke-linecap=\"round\" stroke-linejoin=\"round\" class=\"{}\" aria-hidden=\"true\">",
        escape(&classes)
    );
    for (tag, attrs) in icon_paths(name).unwrap_or(&[]) {
        markup.push('<');
        markup.push_str(tag);
        for (key, value) in *attrs {
            markup.push(' ');
            markup.push_str(key);
            markup.push_str("=\"");
            markup.push_str(&escape(value));
            markup.push('"');
        }
        markup.push_str(" />");
    }
    markup.push_str("</svg>");

    view! { <span class="inline-flex shrink-0" inner_html=markup></span> }
}
