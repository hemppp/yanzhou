//! 选区气泡菜单（对应 React `SelectionMenu.tsx` 的格式动作 + 伏笔 / 标记）。
//!
//! 显示条件：活动编辑器有非空选区、选区文字非空白、且焦点不在输入框 / 查找条。
//! 位置取自 JS 的 `window.getSelection().getRangeAt(0).getBoundingClientRect()`
//! （`EditorHandle::selection_snapshot`），用 `position: fixed` 渲染到 body
//! （Leptos `Portal`），避免被面板的 overflow 裁剪。
//!
//! 按钮：
//! - 加粗 / 斜体 / 下划线 / 高亮：调用 JS 句柄的 `toggleBold` 等；
//! - 批注：派发带 detail 的 `nm:selection-annotate`，由
//!   [`AnnotationDialog`](super::AnnotationDialog) 建 `custom` 标注；
//! - 伏笔：就地展开内联表单（说明 + 类型），创建 `foreshadow` 记录并在选区上
//!   建一条 `type = "foreshadow"` 的标注，派发 `nm:annotations-changed` 让高亮层
//!   重新拉取，同时派发 `nm:entities-changed` 让伏笔面板刷新；
//! - 标记：打开 [`EarmarkDialog`](super::EarmarkDialog) 记书角标记（可关联 /
//!   新建伏笔）。
//!
//! 未做：滚动关闭（内层滚动容器不冒泡，需要 capture 监听）。选区变化/失焦/
//! Esc 都会关闭；滚出视口后的陈旧浮层属于已知降级。

use leptos::portal::Portal;
use leptos::prelude::*;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::spawn_local;

use crate::components::{push_toast, ToastKind};
use crate::features::entities::{annotations, foreshadows};

use super::annotation_dialog::{dispatch_annotations_changed, resolve_project_id};
use super::earmark_dialog::EarmarkDialog;
use super::{
    active_selection_snapshot, add_document_listener, chapter_order, dispatch_custom_event,
    dispatch_entities_changed, find_bar_open, focus_in_input, remove_document_listener, sleep_ms,
    stored_current_chapter_id, with_active_editor, SelectionRect,
};

const GAP: f64 = 8.0;
const EDGE: f64 = 8.0;
/// 估算尺寸只用于“上方是否放得下 / 水平夹紧”；实际宽度用 `max-content`。
const MENU_EST_WIDTH: f64 = 300.0;
const MENU_EST_HEIGHT: f64 = 40.0;
/// 内联伏笔表单的固定宽度与估算高度（用于选择展开方向）。
const FORM_WIDTH: f64 = 320.0;
const FORM_EST_HEIGHT: f64 = 340.0;
/// 拖选过程中选区变化很频繁，稳定后才显示。
const DEBOUNCE_MS: i32 = 120;

/// 「伏笔」内联表单要提交的选区快照。
#[derive(Clone, Debug)]
struct PendingSelection {
    text: String,
    from: u32,
    to: u32,
    chapter_id: String,
}

fn viewport_size() -> (f64, f64) {
    web_sys::window()
        .map(|w| {
            (
                w.inner_width().ok().and_then(|v| v.as_f64()).unwrap_or(1024.0),
                w.inner_height().ok().and_then(|v| v.as_f64()).unwrap_or(768.0),
            )
        })
        .unwrap_or((1024.0, 768.0))
}

/// 视口内定位：默认贴选区上方；上方放不下且下方放得下才翻到下方。
/// 返回 `(center_x, y, below)`，配合 `translate(-50%, …)` 使用。
fn compute_placement(rect: SelectionRect, est_width: f64, est_height: f64) -> (f64, f64, bool) {
    let (viewport_w, viewport_h) = viewport_size();

    let above_fits = rect.top - GAP - est_height >= EDGE;
    let below_fits = rect.bottom + GAP + est_height <= viewport_h - EDGE;
    let below = !above_fits && below_fits;
    let y = if below { rect.bottom + GAP } else { rect.top - GAP };

    let half = est_width / 2.0;
    let max_x = (viewport_w - half - EDGE).max(half + EDGE);
    let x = (rect.left + rect.width / 2.0).clamp(half + EDGE, max_x);
    (x, y, below)
}

/// 表单定位：贴选区下方（放不下翻上方），横向居中并夹紧到视口内。
fn form_style(rect: SelectionRect) -> String {
    let (viewport_w, viewport_h) = viewport_size();

    let center = rect.left + rect.width / 2.0;
    let left = (center - FORM_WIDTH / 2.0)
        .clamp(EDGE, (viewport_w - FORM_WIDTH - EDGE).max(EDGE));

    let below_top = rect.bottom + GAP;
    let above_top = rect.top - GAP - FORM_EST_HEIGHT;
    let top = if below_top + FORM_EST_HEIGHT <= viewport_h - EDGE {
        below_top
    } else if above_top >= EDGE {
        above_top
    } else if rect.bottom < viewport_h / 2.0 {
        below_top
    } else {
        above_top
    };
    let top = top.clamp(EDGE, (viewport_h - FORM_EST_HEIGHT - EDGE).max(EDGE));

    format!(
        "position: fixed; left: {left}px; top: {top}px; width: {FORM_WIDTH}px; z-index: 9999;"
    )
}

/// “批注”按钮派发带 detail 的 DOM 事件，交给 [`AnnotationDialog`] 打开对话框。
///
/// detail 合同（与对话框读取端保持一致）：
/// ```text
/// { text: string, from: number, to: number, chapterId: string, x: number, y: number }
/// ```
/// - `from` / `to` 是 ProseMirror 文档位置（不是字符串下标）；
/// - `chapterId` 取 `localStorage["nm:web-rs:current-chapter"]`，项目页未写入时为空串；
/// - `x` / `y` 是气泡菜单的视口定位（`px`，x 为中心点），供对话框贴着选区弹出。
///
/// [`AnnotationDialog`]: super::AnnotationDialog
fn dispatch_annotate_event(text: &str, from: u32, to: u32, x: f64, y: f64) {
    let detail = js_sys::Object::new();
    let set = |key: &str, value: &JsValue| {
        let _ = js_sys::Reflect::set(&detail, &JsValue::from_str(key), value);
    };
    set("text", &JsValue::from_str(text));
    set("from", &JsValue::from_f64(from as f64));
    set("to", &JsValue::from_f64(to as f64));
    set("chapterId", &JsValue::from_str(&stored_current_chapter_id()));
    set("x", &JsValue::from_f64(x));
    set("y", &JsValue::from_f64(y));
    dispatch_custom_event("nm:selection-annotate", detail.as_ref());
}

#[component]
pub fn SelectionMenu() -> impl IntoView {
    let visible = RwSignal::new(false);
    let x = RwSignal::new(0.0f64);
    let y = RwSignal::new(0.0f64);
    let below = RwSignal::new(false);
    // 防抖代际：每次 schedule +1，旧计时器醒来后直接退出。
    let generation = RwSignal::new(0u32);
    // 最近一次可测量的选区矩形（表单展开时菜单已隐藏，靠它定位）。
    let last_rect = RwSignal::new(None::<SelectionRect>);

    // ---- 「伏笔」内联表单状态 ----
    let form_open = RwSignal::new(false);
    let form_position = RwSignal::new(String::new());
    let pending = RwSignal::new(None::<PendingSelection>);
    let fs_description = RwSignal::new(String::new());
    let fs_type = RwSignal::new("motivation".to_string());
    let fs_error = RwSignal::new(None::<String>);
    let fs_busy = RwSignal::new(false);

    // ---- 「标记」对话框 ----
    let earmark_open = RwSignal::new(false);

    let schedule = move || {
        let current_generation = generation.get_untracked().wrapping_add(1);
        generation.set(current_generation);

        // 表单 / 对话框打开期间不弹工具栏：输入框的选区变化不应唤醒菜单。
        if form_open.get_untracked() || earmark_open.get_untracked() {
            visible.set(false);
            return;
        }

        // 快速路径：选区已塌缩 / 为空 → 立即隐藏，不必等防抖。
        match active_selection_snapshot() {
            Some(snapshot) if !snapshot.empty && !snapshot.text.trim().is_empty() => {}
            _ => {
                visible.set(false);
                return;
            }
        }

        spawn_local(async move {
            sleep_ms(DEBOUNCE_MS).await;
            if generation.get_untracked() != current_generation {
                return;
            }
            if form_open.get_untracked() || earmark_open.get_untracked() {
                visible.set(false);
                return;
            }
            // 查找条打开 / 焦点在输入框时不弹，避免和搜索选区打架。
            if find_bar_open() || focus_in_input() {
                visible.set(false);
                return;
            }
            match active_selection_snapshot() {
                Some(snapshot) if !snapshot.empty && !snapshot.text.trim().is_empty() => {
                    // 编辑器失焦时 DOM 选区可能给出全 0 矩形，视为不可测量。
                    match snapshot.rect {
                        Some(rect) if rect.width > 0.0 || rect.height > 0.0 => {
                            last_rect.set(Some(rect));
                            let (next_x, next_y, next_below) =
                                compute_placement(rect, MENU_EST_WIDTH, MENU_EST_HEIGHT);
                            x.set(next_x);
                            y.set(next_y);
                            below.set(next_below);
                            visible.set(true);
                        }
                        _ => visible.set(false),
                    }
                }
                _ => visible.set(false),
            }
        });
    };

    // selectionchange 不保证冒泡到 window，用 document 监听。
    let selection_listener = add_document_listener("selectionchange", move |_| schedule());
    {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "mouseup",
            move |_| schedule(),
        );
        on_cleanup(move || listener.remove());
    }
    {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "keydown",
            move |ev| {
                let ev: web_sys::KeyboardEvent = ev.unchecked_into();
                if ev.key().to_lowercase() == "escape" {
                    if form_open.get_untracked() && !fs_busy.get_untracked() {
                        form_open.set(false);
                        pending.set(None);
                    }
                    visible.set(false);
                }
            },
        );
        on_cleanup(move || listener.remove());
    }
    {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "blur",
            move |_| visible.set(false),
        );
        on_cleanup(move || listener.remove());
    }
    on_cleanup(move || {
        if let Some(id) = selection_listener {
            remove_document_listener(id);
        }
    });

    let style = move || {
        format!(
            "position: fixed; left: {}px; top: {}px; transform: translate(-50%, {}); z-index: 9999; width: max-content;",
            x.get(),
            y.get(),
            if below.get() { "0" } else { "-100%" }
        )
    };

    let hide = move || {
        visible.set(false);
    };

    // ---- 打开「伏笔」内联表单 ----
    let open_foreshadow_form = move || {
        let Some(snapshot) = active_selection_snapshot() else {
            return;
        };
        if snapshot.text.trim().is_empty() {
            return;
        }
        let text = snapshot.text.trim().to_string();
        pending.set(Some(PendingSelection {
            text: text.clone(),
            from: snapshot.from,
            to: snapshot.to,
            chapter_id: stored_current_chapter_id(),
        }));
        fs_description.set(text);
        fs_type.set("motivation".to_string());
        fs_error.set(None);
        fs_busy.set(false);
        match snapshot.rect.or(last_rect.get_untracked()) {
            Some(rect) => form_position.set(form_style(rect)),
            None => form_position.set(format!(
                "position: fixed; left: 50%; top: 20%; transform: translateX(-50%); width: {FORM_WIDTH}px; z-index: 9999;"
            )),
        }
        visible.set(false);
        form_open.set(true);
    };

    // ---- 创建伏笔 + 选区标注 ----
    let create_foreshadow = move || {
        if fs_busy.get_untracked() {
            return;
        }
        let Some(selection) = pending.get_untracked() else {
            fs_error.set(Some("选区已失效，请重新选择文字".to_string()));
            return;
        };
        let description = fs_description.get_untracked().trim().to_string();
        if description.is_empty() {
            fs_error.set(Some("请填写伏笔说明".to_string()));
            return;
        }
        if selection.chapter_id.trim().is_empty() {
            fs_error.set(Some(
                "缺少当前章节（项目页未写入 nm:web-rs:current-chapter）".to_string(),
            ));
            return;
        }
        let project = resolve_project_id(None);
        if project.is_empty() {
            fs_error.set(Some("缺少项目 id，无法创建伏笔".to_string()));
            return;
        }

        let foreshadow_type = fs_type.get_untracked();
        let chapter = selection.chapter_id.clone();
        let selected_text = selection.text.clone();
        let start_offset = selection.from as i64;
        let end_offset = selection.to as i64;

        fs_busy.set(true);
        fs_error.set(None);

        spawn_local(async move {
            let order = chapter_order(&project, &chapter).await;
            let foreshadow_body = serde_json::json!({
                "projectId": project,
                "description": description,
                "type": foreshadow_type,
                "status": "planted",
                "seedChapter": order,
                "seedText": selected_text,
            });
            let created = match foreshadows::create(&project, &foreshadow_body).await {
                Ok(data) => data,
                Err(err) => {
                    fs_busy.set(false);
                    let message = format!("创建伏笔失败：{}", err.message);
                    fs_error.set(Some(message.clone()));
                    push_toast(ToastKind::Error, message);
                    return;
                }
            };
            let foreshadow_id = created
                .get("id")
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_string();
            if foreshadow_id.is_empty() {
                fs_busy.set(false);
                let message = "创建伏笔失败：响应缺少 id".to_string();
                fs_error.set(Some(message.clone()));
                push_toast(ToastKind::Error, message);
                return;
            }

            // 在选区上补一条伏笔标注：高亮层监听 nm:annotations-changed 后重拉。
            // 不再走 toggleHighlight —— 装饰由标注层统一渲染，避免双重高亮。
            let annotation_body = serde_json::json!({
                "projectId": project,
                "chapterId": chapter,
                "type": "foreshadow",
                "startOffset": start_offset,
                "endOffset": end_offset,
                "selectedText": selected_text,
                "color": "#fef3c7",
                "description": description,
                "targetId": foreshadow_id,
                "targetType": "foreshadow",
                "foreshadowType": foreshadow_type,
                "foreshadowStatus": "planted",
            });

            match annotations::create_annotation(annotation_body).await {
                Ok(data) => {
                    fs_busy.set(false);
                    form_open.set(false);
                    pending.set(None);
                    dispatch_entities_changed("foreshadows");
                    dispatch_annotations_changed(&chapter, &data);
                    push_toast(ToastKind::Success, "已创建伏笔并标记选区");
                }
                Err(err) => {
                    // 伏笔本身已建好：收起表单并刷新面板，只报标注失败。
                    fs_busy.set(false);
                    form_open.set(false);
                    pending.set(None);
                    dispatch_entities_changed("foreshadows");
                    let message = format!("伏笔已创建，但选区标注失败：{}", err.message);
                    fs_error.set(Some(message.clone()));
                    push_toast(ToastKind::Error, message);
                }
            }
        });
    };

    view! {
        <Show when=move || visible.get()>
            <Portal>
                <div
                    class="nm-selection-menu flex items-center gap-0.5 rounded-lg border border-border bg-card p-1 text-xs shadow-2xl"
                    style=style
                    role="toolbar"
                    aria-label="选区动作"
                    // 阻止 mousedown 抢焦点 / 折叠选区，click 仍会触发。
                    on:mousedown=|ev| ev.prevent_default()
                >
                    <button
                        type="button"
                        class="rounded px-2 py-1 font-semibold hover:bg-muted"
                        title="加粗"
                        aria-label="加粗"
                        on:click=move |_| {
                            let _ = with_active_editor(|handle| handle.toggle_bold());
                            hide();
                        }
                    >
                        "B"
                    </button>
                    <button
                        type="button"
                        class="rounded px-2 py-1 italic hover:bg-muted"
                        title="斜体"
                        aria-label="斜体"
                        on:click=move |_| {
                            let _ = with_active_editor(|handle| handle.toggle_italic());
                            hide();
                        }
                    >
                        "I"
                    </button>
                    <button
                        type="button"
                        class="rounded px-2 py-1 underline hover:bg-muted"
                        title="下划线"
                        aria-label="下划线"
                        on:click=move |_| {
                            let _ = with_active_editor(|handle| handle.toggle_underline());
                            hide();
                        }
                    >
                        "U"
                    </button>
                    <button
                        type="button"
                        class="rounded px-2 py-1 hover:bg-muted"
                        style="background: rgba(245, 158, 11, 0.18);"
                        title="高亮"
                        aria-label="高亮"
                        on:click=move |_| {
                            let _ = with_active_editor(|handle| {
                                handle.toggle_highlight("rgba(245, 158, 11, 0.12)")
                            });
                            hide();
                        }
                    >
                        "高亮"
                    </button>
                    <div class="mx-0.5 h-4 w-px bg-border"></div>
                    <button
                        type="button"
                        class="rounded px-2 py-1 hover:bg-muted"
                        title="把选区播种为伏笔"
                        aria-label="伏笔"
                        on:click=move |_| open_foreshadow_form()
                    >
                        "伏笔"
                    </button>
                    <button
                        type="button"
                        class="rounded px-2 py-1 hover:bg-muted"
                        title="在当前章节记一个书角标记"
                        aria-label="标记"
                        on:click=move |_| {
                            earmark_open.set(true);
                            hide();
                        }
                    >
                        "标记"
                    </button>
                    <div class="mx-0.5 h-4 w-px bg-border"></div>
                    <button
                        type="button"
                        class="rounded px-2 py-1 hover:bg-muted"
                        title="批注（派发 nm:selection-annotate）"
                        aria-label="批注"
                        on:click=move |_| {
                            // mousedown 已 prevent_default，点击时选区仍然有效。
                            if let Some(snapshot) = active_selection_snapshot() {
                                if !snapshot.text.trim().is_empty() {
                                    dispatch_annotate_event(
                                        &snapshot.text,
                                        snapshot.from,
                                        snapshot.to,
                                        x.get_untracked(),
                                        y.get_untracked(),
                                    );
                                }
                            }
                            hide();
                        }
                    >
                        "批注"
                    </button>
                </div>
            </Portal>
        </Show>

        // ---- 「伏笔」内联表单 ----
        <Show when=move || form_open.get()>
            <Portal>
                // 透明遮罩：点空白处关闭；mousedown 不打断编辑器选区。
                <div
                    class="fixed inset-0 z-[9998]"
                    on:mousedown=move |_| {
                        if !fs_busy.get_untracked() {
                            form_open.set(false);
                            pending.set(None);
                        }
                    }
                ></div>
                <div
                    role="dialog"
                    aria-modal="true"
                    aria-label="从选区添加伏笔"
                    class="nm-selection-form rounded-xl border border-border bg-card p-3 text-sm shadow-2xl"
                    style=move || form_position.get()
                    on:mousedown=|ev| ev.stop_propagation()
                >
                    <div class="mb-2 flex items-center justify-between">
                        <span class="text-sm font-semibold">"添加伏笔"</span>
                        <button
                            type="button"
                            class="rounded px-1 text-xs opacity-60 hover:opacity-100"
                            aria-label="关闭"
                            disabled=move || fs_busy.get()
                            on:click=move |_| {
                                form_open.set(false);
                                pending.set(None);
                            }
                        >
                            "✕"
                        </button>
                    </div>

                    <div class="mb-2 max-h-16 overflow-y-auto rounded border border-border bg-muted/40 px-2 py-1 text-xs text-muted-foreground">
                        {move || {
                            let text = pending
                                .get()
                                .map(|selection| selection.text)
                                .unwrap_or_default();
                            let count = text.chars().count();
                            let preview: String = text.chars().take(80).collect();
                            let ellipsis = if count > 80 { "…" } else { "" };
                            format!("「{preview}{ellipsis}」 {count} 字")
                        }}
                    </div>

                    <label class="mb-2 block">
                        <span class="nm-label">"伏笔说明"</span>
                        <textarea
                            class="w-full resize-none rounded border border-border bg-background px-2 py-1 text-sm"
                            style="height:64px"
                            placeholder="这段文字暗示了什么？"
                            prop:value=move || fs_description.get()
                            on:input=move |ev| fs_description.set(event_target_value(&ev))
                        ></textarea>
                    </label>

                    <label class="mb-2 block">
                        <span class="nm-label">"伏笔类型"</span>
                        <select
                            class="nm-input"
                            style="height:34px"
                            prop:value=move || fs_type.get()
                            on:change=move |ev| fs_type.set(event_target_value(&ev))
                        >
                            {foreshadows::TYPE_OPTIONS
                                .iter()
                                .map(|(value, label)| {
                                    view! { <option value=*value>{*label}</option> }
                                })
                                .collect_view()}
                        </select>
                    </label>

                    {move || {
                        fs_error
                            .get()
                            .map(|message| {
                                view! {
                                    <div class="mb-2 rounded border border-destructive/40 bg-destructive/10 px-2 py-1 text-xs text-destructive break-words">
                                        {message}
                                    </div>
                                }
                            })
                    }}

                    <div class="flex items-center justify-end gap-2">
                        <button
                            type="button"
                            class="rounded border border-border px-3 py-1 text-xs hover:bg-muted disabled:opacity-50"
                            disabled=move || fs_busy.get()
                            on:click=move |_| {
                                form_open.set(false);
                                pending.set(None);
                            }
                        >
                            "取消"
                        </button>
                        <button
                            type="button"
                            class="rounded bg-primary px-3 py-1 text-xs text-primary-foreground disabled:opacity-50"
                            disabled=move || fs_busy.get() || fs_description.get().trim().is_empty()
                            on:click=move |_| create_foreshadow()
                        >
                            {move || if fs_busy.get() { "创建中…" } else { "创建伏笔" }}
                        </button>
                    </div>
                </div>
            </Portal>
        </Show>

        // ---- 「标记」对话框 ----
        <EarmarkDialog open=earmark_open/>
    }
}
