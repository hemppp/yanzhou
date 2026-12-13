//! 正文阅读面板（对应 React `manuscript/ManuscriptPanel.tsx`，只读）。
//!
//! 数据源：`GET /chapters/projects/:id`（非插件路由，sidecar 未启动也能读）。
//! 左侧章节目录、右侧正文、顶部全书统计。
//!
//! ★ 只读：编辑仍在手写台的编辑器里做 —— auto 模式不该长出第二套编辑器，
//!   否则两处写同一章会互相覆盖。这里只回答「写出来了吗 / 写得怎么样」。
//!
//! ★ 正文渲染**一律纯文本**：内容来自模型产出，直接 `inner_html` 注入 DOM
//!   会把任意标签 / 脚本带进页面（XSS）。这里先用 `html_to_text` 文本化，
//!   再用 `whitespace-pre-wrap` 保留空行与缩进。

use leptos::prelude::*;

use crate::components::{EmptyState, Spinner};
use crate::features::writing::models::Chapter;

use super::api::fetch_chapters;
use super::ui::{error_view, fmt_num, html_to_text, PanelHeader};

#[component]
pub fn ManuscriptPanel(project_id: String) -> impl IntoView {
    let pid = StoredValue::new(project_id);
    let tick = RwSignal::new(0u32);
    // 选中章 id（存 id 而非章号：刷新后仍停在原章，章被删则回落到第一章）。
    let selected_id = RwSignal::new(None::<String>);

    let chapters = LocalResource::new(move || {
        let _ = tick.get();
        let pid = pid.get_value();
        async move {
            let mut list = fetch_chapters(&pid).await?;
            list.sort_by_key(|chapter| chapter.order);
            Ok::<_, crate::services::ApiError>(list)
        }
    });

    let loading = Signal::derive(move || chapters.get().is_none());

    view! {
        <div class="flex h-full min-h-0 flex-col bg-background text-foreground">
            <PanelHeader
                title="正文阅读"
                hint="只读：AI 长跑写出来的章节会一章一章出现在这里"
                loading=loading
                tick=tick
            />
            <div class="min-h-0 flex-1">
                {move || match chapters.get() {
                    None => view! { <div class="p-4"><Spinner/></div> }.into_any(),
                    Some(Err(err)) => view! { <div class="p-4">{error_view(err)}</div> }.into_any(),
                    Some(Ok(list)) if list.is_empty() => view! {
                        <div class="p-4">
                            <EmptyState
                                title="这本书还没有章节".to_string()
                                hint="去「流水线」面板跑到试写 / 长跑，写出来的章会一章一章出现在这里。".to_string()
                            />
                        </div>
                    }.into_any(),
                    Some(Ok(list)) => render_reader(list, selected_id),
                }}
            </div>
        </div>
    }
}

fn render_reader(chapters: Vec<Chapter>, selected_id: RwSignal<Option<String>>) -> AnyView {
    let total_words: i64 = chapters.iter().map(|chapter| chapter.word_count).sum();
    let count = chapters.len();
    let avg = if count > 0 { total_words / count as i64 } else { 0 };

    // 导航高亮：选中 id 必须在当前章节列表内，否则高亮第一章（章被删 / 重排的兜底）。
    let known_ids: Vec<String> = chapters.iter().map(|chapter| chapter.id.clone()).collect();
    let first_id = known_ids.first().cloned();
    let current_id = Signal::derive(move || {
        selected_id
            .get()
            .filter(|id| known_ids.iter().any(|known| known == id))
            .or_else(|| first_id.clone())
    });

    let nav = chapters
        .iter()
        .map(|chapter| {
            let id_for_check = chapter.id.clone();
            let id_for_click = chapter.id.clone();
            let title = if chapter.title.is_empty() {
                "（无标题）".to_string()
            } else {
                chapter.title.clone()
            };
            let words = chapter.word_count;
            let order = chapter.order;
            view! {
                <button
                    type="button"
                    class=move || {
                        if current_id.get().as_deref() == Some(id_for_check.as_str()) {
                            "flex w-full flex-col gap-0.5 border-l-2 border-primary bg-primary/10 px-2.5 py-1.5 text-left"
                        } else {
                            "flex w-full flex-col gap-0.5 border-l-2 border-transparent px-2.5 py-1.5 text-left hover:bg-muted/60"
                        }
                    }
                    on:click=move |_| selected_id.set(Some(id_for_click.clone()))
                >
                    <span class="flex items-baseline gap-1.5">
                        <span class="shrink-0 text-[10.5px] tabular-nums text-muted-foreground">
                            {format!("第 {order} 章")}
                        </span>
                        {if words > 0 {
                            view! {
                                <span class="ml-auto shrink-0 text-[10px] tabular-nums text-muted-foreground/75">
                                    {format!("{} 字", fmt_num(words))}
                                </span>
                            }.into_any()
                        } else {
                            view! {}.into_any()
                        }}
                    </span>
                    <span class="truncate text-[11px] text-muted-foreground">{title}</span>
                </button>
            }
        })
        .collect_view();

    // ★ 正文必须**响应式**：点目录只改 `selected_id`，若正文在函数里一次性算好，
    //   点击后右栏不会换章（React 版同样用 useMemo 依赖 selectedId 解决）。
    //   这里把章节快照塞进 StoredValue，正文闭包只读信号。
    let chapters = StoredValue::new(chapters);
    let body = move || {
        let selected = selected_id
            .get()
            .and_then(|id| {
                chapters.with_value(|list| {
                    list.iter().find(|chapter| chapter.id == id).cloned()
                })
            })
            .or_else(|| chapters.with_value(|list| list.first().cloned()));
        let Some(chapter) = selected else {
            return view! {
                <div class="flex h-full items-center justify-center text-[11.5px] text-muted-foreground">
                    "从左边选一章开始读。"
                </div>
            }
            .into_any();
        };
        let title = if chapter.title.is_empty() {
            "（无标题）".to_string()
        } else {
            chapter.title.clone()
        };
        let text = html_to_text(&chapter.content);
        let words = if chapter.word_count > 0 {
            chapter.word_count
        } else {
            text.chars().count() as i64
        };
        let status = chapter.status_label().to_string();
        view! {
            <div class="mx-auto max-w-[680px] px-6 py-5">
                <h2 class="text-[13px] font-semibold text-foreground">
                    {format!("第 {} 章　{title}", chapter.order)}
                </h2>
                <div class="mt-1 text-[10.5px] text-muted-foreground">
                    {format!("{} 字 · {status}", fmt_num(words))}
                </div>
                {if text.is_empty() {
                    view! {
                        <p class="mt-3 text-[11.5px] text-muted-foreground">
                            "这一章还没正文（只有章节条目）—— 长跑交付后才会有内容。"
                        </p>
                    }.into_any()
                } else {
                    view! {
                        // 纯文本渲染：`white-space: pre-wrap` 保留原文空行与缩进。
                        <div class="mt-3 whitespace-pre-wrap break-words text-[12.5px] leading-relaxed text-foreground/90">
                            {text}
                        </div>
                    }.into_any()
                }}
            </div>
        }
        .into_any()
    };

    view! {
        <div class="flex h-full min-h-0 flex-col">
            <div class="shrink-0 border-b border-border/60 px-4 py-2 text-[10.5px] text-muted-foreground">
                {format!("共 {count} 章 · 总 {} 字 · 平均 {} 字/章", fmt_num(total_words), fmt_num(avg))}
            </div>
            <div class="flex min-h-0 flex-1">
                <nav class="w-48 shrink-0 overflow-y-auto border-r border-border/60 py-1.5" aria-label="章节目录">
                    {nav}
                </nav>
                <section class="min-h-0 flex-1 overflow-y-auto" aria-label="正文">
                    {body}
                </section>

            </div>
        </div>
    }
    .into_any()
}
