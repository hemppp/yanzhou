//! 章节「修改对比」按钮 + 内嵌分屏面板 —— 直接把当前正文区域分成两半对照：左栏修改前（AI 写入前快照） vs 右栏修改后（当前正文）。
//!
//! 对应 React 版 `apps/plugins/manual/workbench/web/editor/ChapterDiffDialog.tsx`。
//!
//! - 入口：章节标题下的元信息行（`pages/project.rs` 的 `render_panel` 编辑器分支）；
//!   点「修改对比」不是另开弹窗，而是把编辑区原地换成该面板（编辑器仅隐藏不卸载），
//!   再点一次或点「返回正文」/ Esc 回到正文编辑器；
//! - 快照：ChapterProposalDialog 点「确认替换 / 确认追加」时写入 localStorage
//!   （见 `features/ai/proposal.rs` + `features/ai/diff.rs` 的 `DiffSnapshot`）；
//! - **分屏对齐**：按 `diff_paragraphs` 的对齐块逐行渲染（一行 = 一个对齐块，
//!   左右两栏共用同一滚动容器），同一处改动在左右两栏处于同一水平位置；一侧没有
//!   内容的行用占位文字补齐，不再各自过滤后独立滚动导致错位；
//! - **改动位置高亮**：每处改动有行号徽标 + 对应侧底色与左侧色条（删除红、新增绿、
//!   替换左红右绿），顶栏显示「共 N 处改动」与「上一处 / 下一处」跳转，当前定位
//!   到的改动有描边；
//! - 右页取**当前正文**（编辑器 `content` 信号）而非快照里的 after：确认后作者若又
//!   手动改了几句，这里看到的仍是「修改前 → 现在」的完整差异；
//! - 没有快照时给出说明，而不是空白页或报错。

use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;

use crate::features::ai::diff::{
    count_changes, diff_paragraphs, load_chapter_diff_snapshot, DiffBlock, SegmentKind,
};
use crate::features::ai::html_to_paragraph_text;
use crate::features::ai::proposal::render_segments;

const DEL_COLOR: &str = "hsl(var(--destructive))";
const INS_COLOR: &str = "hsl(var(--state-done, 142 71% 45%))";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowKind {
    Equal,
    Change,
    Del,
    Ins,
}

/// 由对齐块的两栏内容推导改动类型（web-rs 的 `DiffBlock` 不带 kind 字段）。
fn row_kind(block: &DiffBlock) -> RowKind {
    if block.left.is_empty() {
        RowKind::Ins
    } else if block.right.is_empty() {
        RowKind::Del
    } else if block.left.iter().all(|s| s.kind == SegmentKind::Equal)
        && block.right.iter().all(|s| s.kind == SegmentKind::Equal)
    {
        RowKind::Equal
    } else {
        RowKind::Change
    }
}

/// 改动位置的行号徽标颜色
fn marker_color(kind: RowKind) -> &'static str {
    match kind {
        RowKind::Del => DEL_COLOR,
        RowKind::Ins => INS_COLOR,
        _ => "hsl(var(--primary))",
    }
}

/// 单元格底色 + 左侧色条：命中改动的一侧高亮，另一侧空占位用浅灰底
fn cell_style(kind: RowKind, left: bool) -> &'static str {
    if kind == RowKind::Equal {
        return "";
    }
    let is_del = left && matches!(kind, RowKind::Del | RowKind::Change);
    let is_ins = !left && matches!(kind, RowKind::Ins | RowKind::Change);
    if is_del {
        "background:hsl(var(--destructive) / 0.07);box-shadow:inset 3px 0 0 hsl(var(--destructive) / 0.65)"
    } else if is_ins {
        "background:hsl(var(--state-done, 142 71% 45%) / 0.09);box-shadow:inset 3px 0 0 hsl(var(--state-done, 142 71% 45%) / 0.7)"
    } else {
        "background:hsl(var(--muted) / 0.25)"
    }
}

/// 把第 `change_no` 处改动滚动到滚动容器中部（`data-change-index` 行）。
fn scroll_to_change(container: &NodeRef<leptos::html::Div>, change_no: usize) {
    let Some(root) = container.get_untracked() else {
        return;
    };
    let Ok(Some(el)) = root.query_selector(&format!("[data-change-index=\"{change_no}\"]")) else {
        return;
    };
    let Ok(func) = js_sys::Reflect::get(&el, &JsValue::from_str("scrollIntoView")) else {
        return;
    };
    let Ok(func) = func.dyn_into::<js_sys::Function>() else {
        return;
    };
    let opts = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&opts, &JsValue::from_str("block"), &JsValue::from_str("center"));
    let _ = js_sys::Reflect::set(
        &opts,
        &JsValue::from_str("behavior"),
        &JsValue::from_str("smooth"),
    );
    let _ = func.call1(&el, &opts);
}

/// 元信息行里的「修改对比」开关按钮：点一下把编辑区换成左右分屏对照，再点一下返回正文。
#[component]
pub fn ChapterDiffButton(
    /// 是否处于分屏改动对照态（由编辑器面板 owner 持有，与面板显隐共用）
    open: RwSignal<bool>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="inline-flex items-center gap-1 rounded px-1.5 py-0.5 transition-colors hover:bg-muted"
            style=move || {
                if open.get() {
                    "background:hsl(var(--primary) / 0.12);color:hsl(var(--primary))"
                } else {
                    ""
                }
            }
            title=move || {
                if open.get() {
                    "当前：分屏改动对照 · 点一下返回正文"
                } else {
                    "把当前正文区域分成左右两半，对照最近一次 AI 修改前后"
                }
            }
            aria-label="修改对比"
            aria-pressed=move || if open.get() { "true" } else { "false" }
            on:click=move |_| open.update(|value| *value = !*value)
        >
            <span aria-hidden="true">"⇄"</span>
            <span>"修改对比"</span>
        </button>
    }
}

/// 内嵌分屏改动对照面板（左：修改前 / 右：当前正文，逐行对齐 + 改动位置高亮）。
#[component]
pub fn ChapterDiffPanel(
    chapter_id: String,
    content: RwSignal<String>,
    on_close: Callback<()>,
) -> impl IntoView {
    // 快照在弹窗挂载时读一次（每次打开都是新挂载的弹窗）。
    let snapshot = load_chapter_diff_snapshot(&chapter_id);
    let has_snapshot = snapshot.is_some();
    let before_text = snapshot.as_ref().map(|s| s.before.clone()).unwrap_or_default();
    let snapshot_at = snapshot.as_ref().map(|s| s.at).unwrap_or(0.0);
    let time_label = format_snapshot_time(snapshot_at);

    // Esc 关闭
    let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
        "keydown",
        move |ev| {
            let ev: web_sys::KeyboardEvent = ev.unchecked_into();
            if ev.key().to_lowercase() == "escape" {
                on_close.run(());
            }
        },
    );
    on_cleanup(move || listener.remove());

    // 当前定位到的改动序号（1 基；0 表示无改动）
    let active = RwSignal::new(1usize);
    let scroll_ref = NodeRef::<leptos::html::Div>::new();

    let before_for_body = before_text.clone();
    let body = move || {
        if !has_snapshot {
            return view! {
                <div class="flex flex-1 flex-col items-center justify-center gap-3 px-4 text-center text-xs leading-7" style="color:hsl(var(--muted-foreground))">
                    <div>
                        "本章还没有可对比的修改记录。"
                        <br/>
                        "AI 通过对话确认替换或追加正文后，会自动保留修改前的内容，再点「修改对比」就能看到左右对照。"
                    </div>
                    <button
                        type="button"
                        aria-label="返回正文"
                        class="rounded-chip border px-3 py-1 text-xs transition-colors"
                        style="border-color:hsl(var(--border));color:hsl(var(--foreground))"
                        on:click=move |_| on_close.run(())
                    >
                        "返回正文"
                    </button>
                </div>
            }
            .into_any();
        }

        let before = before_for_body.clone();
        let after = html_to_paragraph_text(&content.get());
        let blocks = diff_paragraphs(&before, &after);
        let (added, removed) = count_changes(&blocks);
        let before_len = before.chars().count();
        let after_len = after.chars().count();
        let change_count = blocks
            .iter()
            .filter(|b| row_kind(b) != RowKind::Equal)
            .count();
        let active_no = if change_count == 0 {
            0
        } else {
            active.get().clamp(1, change_count)
        };

        // ---- 逐行对齐渲染 ----
        let mut change_no = 0usize;
        let rows: Vec<AnyView> = blocks
            .iter()
            .map(|block| {
                let kind = row_kind(block);
                let changed = kind != RowKind::Equal;
                if changed {
                    change_no += 1;
                }
                let n = change_no;
                let is_active = changed && n == active_no;

                let marker_style = format!(
                    "color:{}",
                    if changed { marker_color(kind) } else { "transparent" }
                );
                // 与正文一致的阅读字体 / 字号，让对照看起来就是「正文分成左右两半」
                let body_text = "font-family:var(--yz-font-reading, serif);font-size:clamp(15px,1.6vw,17px);line-height:1.9;color:hsl(var(--foreground));";
                let left_style = format!("{body_text}{}", cell_style(kind, true));
                let right_style = format!(
                    "{body_text}border-color:hsl(var(--border));{}",
                    cell_style(kind, false)
                );
                let row_style = format!(
                    "grid-template-columns:22px minmax(0,1fr) minmax(0,1fr);{}",
                    if is_active {
                        "outline:1px solid hsl(var(--primary) / 0.5);outline-offset:-1px"
                    } else {
                        ""
                    }
                );

                let left_inner: AnyView = if block.left.is_empty() {
                    view! {
                        <span style="color:hsl(var(--muted-foreground))">"（此处新增）"</span>
                    }
                    .into_any()
                } else {
                    render_segments(&block.left)
                };
                let right_inner: AnyView = if block.right.is_empty() {
                    view! {
                        <span style="color:hsl(var(--muted-foreground))">"（此处删除）"</span>
                    }
                    .into_any()
                } else {
                    render_segments(&block.right)
                };

                let change_index_attr = if changed {
                    n.to_string()
                } else {
                    String::new()
                };
                let marker_text = if changed { n.to_string() } else { String::new() };

                view! {
                    <div class="grid" data-change-index=change_index_attr style=row_style>
                        <div
                            class="mc-num flex items-start justify-center pt-3 text-[10px] font-semibold"
                            style=marker_style
                        >
                            {marker_text}
                        </div>
                        <div
                            data-diff-side="before"
                            class="min-w-0 whitespace-pre-wrap break-words px-3 py-2"
                            style=left_style
                        >
                            {left_inner}
                        </div>
                        <div
                            data-diff-side="after"
                            class="min-w-0 whitespace-pre-wrap break-words border-l px-3 py-2"
                            style=right_style
                        >
                            {right_inner}
                        </div>
                    </div>
                }
                .into_any()
            })
            .collect();

        let rows_view: AnyView = if rows.is_empty() {
            view! {
                <div class="px-4 py-10 text-center text-xs" style="color:hsl(var(--muted-foreground))">
                    "（修改前后均为空）"
                </div>
            }
            .into_any()
        } else {
            rows.into_iter().collect_view().into_any()
        };

        let active_display = if change_count == 0 {
            String::new()
        } else {
            format!("{active_no} / {change_count}")
        };

        view! {
            <>
                // 轻量统计行：字数 / 增删 / 改动处数 + 逐处跳转 + 退出对照（无卡片、无标题栏）
                <div
                    class="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-1 pb-2 text-xs"
                    style="color:hsl(var(--muted-foreground))"
                >
                    <span class="mc-num">
                        "修改前 "
                        <b style="color:hsl(var(--foreground))">{before_len}</b>
                        " 字 → 修改后 "
                        <b style="color:hsl(var(--foreground))">{after_len}</b>
                        " 字"
                    </span>
                    {(removed > 0).then(|| view! {
                        <span class="mc-num" style=format!("color:{DEL_COLOR}")>{format!("−{removed} 字")}</span>
                    })}
                    {(added > 0).then(|| view! {
                        <span class="mc-num" style=format!("color:{INS_COLOR}")>{format!("+{added} 字")}</span>
                    })}
                    {(change_count > 0).then(|| view! {
                        <span class="mc-num">
                            "共 "
                            <b style="color:hsl(var(--foreground))">{change_count}</b>
                            " 处改动"
                        </span>
                    })}
                    {(!time_label.is_empty()).then(|| view! {
                        <span class="mc-num">{time_label.clone()}</span>
                    })}
                    <span class="ml-auto flex items-center gap-1">
                        {(change_count > 0).then(|| {
                            let prev_no = if active_no <= 1 { change_count } else { active_no - 1 };
                            let next_no = if active_no >= change_count { 1 } else { active_no + 1 };
                            view! {
                                <>
                                    <button
                                        type="button"
                                        aria-label="上一处改动"
                                        class="inline-flex items-center gap-0.5 rounded-chip px-1.5 py-0.5 text-xs transition-colors hover:bg-muted"
                                        style="color:hsl(var(--foreground))"
                                        on:click=move |_| {
                                            active.set(prev_no);
                                            scroll_to_change(&scroll_ref, prev_no);
                                        }
                                    >
                                        "▲ 上一处"
                                    </button>
                                    <span class="mc-num tabular-nums" aria-label="当前改动序号">
                                        {active_display.clone()}
                                    </span>
                                    <button
                                        type="button"
                                        aria-label="下一处改动"
                                        class="inline-flex items-center gap-0.5 rounded-chip px-1.5 py-0.5 text-xs transition-colors hover:bg-muted"
                                        style="color:hsl(var(--foreground))"
                                        on:click=move |_| {
                                            active.set(next_no);
                                            scroll_to_change(&scroll_ref, next_no);
                                        }
                                    >
                                        "下一处 ▼"
                                    </button>
                                </>
                            }
                        })}
                        <button
                            type="button"
                            aria-label="返回正文"
                            class="ml-1 rounded-chip px-1.5 py-0.5 text-xs transition-colors hover:bg-muted"
                            style="color:hsl(var(--muted-foreground))"
                            on:click=move |_| on_close.run(())
                        >
                            "退出对照"
                        </button>
                    </span>
                </div>

                // 分屏改动对照：同一滚动容器 + 逐行对齐，改动位置高亮
                <div
                    node_ref=scroll_ref
                    class="mc-scrollbar relative min-h-0 flex-1 overflow-y-auto"
                >
                    <div
                        class="sticky top-0 z-10 grid text-xs"
                        style="grid-template-columns:22px minmax(0,1fr) minmax(0,1fr);background:hsl(var(--background) / 0.88);backdrop-filter:blur(6px);color:hsl(var(--muted-foreground));border-bottom:1px solid hsl(var(--border))"
                    >
                        <div aria-hidden="true"></div>
                        <div class="flex items-center justify-between gap-2 px-3 py-1.5">
                            <span class="font-medium" style="color:hsl(var(--foreground))">"修改前"</span>
                            <span class="mc-num" style="color:hsl(var(--muted-foreground))">
                                {format!("{before_len} 字")}
                            </span>
                        </div>
                        <div
                            class="flex items-center justify-between gap-2 border-l px-3 py-1.5"
                            style="border-color:hsl(var(--border))"
                        >
                            <span class="font-medium" style="color:hsl(var(--foreground))">
                                "修改后"
                                <span style="color:hsl(var(--muted-foreground));font-weight:400">"（当前正文）"</span>
                            </span>
                            <span class="mc-num" style="color:hsl(var(--muted-foreground))">
                                {format!("{after_len} 字")}
                            </span>
                        </div>
                    </div>
                    {rows_view}
                </div>

                {(change_count == 0).then(|| view! {
                    <div class="shrink-0 pt-2 text-xs" style="color:hsl(var(--muted-foreground))">
                        "修改前后正文一致。"
                    </div>
                })}
            </>
        }
        .into_any()
    };

    view! {
        <section
            aria-label="章节修改对比"
            class="flex h-[70vh] min-h-[420px] flex-col overflow-hidden pt-1"
        >
            {body}
        </section>
    }
}

/// 快照记录时间：当天只显示 `记录于 HH:MM`，跨天带日期。
fn format_snapshot_time(ms: f64) -> String {
    if !(ms > 0.0) {
        return String::new();
    }
    let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(ms));
    let now = js_sys::Date::new_0();
    let same_day = date.get_full_year() == now.get_full_year()
        && date.get_month() == now.get_month()
        && date.get_date() == now.get_date();
    let clock = format!("{:02}:{:02}", date.get_hours(), date.get_minutes());
    if same_day {
        format!("记录于 {clock}")
    } else {
        format!("记录于 {}-{} {clock}", date.get_month() + 1, date.get_date())
    }
}
