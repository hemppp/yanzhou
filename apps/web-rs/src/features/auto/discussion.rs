//! 讨论回看面板（对应 React `discuss/DiscussionTimelinePanel.tsx`）。
//!
//! 数据源：
//! - `GET /plugins/autowrite/pipeline`        取阶段清单（顺带拿服务端的中文段名）
//! - `GET /plugins/autowrite/pipeline/turns`  `?stage=<段>` 或 `?chapter=<章号>` 读落库发言
//!
//! 动机与 React 版一致：讨论早就落库（`agent_memory` 的 `exp.stage.<段>.turn<N>` /
//! `exp.ch<N>.turn<M>`），但只在实时 SSE 里出现过 —— 跑完就没了。
//! 这里把它按发生顺序读回来：**这段剧情是谁、怎么讨论出来的**。

use leptos::prelude::*;

use crate::components::{EmptyState, Spinner};

use super::api::{fetch_pipeline, fetch_turns, DiscussionTurn, STAGE_FALLBACK};
use super::ui::{error_view, fmt_time, PanelHeader};

#[component]
pub fn DiscussionPanel(project_id: String) -> impl IntoView {
    let pid = StoredValue::new(project_id);
    let tick = RwSignal::new(0u32);
    // 选中的来源：段 key 或章号，二选一。
    let stage = RwSignal::new(None::<String>);
    let chapter = RwSignal::new(None::<i64>);

    // 阶段清单：优先取服务端（避免前端另抄一份段名），失败时用兜底表。
    let stages = LocalResource::new(move || {
        let _ = tick.get();
        let pid = pid.get_value();
        async move {
            match fetch_pipeline(&pid).await {
                Ok(status) => status
                    .view
                    .map(|view| {
                        view.stages
                            .into_iter()
                            .map(|s| {
                                let label = if s.label.is_empty() {
                                    s.key.clone()
                                } else {
                                    s.label
                                };
                                (s.key, label)
                            })
                            .collect::<Vec<_>>()
                    })
                    .filter(|list| !list.is_empty())
                    .unwrap_or_else(fallback_stages),
                // 阶段清单失败不阻断回看：用兜底表，发言仍可读。
                Err(_) => fallback_stages(),
            }
        }
    });

    // 默认停在「剧情总纲」——最常要看的那一段。
    Effect::new(move |_| {
        if stage.get_untracked().is_none() && chapter.get_untracked().is_none() {
            if let Some(list) = stages.get() {
                let pick = list
                    .iter()
                    .find(|(key, _)| key == "plot")
                    .map(|(key, _)| key.clone())
                    .or_else(|| list.first().map(|(key, _)| key.clone()));
                stage.set(pick);
            }
        }
    });

    let turns = LocalResource::new(move || {
        let _ = tick.get();
        let selected_stage = stage.get();
        let selected_chapter = chapter.get();
        let pid = pid.get_value();
        async move {
            match (selected_stage.clone(), selected_chapter) {
                (None, None) => Ok(Vec::<DiscussionTurn>::new()),
                (stage_key, order) => {
                    fetch_turns(&pid, stage_key, order).await.map(|view| view.turns)
                }
            }
        }
    });

    let loading = Signal::derive(move || turns.get().is_none());

    view! {
        <div class="flex h-full min-h-0 flex-col bg-background text-foreground">
            <PanelHeader
                title="讨论回看"
                hint="这段剧情是谁、怎么讨论出来的 · 按发生顺序"
                loading=loading
                tick=tick
            />

            <div class="shrink-0 space-y-2 border-b border-border/60 px-4 py-2.5">
                <div class="flex flex-wrap items-center gap-1.5">
                    {move || {
                        let list = stages.get().unwrap_or_default();
                        list.into_iter()
                            .map(|(key, label)| {
                                let key_for_click = key.clone();
                                let key_for_check = key.clone();
                                let on = move || {
                                    chapter.get().is_none()
                                        && stage.get().as_deref() == Some(key_for_check.as_str())
                                };
                                view! {
                                    <button
                                        type="button"
                                        class=move || {
                                            if on() {
                                                "rounded-full border border-primary/50 bg-primary/10 px-2.5 py-0.5 text-[11px] text-foreground"
                                            } else {
                                                "rounded-full border border-border/70 px-2.5 py-0.5 text-[11px] text-muted-foreground hover:bg-muted"
                                            }
                                        }
                                        on:click=move |_| {
                                            chapter.set(None);
                                            stage.set(Some(key_for_click.clone()));
                                        }
                                    >
                                        {label}
                                    </button>
                                }
                            })
                            .collect_view()
                    }}
                    <span class="ml-1 text-[11px] text-muted-foreground">"或章号"</span>
                    <input
                        type="number"
                        min="1"
                        class="w-16 rounded border border-border/70 bg-background px-1.5 py-0.5 text-[11px] outline-none"
                        placeholder="章"
                        prop:value=move || {
                            chapter.get().map(|n| n.to_string()).unwrap_or_default()
                        }
                        on:input=move |ev| {
                            let raw = event_target_value(&ev);
                            let trimmed = raw.trim();
                            if trimmed.is_empty() {
                                chapter.set(None);
                            } else if let Ok(order) = trimmed.parse::<i64>() {
                                chapter.set(Some(order.max(1)));
                            }
                        }
                    />
                </div>
            </div>

            <div class="min-h-0 flex-1 overflow-y-auto p-4">
                {move || match turns.get() {
                    None => view! { <Spinner/> }.into_any(),
                    Some(Err(err)) => error_view(err),
                    Some(Ok(list)) if list.is_empty() => view! {
                        <EmptyState
                            title="这里还没有发言".to_string()
                            hint="这一段（或这一章）可能还没跑过讨论。跑过之后再回来看，就能读到每个角色说了什么。".to_string()
                        />
                    }.into_any(),
                    Some(Ok(list)) => view! {
                        <ol class="mx-auto max-w-3xl space-y-3">
                            {list
                                .into_iter()
                                .map(|turn| {
                                    let short = if turn.short.is_empty() {
                                        turn.name.chars().next().map(|c| c.to_string()).unwrap_or_default()
                                    } else {
                                        turn.short.clone()
                                    };
                                    let color = if turn.color.is_empty() {
                                        "hsl(var(--primary))".to_string()
                                    } else {
                                        turn.color.clone()
                                    };
                                    let avatar_style = format!(
                                        "background:{color}22;color:{color};border:0.5px solid {color}66"
                                    );
                                    let name = if turn.name.is_empty() {
                                        turn.agent.clone()
                                    } else {
                                        turn.name.clone()
                                    };
                                    let meta = format!("第 {} 位发言 · {}", turn.turn, fmt_time(turn.at));
                                    view! {
                                        <li class="flex gap-2.5">
                                            <span
                                                class="flex h-6 w-6 shrink-0 items-center justify-center rounded-full text-[11px] font-medium"
                                                style=avatar_style
                                                aria-hidden="true"
                                            >
                                                {short}
                                            </span>
                                            <div class="min-w-0 flex-1">
                                                <div class="flex items-center gap-1.5">
                                                    <span class="text-xs font-medium text-foreground">{name}</span>
                                                    <span class="text-[10px] text-muted-foreground">{meta}</span>
                                                </div>
                                                <div class="mt-0.5 whitespace-pre-wrap break-words text-sm leading-relaxed text-foreground/90">
                                                    {turn.text}
                                                </div>
                                            </div>
                                        </li>
                                    }
                                })
                                .collect_view()}
                        </ol>
                    }.into_any(),
                }}
            </div>
        </div>
    }
}

fn fallback_stages() -> Vec<(String, String)> {
    STAGE_FALLBACK
        .iter()
        .map(|(key, label)| (key.to_string(), label.to_string()))
        .collect()
}
