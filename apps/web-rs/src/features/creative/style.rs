//! 风格蒸馏：上传 / 粘贴一段文本 → AI 分析写作风格 → 存成「风格档案」。
//!
//! 后端 `POST /api/ai/analyze-style`（`simple: true`）返回简化结构：
//!   `{sentenceLength:{average,complexity,rhythm}, perspective:{type,person},
//!     dialogueStyle:{frequency,avgLength,naturalness}, paragraphLength:{average,pattern}}`
//!
//! 分析失败（AI 不可用 / 返回不可解析）时后端返回 `degraded: true`，
//! 这里降级到**本地启发式**并明确标注 —— 与 React 版 `styleService` 同口径。
//!
//! 结果存 localStorage `novelmuse:styleProfile`，供「风格改写」等后续功能读取。

use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use wasm_bindgen_futures::spawn_local;

use crate::components::{push_toast, ToastKind};
use crate::services::{api_post, ApiError};

pub const STYLE_KEY: &str = "novelmuse:styleProfile";

/// 落盘的风格档案（与 React 版 `StyleProfile` 同字段）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StyleProfile {
    /// `short` | `medium` | `long`。
    pub sentence_length: String,
    pub perspective: String,
    pub dialogue_style: String,
    pub paragraph_length: String,
    /// 分析时用的平均句长（展示用）。
    pub avg_sentence_chars: f64,
    /// 来源摘要（用户粘贴文本的前 40 字，便于认出是哪本书）。
    pub source_hint: String,
    /// 是否走了本地启发式。
    pub local_fallback: bool,
}

impl Default for StyleProfile {
    fn default() -> Self {
        Self {
            sentence_length: "medium".into(),
            perspective: "third_person".into(),
            dialogue_style: "natural".into(),
            paragraph_length: "medium".into(),
            avg_sentence_chars: 0.0,
            source_hint: String::new(),
            local_fallback: false,
        }
    }
}

impl StyleProfile {
    pub fn sentence_label(&self) -> &'static str {
        match self.sentence_length.as_str() {
            "short" => "短句简洁",
            "long" => "细腻绵长",
            _ => "中等长度",
        }
    }

    pub fn perspective_label(&self) -> &'static str {
        match self.perspective.as_str() {
            "first_person" => "第一人称",
            "omniscient" => "第三人称全知",
            _ => "第三人称",
        }
    }

    pub fn dialogue_label(&self) -> &'static str {
        match self.dialogue_style.as_str() {
            "formal" => "正式书面",
            "colloquial" => "口语化",
            _ => "自然对话",
        }
    }

    pub fn paragraph_label(&self) -> &'static str {
        match self.paragraph_length.as_str() {
            "short" => "短段落",
            "long" => "长段落舒展",
            _ => "中等段落",
        }
    }
}

fn storage_get(key: &str) -> Option<String> {
    web_sys::window()?
        .local_storage()
        .ok()
        .flatten()?
        .get_item(key)
        .ok()
        .flatten()
}

fn storage_set(key: &str, value: &str) {
    if let Some(storage) = web_sys::window().and_then(|window| window.local_storage().ok().flatten()) {
        let _ = storage.set_item(key, value);
    }
}

pub fn read_profile() -> Option<StyleProfile> {
    let raw = storage_get(STYLE_KEY)?;
    serde_json::from_str::<StyleProfile>(&raw).ok()
}

pub fn write_profile(profile: &StyleProfile) {
    if let Ok(json) = serde_json::to_string(profile) {
        storage_set(STYLE_KEY, &json);
    }
}

// ============================================================
// 后端响应
// ============================================================

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ServerStyle {
    sentence_length: SentenceLength,
    perspective: Perspective,
    dialogue_style: DialogueStyle,
    paragraph_length: ParagraphLength,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct SentenceLength {
    average: f64,
    #[serde(rename = "complexity")]
    _complexity: String,
    #[serde(rename = "rhythm")]
    _rhythm: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Perspective {
    #[serde(rename = "type")]
    _kind: String,
    person: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct DialogueStyle {
    #[serde(rename = "frequency")]
    _frequency: String,
    #[serde(rename = "avgLength")]
    _avg_length: String,
    naturalness: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct ParagraphLength {
    #[serde(rename = "average")]
    _average: f64,
    pattern: String,
}

/// 后端的两种响应：成功带简化结构；降级只带 `degraded/reason`。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct StyleResponse {
    sentence_length: Option<SentenceLength>,
    perspective: Option<Perspective>,
    dialogue_style: Option<DialogueStyle>,
    paragraph_length: Option<ParagraphLength>,
    #[serde(default)]
    degraded: bool,
    #[serde(default)]
    reason: Option<String>,
}

impl StyleResponse {
    fn into_profile(self, source_hint: String) -> Option<StyleProfile> {
        if self.degraded {
            return None;
        }
        let sentence_length = self.sentence_length?;
        let perspective = self.perspective.unwrap_or_default();
        let dialogue_style = self.dialogue_style.unwrap_or_default();
        let paragraph_length = self.paragraph_length.unwrap_or_default();

        let avg = sentence_length.average;
        let sentence = if avg < 20.0 {
            "short"
        } else if avg < 40.0 {
            "medium"
        } else {
            "long"
        };
        let person = if perspective.person.contains("第一人称") {
            "first_person"
        } else if perspective.person.contains("全知") {
            "omniscient"
        } else {
            "third_person"
        };
        let naturalness = dialogue_style.naturalness.to_lowercase();
        let dialogue = if naturalness.contains("正式") || naturalness.contains("formal") {
            "formal"
        } else if naturalness.contains("口语") || naturalness.contains("colloquial") {
            "colloquial"
        } else {
            "natural"
        };
        let paragraph = match paragraph_length.pattern.as_str() {
            "short" => "short",
            "long" => "long",
            _ => "medium",
        };
        Some(StyleProfile {
            sentence_length: sentence.into(),
            perspective: person.into(),
            dialogue_style: dialogue.into(),
            paragraph_length: paragraph.into(),
            avg_sentence_chars: avg,
            source_hint,
            local_fallback: false,
        })
    }
}

/// 本地启发式兜底：句长 / 段长按标点与空行切分统计。
fn local_heuristic(text: &str, source_hint: String) -> StyleProfile {
    let sentences: Vec<&str> = text
        .split(|ch: char| "。！？.!?".contains(ch))
        .map(str::trim)
        .filter(|sentence| !sentence.is_empty())
        .collect();
    let avg_sentence = if sentences.is_empty() {
        0.0
    } else {
        sentences
            .iter()
            .map(|sentence| sentence.chars().count() as f64)
            .sum::<f64>()
            / sentences.len() as f64
    };
    let paragraphs: Vec<&str> = text
        .split('\n')
        .map(str::trim)
        .filter(|paragraph| !paragraph.is_empty())
        .collect();
    let avg_paragraph = if paragraphs.is_empty() {
        0.0
    } else {
        paragraphs
            .iter()
            .map(|paragraph| paragraph.chars().count() as f64)
            .sum::<f64>()
            / paragraphs.len() as f64
    };
    StyleProfile {
        sentence_length: if avg_sentence < 20.0 {
            "short".into()
        } else if avg_sentence < 40.0 {
            "medium".into()
        } else {
            "long".into()
        },
        perspective: "third_person".into(),
        dialogue_style: "natural".into(),
        paragraph_length: if avg_paragraph < 100.0 {
            "short".into()
        } else if avg_paragraph < 300.0 {
            "medium".into()
        } else {
            "long".into()
        },
        avg_sentence_chars: avg_sentence,
        source_hint,
        local_fallback: true,
    }
}

// ============================================================
// 面板
// ============================================================

const INPUT_CLASS: &str =
    "w-full rounded-lg border border-input bg-background px-2.5 py-1.5 text-[12px] outline-none focus:ring-1 focus:ring-ring";

#[component]
pub fn StyleTab() -> impl IntoView {
    let text = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let profile = RwSignal::new(read_profile());

    let analyze = move |_| {
        let raw = text.get_untracked().trim().to_string();
        if raw.chars().count() < 100 {
            error.set(Some("至少粘贴 100 字才能看出风格".into()));
            return;
        }
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        error.set(None);
        let source_hint: String = raw.chars().take(40).collect();
        let body = json!({ "referenceText": raw, "simple": true });
        spawn_local(async move {
            match api_post::<StyleResponse, _>("/ai/analyze-style", &body).await {
                Ok(response) => {
                    let hint = source_hint.clone();
                    match response.into_profile(hint.clone()) {
                        Some(value) => {
                            write_profile(&value);
                            profile.set(Some(value));
                            push_toast(ToastKind::Success, "风格档案已生成");
                        }
                        None => {
                            // 后端明确说降级：本地启发式兜底，并标注。
                            let value = local_heuristic(&hint, hint.clone());
                            write_profile(&value);
                            profile.set(Some(value));
                            push_toast(ToastKind::Info, "AI 不可用，已用本地启发式估算");
                        }
                    }
                }
                Err(err) => {
                    // 请求失败同样兜底 —— 不能因为网络问题就什么都不给。
                    let value = local_heuristic(&source_hint, source_hint.clone());
                    write_profile(&value);
                    profile.set(Some(value));
                    error.set(Some(format!(
                        "{}（已用本地启发式估算）",
                        err.message
                    )));
                }
            }
            busy.set(false);
        });
    };

    view! {
        <div class="flex flex-col gap-2">
            <textarea
                class=INPUT_CLASS
                rows="7"
                placeholder="粘贴一段参考文本（至少 100 字），AI 会分析句长、人称、对话风格与段落节奏…"
                prop:value=move || text.get()
                on:input=move |ev| text.set(event_target_value(&ev))
            ></textarea>
            <div class="flex items-center gap-2">
                <button
                    class="rounded-lg bg-primary px-3 py-1.5 text-[12px] text-primary-foreground disabled:opacity-50"
                    disabled=move || busy.get()
                    on:click=analyze
                >
                    {move || if busy.get() { "分析中…" } else { "蒸馏风格" }}
                </button>
                <Show when=move || profile.get().is_some()>
                    <button
                        class="rounded-lg border px-2 py-1 text-[11px] hover:bg-muted/60"
                        on:click=move |_| {
                            if let Some(storage) =
                                web_sys::window().and_then(|w| w.local_storage().ok().flatten())
                            {
                                let _ = storage.remove_item(STYLE_KEY);
                            }
                            profile.set(None);
                        }
                    >
                        "清除档案"
                    </button>
                </Show>
            </div>

            <Show when=move || error.get().is_some()>
                <div class="rounded-md border border-destructive/40 bg-destructive/10 px-2 py-1.5 text-[11px] text-destructive">
                    {move || error.get().unwrap_or_default()}
                </div>
            </Show>

            {move || profile.get().map(|value| view! {
                <div class="rounded-xl border px-2.5 py-2">
                    <div class="flex items-center gap-2">
                        <span class="text-[11px] font-semibold">"风格档案"</span>
                        <Show when=move || value.local_fallback>
                            <span class="rounded px-1 py-0.5 text-[9.5px]" style="background:hsl(var(--muted));color:hsl(var(--muted-foreground))">
                                "本地估算"
                            </span>
                        </Show>
                        <span class="ml-auto text-[10px]" style="color:hsl(var(--muted-foreground))">
                            {if value.source_hint.is_empty() { String::new() } else { format!("来源：{}…", value.source_hint) }}
                        </span>
                    </div>
                    <div class="mt-1.5 grid grid-cols-2 gap-x-3 gap-y-1 text-[11px]">
                        <span>"句长：" {value.sentence_label()}</span>
                        <span>"人称：" {value.perspective_label()}</span>
                        <span>"对话：" {value.dialogue_label()}</span>
                        <span>"段落：" {value.paragraph_label()}</span>
                    </div>
                    <div class="mt-1 text-[10px]" style="color:hsl(var(--muted-foreground))">
                        {format!("平均句长 {:.1} 字", value.avg_sentence_chars)}
                    </div>
                </div>
            })}
        </div>
    }
}

#[allow(dead_code)]
fn format_error(error: &ApiError) -> String {
    error.message.clone()
}
