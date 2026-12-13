//! 创作辅助面板：脑洞 / 简介 / 抽卡（对应后端 `/api/ai/{inspiration,synopsis,draw}`）。
//!
//! 三者共用一个面板，页签切换：
//!
//! | 页签 | 输入 | 输出 | 写回 |
//! |---|---|---|---|
//! | 脑洞 | 题材 / 平台 / 市场参考 | 书名 / 爽点 / 开篇候选 | 点一下 → 写入简介素材或正文 |
//! | 简介 | 书名 / 资料 / 节选 | 2–3 版简介 | 点一下 → 写进项目 `description` |
//! | 抽卡 | 提示词 + 份数 | N 份并排候选 | 点一下 → 追加到正文 |
//!
//! 「写回」是刻意的：候选**永远不自动落库**，作者点哪份才写哪份。

pub mod style;

pub use style::StyleTab;

use leptos::prelude::*;
use serde::Deserialize;
use serde_json::json;
use wasm_bindgen_futures::spawn_local;

use crate::components::{push_toast, Icon, Spinner, ToastKind};
use crate::services::{api_post, api_put, ApiError};

// ============================================================
// 数据形状（与 server-rs creative.rs 对齐）
// ============================================================

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Degraded {
    #[serde(default)]
    degraded: bool,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    raw: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InspirationData {
    #[serde(flatten)]
    meta: Degraded,
    #[serde(default)]
    titles: Vec<InspirationTitle>,
    #[serde(default)]
    hooks: Vec<InspirationHook>,
    #[serde(default)]
    openings: Vec<InspirationOpening>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct InspirationTitle {
    #[serde(default)]
    title: String,
    #[serde(default)]
    reason: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct InspirationHook {
    #[serde(default)]
    hook: String,
    #[serde(default, rename = "readerPayoff")]
    reader_payoff: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct InspirationOpening {
    #[serde(default)]
    scene: String,
    #[serde(default)]
    tension: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SynopsisData {
    #[serde(flatten)]
    meta: Degraded,
    #[serde(default)]
    synopses: Vec<SynopsisItem>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct SynopsisItem {
    #[serde(default)]
    text: String,
    #[serde(default)]
    angle: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct DrawData {
    #[serde(default)]
    candidates: Vec<DrawCandidate>,
    #[serde(default)]
    failures: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct DrawCandidate {
    #[serde(default)]
    index: u32,
    #[serde(default)]
    text: String,
    #[serde(default)]
    chars: u64,
}

// ============================================================
// 面板
// ============================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Inspiration,
    Synopsis,
    Draw,
    Style,
}

#[component]
pub fn CreativePanel(project_id: String) -> impl IntoView {
    let project_id = StoredValue::new(project_id);
    let tab = RwSignal::new(Tab::Inspiration);

    view! {
        <div class="flex h-full min-h-0 flex-col">
            <div
                class="shrink-0 flex items-center gap-2 px-3.5 py-2.5"
                style="border-bottom:0.5px solid hsl(var(--border) / 0.6)"
            >
                <Icon name="sparkles" size=13 class="text-primary"/>
                <span class="text-[12.5px] font-medium" style="color:hsl(var(--foreground))">
                    "创作助手"
                </span>
                <span class="text-[11px]" style="color:hsl(var(--muted-foreground))">
                    "脑洞 · 简介 · 抽卡"
                </span>
            </div>

            <div class="shrink-0 px-2.5 pt-2">
                <div
                    class="flex gap-1 p-0.5 rounded-xl"
                    style="background:hsl(var(--muted) / 0.5)"
                    role="tablist"
                >
                    {[
                        (Tab::Inspiration, "脑洞"),
                        (Tab::Synopsis, "简介"),
                        (Tab::Draw, "抽卡"),
                        (Tab::Style, "风格蒸馏"),
                    ]
                        .into_iter()
                        .map(|(key, label)| {
                            view! {
                                <button
                                    type="button"
                                    role="tab"
                                    aria-selected=move || (tab.get() == key).to_string()
                                    on:click=move |_| tab.set(key)
                                    class="flex-1 px-2 py-1 rounded-lg text-[11px] transition-all"
                                    style=move || {
                                        if tab.get() == key {
                                            "background:hsl(var(--background));font-weight:600;color:hsl(var(--foreground))"
                                        } else {
                                            "background:transparent;font-weight:400;color:hsl(var(--muted-foreground))"
                                        }
                                    }
                                >
                                    {label}
                                </button>
                            }
                        })
                        .collect_view()}
                </div>
            </div>

            <div class="min-h-0 flex-1 overflow-y-auto p-2.5">
                {move || match tab.get() {
                    Tab::Inspiration => view! { <InspirationTab project_id=project_id.get_value()/> }.into_any(),
                    Tab::Synopsis => view! { <SynopsisTab project_id=project_id.get_value()/> }.into_any(),
                    Tab::Draw => view! { <DrawTab project_id=project_id.get_value()/> }.into_any(),
                    Tab::Style => view! { <StyleTab/> }.into_any(),
                }}
            </div>
        </div>
    }
}

const INPUT_CLASS: &str = "w-full rounded-lg border border-input bg-background px-2.5 py-1.5 text-[12px] outline-none focus:ring-1 focus:ring-ring";
const PRIMARY_CLASS: &str = "rounded-lg bg-primary px-3 py-1.5 text-[12px] text-primary-foreground disabled:opacity-50";
const GHOST_CLASS: &str = "rounded-lg border px-2 py-1 text-[11px] hover:bg-muted/60 disabled:opacity-50";

fn error_line(message: RwSignal<Option<String>>) -> impl IntoView {
    view! {
        <Show when=move || message.get().is_some()>
            <div class="rounded-md border border-destructive/40 bg-destructive/10 px-2 py-1.5 text-[11px] text-destructive">
                {move || message.get().unwrap_or_default()}
            </div>
        </Show>
    }
}

// ============================================================
// 脑洞
// ============================================================

#[component]
fn InspirationTab(project_id: String) -> impl IntoView {
    let project_id = StoredValue::new(project_id);
    let topic = RwSignal::new(String::new());
    let genre = RwSignal::new(String::new());
    let platform = RwSignal::new("番茄".to_string());
    let market_hint = RwSignal::new(String::new());
    let count = RwSignal::new(5i64);
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let data = RwSignal::new(None::<InspirationData>);

    let run = Callback::new(move |_| {
        let topic_text = topic.get_untracked().trim().to_string();
        if topic_text.is_empty() {
            error.set(Some("先写一个题材或关键词".into()));
            return;
        }
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        error.set(None);
        let body = json!({
            "topic": topic_text,
            "genre": genre.get_untracked().trim().to_string(),
            "platform": platform.get_untracked(),
            "marketHint": market_hint.get_untracked().trim().to_string(),
            "count": count.get_untracked(),
        });
        spawn_local(async move {
            match api_post::<InspirationData, _>("/ai/inspiration", &body).await {
                Ok(value) => data.set(Some(value)),
                Err(err) => error.set(Some(err.message)),
            }
            busy.set(false);
        });
    });

    let send_to_chapter = move |text: String| {
        if crate::features::editor::insert_into_active_editor(&paragraphs_to_html(&text)) {
            push_toast(ToastKind::Success, "已写入光标处");
        } else {
            push_toast(ToastKind::Error, "先打开一章正文，再写入");
        }
    };
    let _ = project_id;

    view! {
        <div class="flex flex-col gap-2">
            <input
                class=INPUT_CLASS
                placeholder="题材 / 关键词（如：都市异闻、破产千金、机械修仙）*"
                prop:value=move || topic.get()
                on:input=move |ev| topic.set(event_target_value(&ev))
            />
            <div class="flex gap-2">
                <input
                    class=INPUT_CLASS
                    placeholder="类型（悬疑 / 言情…）"
                    prop:value=move || genre.get()
                    on:input=move |ev| genre.set(event_target_value(&ev))
                />
                <select
                    class="w-24 shrink-0 rounded-lg border border-input bg-background px-2 py-1.5 text-[12px] outline-none"
                    prop:value=move || platform.get()
                    on:change=move |ev| platform.set(event_target_value(&ev))
                >
                    {["番茄", "起点", "晋江", "七猫", "通用"].into_iter().map(|item| view! {
                        <option value=item>{item}</option>
                    }).collect_view()}
                </select>
            </div>
            <textarea
                class=INPUT_CLASS
                rows="2"
                placeholder="市场趋势参考（可选：把扫榜里的热门书名 / 卖点贴进来）"
                prop:value=move || market_hint.get()
                on:input=move |ev| market_hint.set(event_target_value(&ev))
            ></textarea>
            <div class="flex items-center gap-2">
                <label class="text-[11px]" style="color:hsl(var(--muted-foreground))">"每个维度"</label>
                <input
                    type="number"
                    min="1"
                    max="8"
                    class="w-16 rounded-lg border border-input bg-background px-2 py-1 text-[12px] outline-none"
                    prop:value=move || count.get().to_string()
                    on:input=move |ev| {
                        if let Ok(value) = event_target_value(&ev).parse::<i64>() {
                            count.set(value.clamp(1, 8));
                        }
                    }
                />
                <button class=PRIMARY_CLASS disabled=move || busy.get() on:click=move |_| run.run(())>
                    {move || if busy.get() { "生成中…" } else { "生成脑洞" }}
                </button>
            </div>

            {error_line(error)}

            <Show when=move || data.get().is_some()>
                {move || data.get().map(|value| {
                    if value.meta.degraded {
                        let raw = value.meta.raw.clone().unwrap_or_default();
                        let reason = value.meta.reason.clone().unwrap_or_default();
                        return view! {
                            <div class="rounded-xl border border-amber-500/40 bg-amber-500/10 px-2.5 py-2">
                                <div class="text-[11px] font-medium text-amber-700 dark:text-amber-300">
                                    "模型没有按 JSON 输出，下面是原文"
                                </div>
                                {(!reason.is_empty()).then(|| view! {
                                    <div class="mt-0.5 text-[10px] text-amber-700/80 dark:text-amber-300/80">{reason}</div>
                                })}
                                <div class="mt-1 whitespace-pre-wrap text-[11.5px] leading-relaxed">{raw}</div>
                            </div>
                        }.into_any();
                    }
                    let titles = value.titles.clone();
                    let hooks = value.hooks.clone();
                    let openings = value.openings.clone();
                    let send_titles = send_to_chapter;
                    let send_hooks = send_to_chapter;
                    let send_openings = send_to_chapter;
                    view! {
                        <div class="flex flex-col gap-3 pt-1">
                            <Section title="书名">
                                {titles.into_iter().map(|item| {
                                    let text = item.title.clone();
                                    let write = format!("《{}》", item.title);
                                    view! {
                                        <CandidateRow
                                            headline=text
                                            detail=item.reason
                                            on_insert=Callback::new(move |_| send_titles(write.clone()))
                                        />
                                    }
                                }).collect_view()}
                            </Section>
                            <Section title="爽点">
                                {hooks.into_iter().map(|item| {
                                    let text = item.hook.clone();
                                    let detail = item.reader_payoff.clone();
                                    view! {
                                        <CandidateRow
                                            headline=text.clone()
                                            detail=detail
                                            on_insert=Callback::new(move |_| send_hooks(text.clone()))
                                        />
                                    }
                                }).collect_view()}
                            </Section>
                            <Section title="开篇钩子">
                                {openings.into_iter().map(|item| {
                                    let text = item.scene.clone();
                                    let detail = item.tension.clone();
                                    view! {
                                        <CandidateRow
                                            headline=text.clone()
                                            detail=detail
                                            on_insert=Callback::new(move |_| send_openings(text.clone()))
                                        />
                                    }
                                }).collect_view()}
                            </Section>
                        </div>
                    }.into_any()
                })}
            </Show>
        </div>
    }
}

#[component]
fn Section(title: &'static str, children: Children) -> impl IntoView {
    view! {
        <div class="flex flex-col gap-1">
            <div class="text-[11px] font-semibold" style="color:hsl(var(--foreground))">{title}</div>
            {children()}
        </div>
    }
}

/// 一条候选：主文 + 说明 + 「写入」。
#[component]
fn CandidateRow(
    headline: String,
    detail: String,
    on_insert: Callback<()>,
) -> impl IntoView {
    let detail_shown = !detail.is_empty();
    view! {
        <div class="rounded-xl border px-2 py-1.5">
            <div class="flex items-start gap-2">
                <div class="min-w-0 flex-1">
                    <div class="text-[12px] break-words">{headline}</div>
                    <Show when=move || detail_shown>
                        <div class="mt-0.5 text-[10.5px]" style="color:hsl(var(--muted-foreground))">
                            {detail.clone()}
                        </div>
                    </Show>
                </div>
                <button class=GHOST_CLASS on:click=move |_| on_insert.run(())>"写入"</button>
            </div>
        </div>
    }
}

// ============================================================
// 简介
// ============================================================

#[component]
fn SynopsisTab(project_id: String) -> impl IntoView {
    let project_id = StoredValue::new(project_id);
    let materials = RwSignal::new(String::new());
    let sample = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let data = RwSignal::new(None::<SynopsisData>);
    let saving = RwSignal::new(None::<usize>);

    let run = Callback::new(move |_| {
        let materials_text = materials.get_untracked().trim().to_string();
        let sample_text = sample.get_untracked().trim().to_string();
        if materials_text.is_empty() && sample_text.is_empty() {
            error.set(Some("至少填「书籍资料」或「正文节选」之一".into()));
            return;
        }
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        error.set(None);
        let body = json!({
            "materials": materials_text,
            "sample": sample_text,
            "count": 3,
        });
        spawn_local(async move {
            match api_post::<SynopsisData, _>("/ai/synopsis", &body).await {
                Ok(value) => data.set(Some(value)),
                Err(err) => error.set(Some(err.message)),
            }
            busy.set(false);
        });
    });

    // 写进项目简介（`PUT /projects/:id`，只带 description）。
    let save = Callback::new(move |(index, text): (usize, String)| {
        let pid = project_id.get_value();
        if pid.is_empty() {
            push_toast(ToastKind::Error, "缺少项目 id");
            return;
        }
        if saving.get_untracked().is_some() {
            return;
        }
        saving.set(Some(index));
        spawn_local(async move {
            let body = json!({ "description": text });
            match api_put::<serde_json::Value, _>(&format!("/projects/{pid}"), &body).await {
                Ok(_) => push_toast(ToastKind::Success, "简介已保存到这本书"),
                Err(err) => push_toast(ToastKind::Error, format!("保存失败：{}", err.message)),
            }
            saving.set(None);
        });
    });

    view! {
        <div class="flex flex-col gap-2">
            <textarea
                class=INPUT_CLASS
                rows="4"
                placeholder="书籍资料：人物 / 设定 / 主线 / 已有章节摘要…"
                prop:value=move || materials.get()
                on:input=move |ev| materials.set(event_target_value(&ev))
            ></textarea>
            <textarea
                class=INPUT_CLASS
                rows="3"
                placeholder="正文节选（可选，用来抽取真实卖点）"
                prop:value=move || sample.get()
                on:input=move |ev| sample.set(event_target_value(&ev))
            ></textarea>
            <div class="flex items-center gap-2">
                <button class=PRIMARY_CLASS disabled=move || busy.get() on:click=move |_| run.run(())>
                    {move || if busy.get() { "生成中…" } else { "生成简介" }}
                </button>
                <span class="text-[10.5px]" style="color:hsl(var(--muted-foreground))">
                    "生成 3 个不同切入角度的版本"
                </span>
            </div>

            {error_line(error)}

            {move || data.get().map(|value| {
                if value.meta.degraded {
                    let raw = value.meta.raw.clone().unwrap_or_default();
                    return view! {
                        <div class="rounded-xl border border-amber-500/40 bg-amber-500/10 px-2.5 py-2">
                            <div class="text-[11px] font-medium text-amber-700 dark:text-amber-300">
                                "模型没有按 JSON 输出，下面是原文"
                            </div>
                            <div class="mt-1 whitespace-pre-wrap text-[11.5px] leading-relaxed">{raw}</div>
                        </div>
                    }.into_any();
                }
                let items = value.synopses;
                view! {
                    <div class="flex flex-col gap-2 pt-1">
                        {items.into_iter().enumerate().map(|(index, item)| {
                            let text = item.text.clone();
                            let saving_now = saving.get() == Some(index);
                            view! {
                                <div class="rounded-xl border px-2.5 py-2">
                                    <div class="flex items-center gap-2">
                                        <span class="text-[10.5px]" style="color:hsl(var(--muted-foreground))">
                                            {format!("版本 {} · {}", index + 1, item.angle)}
                                        </span>
                                        <button
                                            class=GHOST_CLASS
                                            disabled=move || saving.get().is_some()
                                            on:click=move |_| save.run((index, text.clone()))
                                        >
                                            {if saving_now { "保存中…" } else { "用这版" }}
                                        </button>
                                    </div>
                                    <div class="mt-1 whitespace-pre-wrap text-[12px] leading-relaxed">
                                        {item.text.clone()}
                                    </div>
                                </div>
                            }
                        }).collect_view()}
                    </div>
                }.into_any()
            })}
        </div>
    }
}

// ============================================================
// 抽卡
// ============================================================

#[component]
fn DrawTab(project_id: String) -> impl IntoView {
    let project_id = StoredValue::new(project_id);
    let prompt = RwSignal::new(String::new());
    let count = RwSignal::new(3i64);
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let data = RwSignal::new(None::<DrawData>);

    let run = Callback::new(move |_| {
        let prompt_text = prompt.get_untracked().trim().to_string();
        if prompt_text.is_empty() {
            error.set(Some("先写要生成什么的提示词".into()));
            return;
        }
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        error.set(None);
        let body = json!({
            "prompt": prompt_text,
            "count": count.get_untracked(),
        });
        spawn_local(async move {
            match api_post::<DrawData, _>("/ai/draw", &body).await {
                Ok(value) => data.set(Some(value)),
                Err(err) => error.set(Some(err.message)),
            }
            busy.set(false);
        });
    });

    let write = move |text: String| {
        if crate::features::editor::insert_into_active_editor(&paragraphs_to_html(&text)) {
            push_toast(ToastKind::Success, "已写入光标处");
        } else {
            push_toast(ToastKind::Error, "先打开一章正文，再写入");
        }
    };
    let _ = project_id;

    view! {
        <div class="flex flex-col gap-2">
            <textarea
                class=INPUT_CLASS
                rows="4"
                placeholder="提示词：想生成什么（如：写主角在雨夜推开旧书店门的开头，300 字）"
                prop:value=move || prompt.get()
                on:input=move |ev| prompt.set(event_target_value(&ev))
            ></textarea>
            <div class="flex items-center gap-2">
                <label class="text-[11px]" style="color:hsl(var(--muted-foreground))">"抽几份"</label>
                <select
                    class="rounded-lg border border-input bg-background px-2 py-1 text-[12px] outline-none"
                    prop:value=move || count.get().to_string()
                    on:change=move |ev| {
                        if let Ok(value) = event_target_value(&ev).parse::<i64>() {
                            count.set(value.clamp(2, 4));
                        }
                    }
                >
                    <option value="2">"2 份"</option>
                    <option value="3">"3 份"</option>
                    <option value="4">"4 份"</option>
                </select>
                <button class=PRIMARY_CLASS disabled=move || busy.get() on:click=move |_| run.run(())>
                    {move || if busy.get() { "生成中…" } else { "抽卡" }}
                </button>
                <span class="text-[10.5px]" style="color:hsl(var(--muted-foreground))">
                    "并排生成，挑一份写进正文"
                </span>
            </div>

            {error_line(error)}

            <Show when=move || busy.get()>
                <Spinner/>
            </Show>

            {move || data.get().map(|value| {
                let candidates = value.candidates;
                let failures = value.failures;
                view! {
                    <div class="flex flex-col gap-2 pt-1">
                        {(!failures.is_empty()).then(|| view! {
                            <div class="rounded-md border border-amber-500/40 bg-amber-500/10 px-2 py-1.5 text-[10.5px] text-amber-700 dark:text-amber-300">
                                {format!("{} 份生成失败（其余已显示）", failures.len())}
                            </div>
                        })}
                        <div class="grid gap-2 sm:grid-cols-2">
                            {candidates.into_iter().map(|candidate| {
                                let text = candidate.text.clone();
                                let write = write;
                                view! {
                                    <div class="flex min-h-0 flex-col rounded-xl border p-2">
                                        <div class="flex items-center gap-2">
                                            <span class="text-[10.5px] font-medium" style="color:hsl(var(--muted-foreground))">
                                                {format!("#{} · {} 字", candidate.index + 1, candidate.chars)}
                                            </span>
                                            <button
                                                class=format!("ml-auto {GHOST_CLASS}")
                                                on:click=move |_| write(text.clone())
                                            >
                                                "用这份"
                                            </button>
                                        </div>
                                        <div class="mt-1 max-h-72 overflow-y-auto whitespace-pre-wrap text-[12px] leading-relaxed">
                                            {candidate.text.clone()}
                                        </div>
                                    </div>
                                }
                            }).collect_view()}
                        </div>
                    </div>
                }
            })}
        </div>
    }
}

/// 纯文本 → 段落 HTML。
///
/// 编辑器（TipTap）对插入内容按 HTML 解析：纯文本里的换行会被当成空白吃掉，
/// 一段候选插进去就变成一行。这里按空行切段、段内换行转 `<br>`，
/// 与手写台正文的段落结构一致。
pub fn paragraphs_to_html(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    trimmed
        .split("\n\n")
        .filter(|block| !block.trim().is_empty())
        .map(|block| {
            let escaped = escape_html(block.trim());
            format!("<p>{}</p>", escaped.replace('\n', "<br>"))
        })
        .collect::<Vec<_>>()
        .join("")
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// 统一错误展示（`ApiError` → 文案），面板里只用到 message。
#[allow(dead_code)]
fn format_error(error: &ApiError) -> String {
    error.message.clone()
}
