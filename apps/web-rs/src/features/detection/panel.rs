//! 自动实体识别面板。
//!
//! React 版把识别流程完全藏在编辑器后台（`useAutoEntityDetection`）；
//! 这里显式呈现：
//! 1. 选择章节 → 点「扫描当前章节」；
//! 2. 按类型分组查看候选（名字 / 置信度 / 是否已存在）；
//! 3. 全选 / 反选 / 逐项勾选；
//! 4. 「写入所选」批量走 domain 的 POST 接口，成功 toast、失败留在面板。
//!
//! 先用算法识别地点和角色（不需要配置 AI），配置了 AI 时会再识别物品 / 事件并兜底核对地点和角色。
//! 角色候选显示可补充的别名；命中已有角色且带新别名时标「已有角色 · 补充别名」，
//! 写入时走 `merge-aliases`（只增不删）。
//! 「保存后自动扫描」是可选开关（默认关）。

use leptos::prelude::*;
use wasm_bindgen::JsCast;

use super::detector::{
    auto_after_save_enabled, set_auto_after_save_enabled, Candidate, CandidateKind,
    CandidatePayload, EntityDetector, ScanStatus,
};

/// 供协调者接线的便捷函数。
///
/// ```ignore
/// use crate::features::detection::detection_panel;
/// // 在 dock / 路由里：
/// let view = detection_panel(project_id);
/// ```
pub fn detection_panel(project_id: String) -> AnyView {
    view! { <DetectionPanel project_id=project_id/> }.into_any()
}

#[component]
pub fn DetectionPanel(project_id: String) -> impl IntoView {
    let detector = EntityDetector::for_project(project_id.clone());
    let auto_enabled = RwSignal::new(auto_after_save_enabled());
    let selected_chapter = RwSignal::new(String::new());
    // 外部入口（地点面板「识别地点」）请求的待扫描章节；空串表示最新章节。
    let pending_scan = RwSignal::new(super::take_pending_scan());

    {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "nm:detection-scan-request",
            move |ev| {
                let ev: web_sys::CustomEvent = ev.unchecked_into();
                let chapter_id = js_sys::Reflect::get(
                    &ev.detail(),
                    &wasm_bindgen::JsValue::from_str("chapterId"),
                )
                .ok()
                .and_then(|value| value.as_string())
                .unwrap_or_default();
                pending_scan.set(Some(chapter_id));
            },
        );
        on_cleanup(move || listener.remove());
    }

    let pid_for_chapters = project_id.clone();
    let chapters = LocalResource::new(move || {
        let project_id = pid_for_chapters.clone();
        async move { crate::features::writing::api::list_chapters(&project_id).await }
    });

    // 章节列表加载后默认选最新章节（order 最大）。
    Effect::new(move |_| {
        if !selected_chapter.get_untracked().is_empty() {
            return;
        }
        if let Some(Ok(mut list)) = chapters.get() {
            list.sort_by_key(|chapter| chapter.order);
            if let Some(latest) = list.last() {
                selected_chapter.set(latest.id.clone());
            }
        }
    });

    // 外部请求扫描：等章节列表加载完、且当前不忙时选中目标章节并立即扫描。
    Effect::new(move |_| {
        let Some(requested) = pending_scan.get() else {
            return;
        };
        if matches!(
            detector.state.get().status,
            ScanStatus::Scanning | ScanStatus::Saving
        ) {
            return;
        }
        let Some(Ok(mut list)) = chapters.get() else {
            return;
        };
        list.sort_by_key(|chapter| chapter.order);
        let chosen = if requested.trim().is_empty() {
            list.last()
        } else {
            list.iter()
                .find(|chapter| chapter.id == requested)
                .or_else(|| list.last())
        };
        pending_scan.set(None);
        match chosen {
            Some(chapter) => {
                let chapter_id = chapter.id.clone();
                selected_chapter.set(chapter_id.clone());
                detector.scan_chapter(Some(chapter_id));
            }
            None => detector.report_error("没有可扫描的章节"),
        }
    });

    // EntityDetector 与 RwSignal 都是 Copy，可以安全地被多个 'static 闭包捕获。
    let state = detector.state;

    let scan_now = move |_| {
        let mut chapter_id = selected_chapter.get_untracked();
        if chapter_id.is_empty() {
            if let Some(Ok(mut list)) = chapters.get_untracked() {
                list.sort_by_key(|chapter| chapter.order);
                if let Some(latest) = list.last() {
                    chapter_id = latest.id.clone();
                    selected_chapter.set(chapter_id.clone());
                }
            }
        }
        if chapter_id.is_empty() {
            detector.report_error("没有可扫描的章节");
        } else {
            detector.scan_chapter(Some(chapter_id));
        }
    };

    let busy = move || {
        matches!(
            state.get().status,
            ScanStatus::Scanning | ScanStatus::Saving
        )
    };

    let scan_button_label = move || match state.get().status {
        ScanStatus::Scanning => "扫描中…",
        ScanStatus::Saving => "写入中…",
        _ => "扫描当前章节",
    };

    view! {
        <div class="h-full flex flex-col bg-background text-foreground">
            <div class="px-4 py-3 border-b border-border/50 space-y-3">
                <div class="flex items-center justify-between gap-2">
                    <div class="min-w-0">
                        <div class="nm-panel-title">"自动实体识别"</div>
                        <div class="mt-0.5 text-xs text-muted-foreground">
                            "先用算法识别地点和角色（无需配置 AI），勾选后写入项目；配置 AI 后会再识别物品 / 事件并兜底核对地点和角色。"
                        </div>
                    </div>
                    <button
                        type="button"
                        class="nm-btn-apple-primary shrink-0"
                        style="height:32px;white-space:nowrap"
                        disabled=busy
                        on:click=scan_now
                    >
                        {scan_button_label}
                    </button>
                </div>

                <div class="flex items-center gap-2">
                    <span class="text-xs text-muted-foreground shrink-0">"章节"</span>
                    <div class="min-w-0 flex-1">
                        {move || match chapters.get() {
                            None => view! {
                                <span class="text-xs text-muted-foreground">"加载章节…"</span>
                            }
                            .into_any(),
                            Some(Err(error)) => view! {
                                <span class="text-xs text-destructive">{error.to_string()}</span>
                            }
                            .into_any(),
                            Some(Ok(mut list)) => {
                                list.sort_by_key(|chapter| chapter.order);
                                if list.is_empty() {
                                    view! {
                                        <span class="text-xs text-muted-foreground">"暂无章节"</span>
                                    }
                                    .into_any()
                                } else {
                                    view! {
                                        <select
                                            class="nm-input"
                                            style="height:32px;font-size:13px"
                                            prop:value=move || selected_chapter.get()
                                            on:change=move |ev| {
                                                selected_chapter.set(event_target_value(&ev))
                                            }
                                        >
                                            {list
                                                .into_iter()
                                                .map(|chapter| {
                                                    let id = chapter.id.clone();
                                                    let label = format!(
                                                        "第 {} 章 · {}",
                                                        chapter.order,
                                                        chapter.title
                                                    );
                                                    view! { <option value=id>{label}</option> }
                                                })
                                                .collect_view()}
                                        </select>
                                    }
                                    .into_any()
                                }
                            }
                        }}
                    </div>
                </div>

                <label class="flex items-center gap-2 text-xs text-muted-foreground select-none">
                    <input
                        type="checkbox"
                        prop:checked=move || auto_enabled.get()
                        on:change=move |ev| {
                            let enabled = event_target_checked(&ev);
                            auto_enabled.set(enabled);
                            set_auto_after_save_enabled(enabled);
                        }
                    />
                    <span>
                        "保存后自动扫描（未配置 AI 时只识别地点和角色）"
                    </span>
                </label>
            </div>

            {move || match detector.state.get().error.clone() {
                Some(text) => view! {
                    <div class="mx-4 mt-3 rounded-lg border border-destructive/40 bg-destructive/10 px-4 py-3 text-sm text-destructive break-words">
                        {text}
                    </div>
                }
                .into_any(),
                None => view! {}.into_any(),
            }}

            {move || {
                let state = detector.state.get();
                match state.notice.clone() {
                    Some(text) => view! {
                        <div class="mx-4 mt-3 rounded-lg border border-emerald-200 bg-emerald-50 px-4 py-2 text-sm text-emerald-700">
                            {text}
                        </div>
                    }
                    .into_any(),
                    None => view! {}.into_any(),
                }
            }}

            <div class="flex-1 overflow-y-auto px-4 py-3">
                {move || {
                    let state = detector.state.get();
                    if state.candidates.is_empty() {
                        return view! {
                            <div class="flex h-full items-center justify-center py-12">
                                <div class="max-w-sm text-center text-sm text-muted-foreground">
                                    {if state.status == ScanStatus::Scanning {
                                        "正在扫描，请稍候…".to_string()
                                    } else {
                                        "还没有扫描结果。选择章节后点击「扫描当前章节」，没有配置 AI 也能识别地点和角色。".to_string()
                                    }}
                                </div>
                            </div>
                        }
                        .into_any();
                    }

                    let summary = state.summary();
                    let selected = state.selected_count();
                    view! {
                        <div class="flex items-center justify-between gap-2 mb-3">
                            <div class="min-w-0 text-xs text-muted-foreground">
                                <span class="text-foreground">{summary}</span>
                                <span class="ml-2">{format!("已勾选 {selected}")}</span>
                            </div>
                            <div class="flex items-center gap-1.5 shrink-0">
                                <button
                                    type="button"
                                    class="nm-btn-apple-ghost"
                                    on:click=move |_| detector.select_all()
                                >
                                    "全选"
                                </button>
                                <button
                                    type="button"
                                    class="nm-btn-apple-ghost"
                                    on:click=move |_| detector.invert()
                                >
                                    "反选"
                                </button>
                            </div>
                        </div>

                        {CandidateKind::ALL
                            .into_iter()
                            .map(|kind| {
                                let indices: Vec<usize> = state
                                    .candidates
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, candidate)| candidate.kind == kind)
                                    .map(|(index, _)| index)
                                    .collect();
                                if indices.is_empty() {
                                    return view! {}.into_any();
                                }
                                let new_count = indices
                                    .iter()
                                    .filter(|&&index| !state.candidates[index].duplicate)
                                    .count();
                                let total = indices.len();
                                view! {
                                    <section class="mb-4">
                                        <div class="mb-1.5 flex items-center justify-between">
                                            <span class="text-xs font-medium text-foreground">
                                                {kind.label()}
                                            </span>
                                            <span class="text-xs text-muted-foreground">
                                                {format!("{new_count} 个新 / 共 {total}")}
                                            </span>
                                        </div>
                                        <div class="space-y-1">
                                            {indices
                                                .into_iter()
                                                .map(|index| {
                                                    render_candidate(
                                                        &detector,
                                                        index,
                                                        state.candidates[index].clone(),
                                                    )
                                                })
                                                .collect_view()}
                                        </div>
                                    </section>
                                }
                                .into_any()
                            })
                            .collect_view()}
                    }
                    .into_any()
                }}
            </div>

            <div class="border-t border-border/50 px-4 py-3 flex items-center gap-2">
                <button
                    type="button"
                    class="nm-btn-apple-primary"
                    style="height:32px"
                    disabled=move || {
                        let state = detector.state.get();
                        state.selected_count() == 0
                            || matches!(state.status, ScanStatus::Scanning | ScanStatus::Saving)
                    }
                    on:click=move |_| detector.write_selected()
                >
                    {move || {
                        let state = detector.state.get();
                        if state.status == ScanStatus::Saving {
                            "写入中…".to_string()
                        } else {
                            format!("写入所选（{}）", state.selected_count())
                        }
                    }}
                </button>
                <button
                    type="button"
                    class="nm-btn-apple-ghost"
                    disabled=busy
                    on:click=move |_| detector.reset()
                >
                    "清空结果"
                </button>
            </div>
        </div>
    }
}

/// 单条候选：复选框 + 名称 + 类型 + 置信度 + 描述。
fn render_candidate(detector: &EntityDetector, index: usize, candidate: Candidate) -> AnyView {
    let detail = detector.clone();
    let checked = move || {
        detail
            .state
            .get()
            .candidates
            .get(index)
            .map(|candidate| candidate.selected)
            .unwrap_or(false)
    };
    // 复选框可用条件：新候选，或「已有角色 · 补充别名」（duplicate 但可写）。
    let disabled = move || {
        detail
            .state
            .get()
            .candidates
            .get(index)
            .map(|candidate| !candidate.selectable())
            .unwrap_or(true)
    };
    let toggle = {
        let detector = detector.clone();
        move |_| detector.toggle(index)
    };

    let confidence = match candidate.confidence {
        Some(value) if value.is_finite() => {
            if value <= 1.0 {
                format!("{:.0}%", value * 100.0)
            } else {
                format!("{:.0}%", value)
            }
        }
        _ => "—".to_string(),
    };
    let description = clip(&candidate.description, 100);
    let aliases = match &candidate.payload {
        CandidatePayload::Character { aliases, .. } => aliases.clone(),
        _ => Vec::new(),
    };
    let supplement_alias = candidate.duplicate && candidate.character_existing_id().is_some();

    view! {
        <label class="flex items-start gap-2 rounded-lg border border-border/50 px-3 py-2 hover:bg-foreground/[0.03]">
            <input
                type="checkbox"
                class="mt-0.5"
                prop:checked=checked
                disabled=disabled
                on:change=toggle
            />
            <div class="min-w-0 flex-1">
                <div class="flex flex-wrap items-center gap-x-2 gap-y-0.5">
                    <span class="text-sm text-foreground break-words">{candidate.name}</span>
                    <span class="rounded bg-foreground/5 px-1.5 py-0.5 text-xs text-muted-foreground">
                        {candidate.kind.label()}
                    </span>
                    <span class="rounded border border-border/60 px-1.5 py-0.5 text-xs text-muted-foreground">
                        {candidate.source.label()}
                    </span>
                    <span class="text-xs text-muted-foreground">
                        {format!("置信度 {confidence}")}
                    </span>
                    {if supplement_alias {
                        view! {
                            <span class="rounded bg-amber-100 px-1.5 py-0.5 text-xs text-amber-700">
                                "已有角色 · 补充别名"
                            </span>
                        }
                        .into_any()
                    } else if candidate.duplicate {
                        view! {
                            <span class="rounded bg-amber-100 px-1.5 py-0.5 text-xs text-amber-700">
                                "已存在"
                            </span>
                        }
                        .into_any()
                    } else {
                        view! {}.into_any()
                    }}
                </div>
                {if description.is_empty() {
                    view! {}.into_any()
                } else {
                    view! {
                        <div class="mt-0.5 text-xs text-muted-foreground break-words">
                            {description}
                        </div>
                    }
                    .into_any()
                }}
                {if aliases.is_empty() {
                    view! {}.into_any()
                } else {
                    view! {
                        <div class="mt-0.5 text-xs text-muted-foreground break-words">
                            {format!("别名：{}", aliases.join("、"))}
                        </div>
                    }
                    .into_any()
                }}
            </div>
        </label>
    }
    .into_any()
}

fn clip(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars).collect();
    out.push('…');
    out
}
