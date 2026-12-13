//! 字体排版（React `apps/plugins/shared/typography/web/index.tsx` 的移植）。
//!
//! React 版把排版偏好存在插件的服务端 KV（`typography.settings`）。本移植按
//! 前端重写约定改为**本机持久化**，键名 `nm:web-rs:typography`（React 没有
//! localStorage 键可对齐，故使用 web-rs 命名空间）。
//!
//! 实时生效方式与 React 版一致：向 `<html>` 写 CSS 自定义属性，并注入一段
//! 带 `!important` 的样式压过宿主 `.ProseMirror` 的固定字号/行高。字体家族
//! 沿用设置页的 `--yz-font-reading`（见 `features/settings/storage.rs`），
//! 默认颜色回退到主题变量 `hsl(var(--ink))`。

use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use wasm_bindgen_futures::spawn_local;

use crate::components::{push_toast, Icon, Spinner, ToastKind};
use crate::features::settings::storage;

const STORAGE_KEY: &str = "nm:web-rs:typography";
const STYLE_ID: &str = "nm-web-rs-typography-style";

const WEIGHTS: &[(u32, &str)] = &[
    (300, "细"),
    (400, "常规"),
    (500, "中"),
    (600, "半粗"),
    (700, "粗"),
];

const PALETTE: &[(Option<&str>, &str)] = &[
    (None, "跟随主题"),
    (Some("#1f2328"), "墨黑"),
    (Some("#6b4f2e"), "暖棕"),
    (Some("#3d6b4f"), "护眼绿"),
    (Some("#4a5d8f"), "靛蓝"),
    (Some("#8f4a4a"), "暗红"),
    (Some("#f2ead8"), "纸白"),
];

const CSS: &str = r#"
:root {
  --nm-typography-size: 17px;
  --nm-typography-line-height: 1.9;
  --nm-typography-weight: 400;
  --nm-typography-letter-spacing: 0em;
}
.nm-editor-surface .ProseMirror,
.nm-editor-content .ProseMirror {
  font-family: var(--yz-font-reading);
  font-size: var(--nm-typography-size, 17px) !important;
  line-height: var(--nm-typography-line-height, 1.9) !important;
  font-weight: var(--nm-typography-weight, 400) !important;
  letter-spacing: var(--nm-typography-letter-spacing, normal) !important;
  color: var(--nm-typography-color, hsl(var(--ink))) !important;
}
"#;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct TypographySettings {
    /// 正文字号（px）
    font_size: f64,
    /// 行高倍数
    line_height: f64,
    /// 字重 300–700，步进 100
    weight: u32,
    /// `None` = 跟随主题
    color: Option<String>,
    /// 字距（em）
    letter_spacing: f64,
}

impl Default for TypographySettings {
    fn default() -> Self {
        Self {
            font_size: 17.0,
            line_height: 1.9,
            weight: 400,
            color: None,
            letter_spacing: 0.0,
        }
    }
}

impl TypographySettings {
    fn clamped(mut self) -> Self {
        let defaults = TypographySettings::default();
        self.font_size = clamp_or(self.font_size, 12.0, 28.0, defaults.font_size);
        self.line_height = clamp_or(self.line_height, 1.2, 2.6, defaults.line_height);
        self.letter_spacing = clamp_or(self.letter_spacing, -0.05, 0.2, defaults.letter_spacing);
        if !WEIGHTS.iter().any(|(value, _)| *value == self.weight) {
            self.weight = defaults.weight;
        }
        self.color = self
            .color
            .as_deref()
            .and_then(normalize_hex)
            .map(|hex| hex.to_string());
        self
    }
}

fn clamp_or(value: f64, min: f64, max: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

/// 宽松解析 hex（与 React 版 `normalizeHex` 同口径）。
fn normalize_hex(raw: &str) -> Option<String> {
    let value = raw.trim();
    if value.is_empty() {
        return None;
    }
    let (prefix, digits) = match value.strip_prefix('#') {
        Some(rest) => ("#", rest),
        None => ("", value),
    };
    if (3..=8).contains(&digits.len()) && digits.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(format!("{prefix}{}", digits.to_lowercase()))
    } else {
        None
    }
}

fn ensure_style() {
    let Some(window) = web_sys::window() else { return };
    let Some(document) = window.document() else { return };
    if document.get_element_by_id(STYLE_ID).is_some() {
        return;
    }
    let Ok(style) = document.create_element("style") else { return };
    let _ = style.set_attribute("id", STYLE_ID);
    style.set_text_content(Some(CSS));
    let parent = document
        .query_selector("head")
        .ok()
        .flatten()
        .or_else(|| document.document_element());
    if let Some(parent) = parent {
        let _ = parent.append_child(&style);
    }
}

fn apply(settings: &TypographySettings) {
    ensure_style();
    storage::set_style_property(
        "--nm-typography-size",
        &format!("{:.0}px", settings.font_size),
    );
    storage::set_style_property(
        "--nm-typography-line-height",
        &format!("{:.2}", settings.line_height),
    );
    storage::set_style_property("--nm-typography-weight", &settings.weight.to_string());
    storage::set_style_property(
        "--nm-typography-letter-spacing",
        &format!("{:.3}em", settings.letter_spacing),
    );
    match settings.color.as_deref() {
        Some(color) if !color.trim().is_empty() => {
            storage::set_style_property("--nm-typography-color", color);
        }
        _ => storage::remove_style_property("--nm-typography-color"),
    }
}

/// 应用已保存的排版偏好（应用启动时调用一次）。
///
/// 面板只在挂载时应用设置；这里让「没打开过排版面板」的会话也生效。
pub fn apply_saved_typography() {
    ensure_style();
    match load_settings() {
        Ok(settings) => apply(&settings),
        Err(_) => apply(&TypographySettings::default()),
    }
}

fn load_settings() -> Result<TypographySettings, String> {
    let Some(raw) = storage::storage_get(STORAGE_KEY) else {
        return Ok(TypographySettings::default());
    };
    if raw.trim().is_empty() {
        return Ok(TypographySettings::default());
    }
    let parsed: TypographySettings = serde_json::from_str(&raw)
        .map_err(|err| format!("本地排版设置解析失败：{err}"))?;
    Ok(parsed.clamped())
}

fn save_settings(settings: &TypographySettings) {
    if let Ok(raw) = serde_json::to_string(settings) {
        storage::storage_set(STORAGE_KEY, &raw);
    }
}

fn color_label(color: &Option<String>) -> String {
    match color.as_deref() {
        Some(value) => value.to_string(),
        None => "跟随主题".to_string(),
    }
}

#[component]
pub fn TypographyPanel() -> impl IntoView {
    let settings = RwSignal::new(TypographySettings::default());
    let custom_hex = RwSignal::new(String::new());
    let ready = RwSignal::new(false);
    let saved = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);

    spawn_local(async move {
        match load_settings() {
            Ok(loaded) => {
                apply(&loaded);
                custom_hex.set(loaded.color.clone().unwrap_or_default());
                settings.set(loaded);
            }
            Err(err) => {
                error.set(Some(err));
                apply(&TypographySettings::default());
            }
        }
        ready.set(true);
    });

    let commit = move |next: TypographySettings| {
        let next = next.clamped();
        apply(&next);
        save_settings(&next);
        settings.set(next);
        saved.set(true);
    };

    let reset = move |_| {
        let defaults = TypographySettings::default();
        apply(&defaults);
        save_settings(&defaults);
        settings.set(defaults);
        custom_hex.set(String::new());
        saved.set(true);
        push_toast(ToastKind::Success, "已恢复默认排版");
    };

    let weight_buttons = WEIGHTS
        .iter()
        .map(|(value, label)| {
            let value = *value;
            let label = *label;
            view! {
                <button
                    type="button"
                    class=move || {
                        if settings.get().weight == value {
                            "rounded border border-primary bg-primary/10 px-1 py-2 text-xs"
                        } else {
                            "rounded border border-border/60 px-1 py-2 text-xs hover:bg-foreground/5"
                        }
                    }
                    style=move || format!("font-weight:{value};")
                    on:click=move |_| {
                        let mut next = settings.get_untracked();
                        next.weight = value;
                        commit(next);
                    }
                >
                    {label}
                </button>
            }
        })
        .collect_view();

    let palette_buttons = PALETTE
        .iter()
        .map(|(value, label)| {
            let value = *value;
            let label = *label;
            let is_selected = move || settings.get().color.as_deref() == value;
            view! {
                <button
                    type="button"
                    title=label
                    class="nm-color-swatch"
                    style=move || {
                        let border = if is_selected() {
                            "hsl(var(--primary))"
                        } else {
                            "hsl(var(--border) / 0.6)"
                        };
                        let background = match value {
                            Some(color) => color.to_string(),
                            None => "repeating-linear-gradient(45deg, rgb(var(--glass-tint)), rgb(var(--glass-tint)) 4px, transparent 4px, transparent 8px)".to_string(),
                        };
                        format!(
                            "width:30px;height:30px;border-radius:8px;border:2px solid {border};background:{background};cursor:pointer;"
                        )
                    }
                    on:click=move |_| {
                        custom_hex.set(value.unwrap_or_default().to_string());
                        let mut next = settings.get_untracked();
                        next.color = value.map(|color| color.to_string());
                        commit(next);
                    }
                >
                </button>
            }
        })
        .collect_view();

    view! {
        <div class="h-full overflow-y-auto p-4">
            // 这里不用 <Show>：其 children 是 `Fn`（可重复调用），而下面的
            // 按钮视图只能移动一次。改用 display 切换，视图只构建一次。
            <div style=move || if ready.get() { "display:none" } else { "" }>
                <Spinner/>
            </div>
            <div
                class="space-y-4"
                style=move || {
                    if ready.get() {
                        "max-height:calc(100vh - 140px)"
                    } else {
                        "display:none"
                    }
                }
            >
                            <Show when=move || error.get().is_some()>
                                <div class="rounded border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-xs text-amber-600">
                                    {move || error.get().unwrap_or_default()}
                                    "（已回到默认排版）"
                                </div>
                            </Show>

                            <p class="text-xs text-muted-foreground">
                                "实时应用到编辑器正文（.ProseMirror）。设置保存在本机，字体家族沿用"
                                <code class="mx-1">"--yz-font-reading"</code>
                                "。"
                            </p>

                            // 字号
                            <div class="space-y-1.5">
                                <div class="flex items-center justify-between text-sm font-medium">
                                    <span class="flex items-center gap-1.5">
                                        <Icon name="type" size=13/>
                                        "正文字号"
                                    </span>
                                    <span class="text-xs text-muted-foreground">
                                        {move || format!("{:.0}px", settings.get().font_size)}
                                    </span>
                                </div>
                                <input
                                    type="range"
                                    min="14"
                                    max="24"
                                    step="1"
                                    class="w-full"
                                    prop:value=move || format!("{:.0}", settings.get().font_size)
                                    on:input=move |ev| {
                                        if let Ok(value) = event_target_value(&ev).parse::<f64>() {
                                            let mut next = settings.get_untracked();
                                            next.font_size = value;
                                            commit(next);
                                        }
                                    }
                                />
                            </div>

                            // 行高
                            <div class="space-y-1.5">
                                <div class="flex items-center justify-between text-sm font-medium">
                                    <span class="flex items-center gap-1.5">
                                        <Icon name="align-left" size=13/>
                                        "行高"
                                    </span>
                                    <span class="text-xs text-muted-foreground">
                                        {move || format!("{:.2}", settings.get().line_height)}
                                    </span>
                                </div>
                                <input
                                    type="range"
                                    min="1.4"
                                    max="2.4"
                                    step="0.05"
                                    class="w-full"
                                    prop:value=move || format!("{:.2}", settings.get().line_height)
                                    on:input=move |ev| {
                                        if let Ok(value) = event_target_value(&ev).parse::<f64>() {
                                            let mut next = settings.get_untracked();
                                            next.line_height = value;
                                            commit(next);
                                        }
                                    }
                                />
                            </div>

                            // 字重
                            <div class="space-y-1.5">
                                <div class="text-sm font-medium flex items-center gap-1.5">
                                    <Icon name="type" size=13/>
                                    "显示粗细："
                                    {move || settings.get().weight}
                                </div>
                                <div class="grid grid-cols-5 gap-1.5">{weight_buttons}</div>
                            </div>

                            // 字距
                            <div class="space-y-1.5">
                                <div class="flex items-center justify-between text-sm font-medium">
                                    <span class="flex items-center gap-1.5">
                                        <Icon name="align-left" size=13/>
                                        "字距"
                                    </span>
                                    <span class="text-xs text-muted-foreground">
                                        {move || format!("{:+.2}em", settings.get().letter_spacing)}
                                    </span>
                                </div>
                                <input
                                    type="range"
                                    min="-0.02"
                                    max="0.12"
                                    step="0.01"
                                    class="w-full"
                                    prop:value=move || format!("{:.2}", settings.get().letter_spacing)
                                    on:input=move |ev| {
                                        if let Ok(value) = event_target_value(&ev).parse::<f64>() {
                                            let mut next = settings.get_untracked();
                                            next.letter_spacing = value;
                                            commit(next);
                                        }
                                    }
                                />
                            </div>

                            // 颜色
                            <div class="space-y-2">
                                <div class="text-sm font-medium flex items-center gap-1.5">
                                    <Icon name="sun" size=13/>
                                    "文字颜色："
                                    {move || color_label(&settings.get().color)}
                                </div>
                                <div class="flex flex-wrap gap-2">{palette_buttons}</div>
                                <div class="flex items-center gap-2">
                                    <input
                                        type="color"
                                        style="width:34px;height:28px;padding:0;border:none;background:transparent;cursor:pointer;"
                                        prop:value=move || {
                                            settings
                                                .get()
                                                .color
                                                .filter(|color| normalize_hex(color).is_some())
                                                .unwrap_or_else(|| "#1f2328".to_string())
                                        }
                                        on:input=move |ev| {
                                            let raw = event_target_value(&ev);
                                            custom_hex.set(raw.clone());
                                            if let Some(hex) = normalize_hex(&raw) {
                                                let mut next = settings.get_untracked();
                                                next.color = Some(hex);
                                                commit(next);
                                            }
                                        }
                                    />
                                    <input
                                        type="text"
                                        class="min-w-0 flex-1 rounded border border-border/60 bg-transparent px-2 py-1 text-xs font-mono"
                                        placeholder="#rrggbb 自定义"
                                        prop:value=move || custom_hex.get()
                                        on:input=move |ev| {
                                            let raw = event_target_value(&ev);
                                            custom_hex.set(raw.clone());
                                            if let Some(hex) = normalize_hex(&raw) {
                                                let mut next = settings.get_untracked();
                                                next.color = Some(hex);
                                                commit(next);
                                            }
                                        }
                                    />
                                    <button
                                        type="button"
                                        class="flex items-center gap-1 rounded border border-border/60 px-2 py-1 text-xs text-muted-foreground hover:text-foreground"
                                        on:click=reset
                                    >
                                        <Icon name="arrow-left" size=11/>
                                        "恢复默认"
                                    </button>
                                </div>
                            </div>

                            // 实时预览
                            <div
                                class="rounded-lg p-3"
                                style="background:rgb(var(--glass-tint) / 0.35);border:0.5px solid hsl(var(--border) / 0.5);"
                            >
                                <div class="mb-1 text-xs text-muted-foreground">"实时预览"</div>
                                <div
                                    style=move || {
                                        let current = settings.get();
                                        let color = current
                                            .color
                                            .unwrap_or_else(|| "hsl(var(--ink))".to_string());
                                        format!(
                                            "font-family:var(--yz-font-reading);font-size:{:.0}px;line-height:{:.2};font-weight:{};letter-spacing:{:.3}em;color:{color};",
                                            current.font_size,
                                            current.line_height,
                                            current.weight,
                                            current.letter_spacing,
                                        )
                                    }
                                >
                                    "墨色的风掠过书页，故事在灯火里悄然生长。"
                                </div>
                            </div>

                            <Show when=move || settings.get() == TypographySettings::default()>
                                <div class="text-xs text-muted-foreground">
                                    "当前为默认排版（尚未保存自定义设置）。"
                                </div>
                            </Show>
                            <Show when=move || saved.get()>
                                <div class="text-xs text-emerald-500">"已保存到本机"</div>
                            </Show>
                </div>
        </div>
    }
}
