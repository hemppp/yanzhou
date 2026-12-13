//! 选区气泡菜单（对应 React `SelectionMenu.tsx` 的格式动作子集）。
//!
//! 显示条件：活动编辑器有非空选区、选区文字非空白、且焦点不在输入框 / 查找条。
//! 位置取自 JS 的 `window.getSelection().getRangeAt(0).getBoundingClientRect()`
//! （`EditorHandle::selection_snapshot`），用 `position: fixed` 渲染到 body
//! （Leptos `Portal`），避免被面板的 overflow 裁剪。
//!
//! 按钮：加粗 / 斜体 / 下划线 / 高亮 / 批注。
//! - 前四个调用 JS 句柄的 `toggleBold` / `toggleItalic` / `toggleUnderline` /
//!   `toggleHighlight(color)`；
//! - “批注”派发带 detail 的 `nm:selection-annotate` 自定义事件，由
//!   [`AnnotationDialog`](super::AnnotationDialog) 监听并 `POST /api/annotations`。
//!
//! 未做：滚动关闭（内层滚动容器不冒泡，需要 capture 监听）。选区变化/失焦/
//! Esc 都会关闭；滚出视口后的陈旧浮层属于已知降级。

use leptos::portal::Portal;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

use super::{
    active_selection_snapshot, add_document_listener, dispatch_custom_event, find_bar_open,
    focus_in_input, remove_document_listener, sleep_ms, stored_current_chapter_id,
    with_active_editor, SelectionRect,
};

const GAP: f64 = 8.0;
const EDGE: f64 = 8.0;
/// 估算尺寸只用于“上方是否放得下 / 水平夹紧”；实际宽度用 `max-content`。
const EST_WIDTH: f64 = 300.0;
const EST_HEIGHT: f64 = 40.0;
/// 拖选过程中选区变化很频繁，稳定后才显示。
const DEBOUNCE_MS: i32 = 120;

/// 视口内定位：默认贴选区上方；上方放不下且下方放得下才翻到下方。
fn compute_placement(rect: SelectionRect) -> (f64, f64, bool) {
    let (viewport_w, viewport_h) = web_sys::window()
        .map(|w| {
            (
                w.inner_width().ok().and_then(|v| v.as_f64()).unwrap_or(1024.0),
                w.inner_height().ok().and_then(|v| v.as_f64()).unwrap_or(768.0),
            )
        })
        .unwrap_or((1024.0, 768.0));

    let above_fits = rect.top - GAP - EST_HEIGHT >= EDGE;
    let below_fits = rect.bottom + GAP + EST_HEIGHT <= viewport_h - EDGE;
    let below = !above_fits && below_fits;
    let y = if below { rect.bottom + GAP } else { rect.top - GAP };

    let half = EST_WIDTH / 2.0;
    let max_x = (viewport_w - half - EDGE).max(half + EDGE);
    let x = (rect.left + rect.width / 2.0).clamp(half + EDGE, max_x);
    (x, y, below)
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
    let set = |key: &str, value: &wasm_bindgen::JsValue| {
        let _ = js_sys::Reflect::set(&detail, &wasm_bindgen::JsValue::from_str(key), value);
    };
    set("text", &wasm_bindgen::JsValue::from_str(text));
    set("from", &wasm_bindgen::JsValue::from_f64(from as f64));
    set("to", &wasm_bindgen::JsValue::from_f64(to as f64));
    set(
        "chapterId",
        &wasm_bindgen::JsValue::from_str(&stored_current_chapter_id()),
    );
    set("x", &wasm_bindgen::JsValue::from_f64(x));
    set("y", &wasm_bindgen::JsValue::from_f64(y));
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

    let schedule = move || {
        let current_generation = generation.get_untracked().wrapping_add(1);
        generation.set(current_generation);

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
                            let (next_x, next_y, next_below) = compute_placement(rect);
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

    view! {
        <Show when=move || visible.get()>
            <Portal>
                <div
                    class="nm-selection-menu flex items-center gap-0.5 rounded-lg border border-border bg-card p-1 text-xs shadow-2xl"
                    style=style
                    role="toolbar"
                    aria-label="选区格式"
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
    }
}
