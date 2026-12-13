//! 本章计划面板（对应 React `pipeline/ChapterPlanGraphPanel.tsx` 的文本版）。
//!
//! 数据源：`GET /plugins/autowrite/pipeline` 里 `beats` 阶段的契约文本
//! （`stages.beats.artifact`）。**没有独立的 chapter-plan 路由** ——
//! 节拍卡的真源就是这段阶段契约（见后端 `pipeline/beats.ts` 的文件头说明），
//! 另建一张表会出现「文本说的」和「库里记的」两份真源。
//!
//! 展示：把《章节大纲与节拍卡》按章拆成卡片（章号 / 本章功能 / 各拍 / 章末钩子）。
//! 解析不出来时**原样展示全文**，绝不丢内容。

use leptos::prelude::*;

use crate::components::{EmptyState, Spinner};

use super::api::fetch_pipeline;
use super::ui::{error_view, parse_beat_cards, BeatCardView, PanelHeader};

#[component]
pub fn ChapterPlanPanel(project_id: String) -> impl IntoView {
    let pid = StoredValue::new(project_id);
    let tick = RwSignal::new(0u32);

    let plan = LocalResource::new(move || {
        let _ = tick.get();
        let pid = pid.get_value();
        async move {
            let status = fetch_pipeline(&pid).await?;
            let artifact = status
                .view
                .and_then(|view| {
                    view.stages
                        .into_iter()
                        .find(|stage| stage.key == "beats")
                        .and_then(|stage| stage.artifact)
                })
                .unwrap_or_default();
            Ok::<_, crate::services::ApiError>(artifact)
        }
    });

    let loading = Signal::derive(move || plan.get().is_none());

    view! {
        <div class="flex h-full min-h-0 flex-col bg-background text-foreground">
            <PanelHeader
                title="本章计划"
                hint="《章节大纲与节拍卡》：每章分几拍、每拍的目标 / 阻碍 / 结果"
                loading=loading
                tick=tick
            />
            <div class="min-h-0 flex-1 overflow-y-auto p-4">
                {move || match plan.get() {
                    None => view! { <Spinner/> }.into_any(),
                    Some(Err(err)) => error_view(err),
                    Some(Ok(artifact)) if artifact.trim().is_empty() => view! {
                        <EmptyState
                            title="还没有章节计划".to_string()
                            hint="节拍卡由「章节大纲与节拍卡」阶段产出（流水线跑到 beats 段并定稿后，这里就会有内容）。".to_string()
                        />
                    }.into_any(),
                    Some(Ok(artifact)) => {
                        let cards = parse_beat_cards(&artifact);
                        if cards.is_empty() {
                            // 解析不出结构：原样展示，绝不丢内容。
                            view! {
                                <div class="mx-auto max-w-3xl">
                                    <div class="mb-2 text-[11px] text-muted-foreground">
                                        "未能解析出逐章卡片，以下为契约原文："
                                    </div>
                                    <pre class="whitespace-pre-wrap break-words rounded-lg bg-muted/40 px-4 py-3 text-xs leading-relaxed text-foreground/90">
                                        {artifact}
                                    </pre>
                                </div>
                            }
                            .into_any()
                        } else {
                            view! {
                                <div class="mx-auto max-w-3xl space-y-3">
                                    {cards.into_iter().map(render_card).collect_view()}
                                </div>
                            }
                            .into_any()
                        }
                    }
                }}
            </div>
        </div>
    }
}

fn render_card(card: BeatCardView) -> AnyView {
    let title = if card.order > 0 {
        format!("第 {} 章", card.order)
    } else if card.title.is_empty() {
        "未编号章节".to_string()
    } else {
        card.title.clone()
    };
    view! {
        <section class="rounded-xl border border-border/50 px-4 py-3">
            <div class="flex items-baseline gap-2">
                <span class="text-sm font-semibold text-foreground">{title}</span>
                {if card.purpose.is_empty() {
                    view! {}.into_any()
                } else {
                    view! {
                        <span class="min-w-0 truncate text-[11px] text-muted-foreground" title=card.purpose.clone()>
                            {card.purpose.clone()}
                        </span>
                    }.into_any()
                }}
            </div>

            {if card.beats.is_empty() {
                view! {}.into_any()
            } else {
                view! {
                    <ul class="mt-2 space-y-1">
                        {card
                            .beats
                            .into_iter()
                            .map(|beat| {
                                view! {
                                    <li class="whitespace-pre-wrap break-words rounded bg-muted/40 px-2.5 py-1.5 text-xs leading-relaxed text-foreground/90">
                                        {beat}
                                    </li>
                                }
                            })
                            .collect_view()}
                    </ul>
                }.into_any()
            }}

            {if card.hook.is_empty() {
                view! {}.into_any()
            } else {
                view! {
                    <div class="mt-2 text-xs text-foreground/80">
                        <span class="text-muted-foreground">"章末钩子："</span>
                        {card.hook.clone()}
                    </div>
                }.into_any()
            }}

            {if card.extra.is_empty() {
                view! {}.into_any()
            } else {
                view! {
                    <div class="mt-2 space-y-0.5">
                        {card
                            .extra
                            .into_iter()
                            .map(|line| {
                                view! {
                                    <div class="whitespace-pre-wrap break-words text-[11px] text-muted-foreground">
                                        {line}
                                    </div>
                                }
                            })
                            .collect_view()}
                    </div>
                }.into_any()
            }}
        </section>
    }
    .into_any()
}
