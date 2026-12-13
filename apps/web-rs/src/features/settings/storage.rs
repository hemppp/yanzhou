//! 设置页本地持久化与 `<html>` 主题/字体应用助手。
//!
//! 存储键与 React 版逐字保持一致（见 `docs/architecture/frontend-port-inventory.md` §3.2）：
//! - `novelmuse:theme`     主题 + 明暗
//! - `novelmuse:fonts`     字体覆盖
//! - `novelmuse:stats`     每日目标（与今日字数同存一个对象）
//!
//! `novelmuse:autoSaveInterval` 是 Rust 版新增的键：React 的自动保存间隔只在
//! `useState(30)` 里，从不落盘；这里按任务要求先做本地持久化。

use serde_json::{json, Map, Value};
use wasm_bindgen::{JsCast, JsValue};

pub const THEME_KEY: &str = "novelmuse:theme";
pub const FONTS_KEY: &str = "novelmuse:fonts";
pub const STATS_KEY: &str = "novelmuse:stats";
pub const AUTO_SAVE_KEY: &str = "novelmuse:autoSaveInterval";

pub const DEFAULT_THEME: &str = "vscode-dark-modern";
pub const DEFAULT_DAILY_GOAL: i64 = 2000;
pub const DEFAULT_AUTO_SAVE_SECS: i64 = 30;

// ============================================================
// localStorage 基础
// ============================================================

pub fn storage_get(key: &str) -> Option<String> {
    web_sys::window()?
        .local_storage()
        .ok()
        .flatten()?
        .get_item(key)
        .ok()
        .flatten()
}

pub fn storage_set(key: &str, value: &str) {
    if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        // 隐私模式等存不上时静默降级，不影响本次会话。
        let _ = storage.set_item(key, value);
    }
}

fn document_element() -> Option<web_sys::Element> {
    web_sys::window()?.document()?.document_element()
}

/// 通过 `html.style.setProperty` 写行内自定义属性。
///
/// 不直接用 `HtmlElement::style()`：该 API 需要 web-sys 的
/// `CssStyleDeclaration` feature，而共享的 `Cargo.toml` 未开启，本批次不能改。
/// Reflect 调用不依赖额外 feature，效果一致。
pub fn set_style_property(property: &str, value: &str) {
    if let Some(el) = document_element() {
        if let Ok(style) = js_sys::Reflect::get(&el, &JsValue::from_str("style")) {
            if let Ok(setter) = js_sys::Reflect::get(&style, &JsValue::from_str("setProperty")) {
                if let Some(func) = setter.dyn_ref::<js_sys::Function>() {
                    let _ = func.call2(
                        &style,
                        &JsValue::from_str(property),
                        &JsValue::from_str(value),
                    );
                }
            }
        }
    }
}

pub fn remove_style_property(property: &str) {
    if let Some(el) = document_element() {
        if let Ok(style) = js_sys::Reflect::get(&el, &JsValue::from_str("style")) {
            if let Ok(remover) = js_sys::Reflect::get(&style, &JsValue::from_str("removeProperty"))
            {
                if let Some(func) = remover.dyn_ref::<js_sys::Function>() {
                    let _ = func.call1(&style, &JsValue::from_str(property));
                }
            }
        }
    }
}

// ============================================================
// 主题 / 明暗
// ============================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorMode {
    Light,
    Dark,
}

impl ColorMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            ColorMode::Light => "light",
            ColorMode::Dark => "dark",
        }
    }

    pub fn from_stored(value: &str) -> Self {
        if value == "dark" {
            ColorMode::Dark
        } else {
            ColorMode::Light
        }
    }
}

pub const THEME_IDS: &[&str] = &[
    "vscode-dark-modern",
    "xuanzhi",
    "qingci",
    "sujian",
    "yehang",
];

/// 「夜航」自带固定暗色（themeStore 的 `lockedMode: 'dark'`）。
pub fn theme_locked_dark(theme: &str) -> bool {
    theme == "yehang"
}

pub fn read_theme() -> (String, ColorMode) {
    let fallback = (DEFAULT_THEME.to_string(), ColorMode::Light);
    let Some(raw) = storage_get(THEME_KEY) else {
        return fallback;
    };
    let Ok(value) = serde_json::from_str::<Value>(&raw) else {
        return fallback;
    };
    let theme = value
        .get("theme")
        .and_then(Value::as_str)
        .filter(|theme| THEME_IDS.contains(theme))
        .unwrap_or(DEFAULT_THEME);
    let mode = ColorMode::from_stored(
        value
            .get("mode")
            .and_then(Value::as_str)
            .unwrap_or("light"),
    );
    let mode = if theme_locked_dark(theme) {
        ColorMode::Dark
    } else {
        mode
    };
    (theme.to_string(), mode)
}

pub fn write_theme(theme: &str, mode: ColorMode) {
    let value = json!({ "theme": theme, "mode": mode.as_str() });
    storage_set(THEME_KEY, &value.to_string());
}

/// 与 themeStore.applyTheme 同口径：`data-theme`、`.dark` class、`color-scheme`。
pub fn apply_theme(theme: &str, mode: ColorMode) {
    let Some(el) = document_element() else {
        return;
    };
    let _ = el.set_attribute("data-theme", theme);

    let class = el.get_attribute("class").unwrap_or_default();
    let mut classes: Vec<&str> = class
        .split_whitespace()
        .filter(|name| *name != "dark")
        .collect();
    if mode == ColorMode::Dark {
        classes.push("dark");
    }
    let _ = el.set_attribute("class", &classes.join(" "));

    set_style_property("color-scheme", mode.as_str());
}

// ============================================================
// 字体覆盖
// ============================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontKind {
    Ui,
    Reading,
    Display,
}

impl FontKind {
    pub const ALL: [FontKind; 3] = [FontKind::Ui, FontKind::Reading, FontKind::Display];

    pub const fn key(self) -> &'static str {
        match self {
            FontKind::Ui => "ui",
            FontKind::Reading => "reading",
            FontKind::Display => "display",
        }
    }

    pub const fn css_var(self) -> &'static str {
        match self {
            FontKind::Ui => "--yz-font-ui",
            FontKind::Reading => "--yz-font-reading",
            FontKind::Display => "--yz-font-display",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            FontKind::Ui => "界面字体",
            FontKind::Reading => "正文字体",
            FontKind::Display => "标题字体",
        }
    }

    pub const fn hint(self) -> &'static str {
        match self {
            FontKind::Ui => "顶栏 / 面板 / 按钮等一切界面骨架",
            FontKind::Reading => "编辑器里的章节正文",
            FontKind::Display => "书名 / 章标题 / 书封 / 图谱节点名",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FontPrefs {
    pub ui: Option<String>,
    pub reading: Option<String>,
    pub display: Option<String>,
}

impl FontPrefs {
    pub fn get(&self, kind: FontKind) -> Option<&String> {
        match kind {
            FontKind::Ui => self.ui.as_ref(),
            FontKind::Reading => self.reading.as_ref(),
            FontKind::Display => self.display.as_ref(),
        }
    }

    pub fn set(&mut self, kind: FontKind, value: Option<String>) {
        match kind {
            FontKind::Ui => self.ui = value,
            FontKind::Reading => self.reading = value,
            FontKind::Display => self.display = value,
        }
    }
}

pub struct FontOption {
    pub id: &'static str,
    pub label: &'static str,
    pub stack: &'static str,
    pub kinds: &'static [FontKind],
}

const SYS_SANS_STACK: &str = "-apple-system, BlinkMacSystemFont, \"SF Pro Text\", \"Segoe UI\", \"PingFang SC\", \"HarmonyOS Sans SC\", \"MiSans\", \"Microsoft YaHei UI\", \"Microsoft YaHei\", system-ui, sans-serif";

pub const FONT_OPTIONS: &[FontOption] = &[
    FontOption {
        id: "sys-sans",
        label: "系统无衬线",
        stack: SYS_SANS_STACK,
        kinds: &[FontKind::Ui, FontKind::Reading, FontKind::Display],
    },
    FontOption {
        id: "heiti",
        label: "黑体",
        stack: "\"PingFang SC\", \"Microsoft YaHei\", \"HarmonyOS Sans SC\", \"Noto Sans SC\", system-ui, sans-serif",
        kinds: &[FontKind::Ui, FontKind::Reading, FontKind::Display],
    },
    FontOption {
        id: "noto-serif",
        label: "思源宋体",
        stack: "\"Noto Serif SC\", \"Source Han Serif SC\", \"Songti SC\", \"SimSun\", serif",
        kinds: &[FontKind::Reading, FontKind::Display],
    },
    FontOption {
        id: "song",
        label: "宋体",
        stack: "\"Songti SC\", \"SimSun\", \"宋体\", \"Noto Serif SC\", serif",
        kinds: &[FontKind::Reading, FontKind::Display],
    },
    FontOption {
        id: "kai",
        label: "楷体",
        stack: "\"Kaiti SC\", \"STKaiti\", \"KaiTi\", \"楷体\", \"Noto Serif SC\", serif",
        kinds: &[FontKind::Reading, FontKind::Display],
    },
];

fn font_is_allowed(id: &str, kind: FontKind) -> bool {
    FONT_OPTIONS
        .iter()
        .any(|option| option.id == id && option.kinds.contains(&kind))
}

pub fn font_stack(id: &str) -> Option<&'static str> {
    FONT_OPTIONS
        .iter()
        .find(|option| option.id == id)
        .map(|option| option.stack)
}

pub fn fonts_for(kind: FontKind) -> impl Iterator<Item = &'static FontOption> {
    FONT_OPTIONS
        .iter()
        .filter(move |option| option.kinds.contains(&kind))
}

pub fn read_fonts() -> FontPrefs {
    let mut prefs = FontPrefs::default();
    let Some(raw) = storage_get(FONTS_KEY) else {
        return prefs;
    };
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(&raw) else {
        return prefs;
    };
    for kind in FontKind::ALL {
        if let Some(id) = obj.get(kind.key()).and_then(Value::as_str) {
            if font_is_allowed(id, kind) {
                prefs.set(kind, Some(id.to_string()));
            }
        }
    }
    prefs
}

pub fn write_fonts(prefs: &FontPrefs) {
    let mut obj = Map::new();
    for kind in FontKind::ALL {
        if let Some(id) = prefs.get(kind) {
            if font_is_allowed(id, kind) {
                obj.insert(kind.key().to_string(), Value::String(id.clone()));
            }
        }
    }
    storage_set(FONTS_KEY, &Value::Object(obj).to_string());
}

/// 与 themeStore.applyFonts 同口径：行内自定义属性覆盖，缺省则移除。
pub fn apply_fonts(prefs: &FontPrefs) {
    for kind in FontKind::ALL {
        match prefs.get(kind).and_then(|id| font_stack(id)) {
            Some(stack) => set_style_property(kind.css_var(), stack),
            None => remove_style_property(kind.css_var()),
        }
    }
}

// ============================================================
// 写作统计（每日目标）与自动保存间隔
// ============================================================

fn stats_object() -> Map<String, Value> {
    storage_get(STATS_KEY)
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

fn today_str() -> String {
    js_sys::Date::new_0()
        .to_iso_string()
        .as_string()
        .and_then(|value| value.split('T').next().map(str::to_string))
        .unwrap_or_default()
}

pub fn load_daily_goal() -> i64 {
    stats_object()
        .get("dailyGoal")
        .and_then(Value::as_i64)
        .unwrap_or(DEFAULT_DAILY_GOAL)
}

/// 保留 `todayWordCount` 等其它字段，只更新目标与日期（与 statsStore 一致）。
pub fn save_daily_goal(goal: i64) {
    let mut obj = stats_object();
    obj.insert("dailyGoal".to_string(), json!(goal));
    obj.insert("lastWriteDate".to_string(), Value::String(today_str()));
    storage_set(STATS_KEY, &Value::Object(obj).to_string());
}

/// 今日已写字数（跨天自动归零）。
pub fn load_today_words() -> i64 {
    let obj = stats_object();
    let same_day = obj
        .get("lastWriteDate")
        .and_then(Value::as_str)
        .map(|date| date == today_str())
        .unwrap_or(false);
    if !same_day {
        return 0;
    }
    obj.get("todayWordCount").and_then(Value::as_i64).unwrap_or(0)
}

/// 记录一次写作增量：今天第一次写时先归零，再累加 `delta`。
///
/// `delta` 由调用方按「本次字数 − 上次字数」算好（删字为负）。跨天自动清零，
/// 不依赖后端 `writing_stats`（那条流水目前没有任何写入方）。
pub fn add_today_words(delta: i64) -> i64 {
    let mut obj = stats_object();
    let today = today_str();
    let same_day = obj
        .get("lastWriteDate")
        .and_then(Value::as_str)
        .map(|date| date == today)
        .unwrap_or(false);
    if !same_day {
        // 跨天的第一笔：先把昨天的数字存进 history，再从 0 开始。
        archive_yesterday(&mut obj);
    }
    let current = if same_day {
        obj.get("todayWordCount").and_then(Value::as_i64).unwrap_or(0)
    } else {
        0
    };
    let next = (current + delta).max(0);
    obj.insert("todayWordCount".to_string(), json!(next));
    obj.insert("lastWriteDate".to_string(), Value::String(today));
    storage_set(STATS_KEY, &Value::Object(obj).to_string());
    next
}

/// 最近 N 天的每日字数（从今天往回数，缺失补 0），供书架概览画迷你柱状图。
pub fn recent_daily_words(days: usize) -> Vec<(String, i64)> {
    let obj = stats_object();
    let history = obj.get("history").and_then(Value::as_object);
    let mut out = Vec::with_capacity(days);
    for offset in (0..days).rev() {
        let date = js_sys::Date::new_0();
        date.set_date(date.get_date() - offset as u32);
        let iso = date.to_iso_string().as_string().unwrap_or_default();
        let key = iso.split('T').next().unwrap_or_default().to_string();
        let words = if offset == 0 {
            load_today_words()
        } else {
            history
                .and_then(|map| map.get(&key))
                .and_then(Value::as_i64)
                .unwrap_or(0)
        };
        out.push((key, words));
    }
    out
}

/// 把昨天及更早的今日字数归档进 `history`（最多保留 60 天），再写回。
///
/// 在记录新一天时调用一次，保证「最近 7 天」不会因为跨天而丢历史。
fn archive_yesterday(obj: &mut Map<String, Value>) {
    let Some(last_date) = obj.get("lastWriteDate").and_then(Value::as_str) else {
        return;
    };
    let today = today_str();
    if last_date == today {
        return;
    }
    let words = obj.get("todayWordCount").and_then(Value::as_i64).unwrap_or(0);
    if words <= 0 {
        return;
    }
    let mut history = obj
        .get("history")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    history.insert(last_date.to_string(), json!(words));
    // 只保留最近 60 天，避免无限增长。
    let mut keys: Vec<String> = history.keys().cloned().collect();
    keys.sort();
    while keys.len() > 60 {
        let oldest = keys.remove(0);
        history.remove(&oldest);
    }
    obj.insert("history".to_string(), Value::Object(history));
}

pub fn load_auto_save_secs() -> i64 {
    storage_get(AUTO_SAVE_KEY)
        .and_then(|raw| raw.trim().parse::<i64>().ok())
        .filter(|secs| *secs > 0)
        .unwrap_or(DEFAULT_AUTO_SAVE_SECS)
}

pub fn save_auto_save_secs(secs: i64) {
    storage_set(AUTO_SAVE_KEY, &secs.to_string());
}
