//! 选区批注对话框（对应 React `SelectionMenu.tsx` 的批注创建 + 收藏夹式颜色）。
//!
//! 数据流：
//! 1. `SelectionMenu` 的「批注」按钮派发
//!    `window` 上的 `nm:selection-annotate` 事件，detail 为
//!    `{ text, from, to, chapterId, x, y }`；
//! 2. 本组件监听该事件并弹出小对话框（说明输入 / 颜色 / 保存 / 取消）；
//! 3. 保存时走 `POST /api/annotations`（`type = "custom"`，后端
//!    `ANNOTATION_TYPES` 不含 `note`，`custom` 即「自定义」）；
//! 4. 成功后 toast + 派发 `nm:annotations-changed` 事件，detail 为
//!    `{ chapterId, annotation }`（`annotation` 是后端返回的完整标注对象）。
//!
//! 章节 id 取事件 detail；为空时回落到 `localStorage["nm:web-rs:current-chapter"]`
//!（由项目页写入，协调者接线）。项目 id 优先用组件 prop，其次读 localStorage
//!（`nm:web-rs:current-project` 等），最后从 URL `/project/{book_id}` 解析。
//!
//! 正文高亮由 [`AnnotationLayer`](super::AnnotationLayer) 负责：它监听
//! `nm:annotations-changed`，拉取列表并通过 JS 句柄的 `setAnnotations` 渲染
//! `Decoration.inline`。批注列表（资料面板）刷新同样由监听该事件的组件负责。

use leptos::portal::Portal;
use leptos::prelude::*;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::spawn_local;

use crate::components::{push_toast, ToastKind};
use crate::features::entities::annotations;

use super::{dispatch_custom_event, stored_current_chapter_id};

/// 事件名：`SelectionMenu` → 本对话框。
const ANNOTATE_EVENT: &str = "nm:selection-annotate";
/// 事件名：本对话框 → 批注列表 / 编辑器（协调者监听）。
const ANNOTATIONS_CHANGED_EVENT: &str = "nm:annotations-changed";

/// 后端 `ANNOTATION_TYPES` 没有 `note`；用 `custom`（自定义）承载普通批注。
const ANNOTATION_TYPE: &str = "custom";

/// 颜色选项：沿用 React 版各标注类型的低饱和底色。
/// 值直接写进 `annotations.color`（后端不校验取值）。
const COLOR_OPTIONS: &[(&str, &str)] = &[
    ("#fef3c7", "琥珀"),
    ("#dbeafe", "蓝"),
    ("#dcfce7", "绿"),
    ("#f3e8ff", "紫"),
    ("#fee2e2", "红"),
    ("#fce7f3", "粉"),
];

const DEFAULT_COLOR: &str = "#fef3c7";

/// 协调者可写入的项目 id 键；按顺序取第一个非空值。
const PROJECT_STORAGE_KEYS: &[&str] = &[
    "nm:web-rs:current-project",
    "nm:web-rs:project-id",
    "novelmuse:current-project",
];

fn js_get_string(target: &JsValue, key: &str) -> String {
    js_sys::Reflect::get(target, &JsValue::from_str(key))
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_default()
}

fn js_get_f64(target: &JsValue, key: &str) -> f64 {
    js_sys::Reflect::get(target, &JsValue::from_str(key))
        .ok()
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0)
}

fn js_get_u32(target: &JsValue, key: &str) -> u32 {
    js_get_f64(target, key).max(0.0) as u32
}

/// 解析项目 id：prop → localStorage → URL `/project/{book_id}`。
///
/// 批注高亮层（`annotation_layer`）复用同一套兜底逻辑。
pub(crate) fn resolve_project_id(prop: Option<&str>) -> String {
    if let Some(pid) = prop.map(str::trim).filter(|value| !value.is_empty()) {
        return pid.to_string();
    }
    if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        for key in PROJECT_STORAGE_KEYS {
            if let Some(value) = storage.get_item(key).ok().flatten() {
                if !value.trim().is_empty() {
                    return value;
                }
            }
        }
    }
    // 项目页路由是 `/project/:book_id`（章节可选），URL 是最可靠的兜底。
    if let Some(window) = web_sys::window() {
        if let Ok(path) = window.location().pathname() {
            let segments: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
            if let Some(index) = segments.iter().position(|part| *part == "project") {
                if let Some(project_id) = segments.get(index + 1) {
                    return (*project_id).to_string();
                }
            }
        }
    }
    String::new()
}

/// 对话框定位：以 x 为中心、y 下方展开；放不下时翻到上方，并夹紧到视口内。
fn dialog_style(x: f64, y: f64) -> String {
    const WIDTH: f64 = 320.0;
    const HEIGHT: f64 = 300.0;
    const EDGE: f64 = 8.0;

    let (viewport_w, viewport_h) = web_sys::window()
        .map(|window| {
            (
                window
                    .inner_width()
                    .ok()
                    .and_then(|value| value.as_f64())
                    .unwrap_or(1024.0),
                window
                    .inner_height()
                    .ok()
                    .and_then(|value| value.as_f64())
                    .unwrap_or(768.0),
            )
        })
        .unwrap_or((1024.0, 768.0));

    let max_left = (viewport_w - WIDTH - EDGE).max(EDGE);
    let left = (x - WIDTH / 2.0).clamp(EDGE, max_left);
    let max_top = (viewport_h - HEIGHT - EDGE).max(EDGE);
    let below = y + EDGE + HEIGHT <= viewport_h - EDGE;
    let top = if below {
        (y + EDGE).clamp(EDGE, max_top)
    } else {
        (y - EDGE - HEIGHT).clamp(EDGE, max_top)
    };

    format!("left: {left}px; top: {top}px; width: {WIDTH}px;")
}

pub(crate) fn dispatch_annotations_changed(chapter_id: &str, data: &serde_json::Value) {
    let detail = js_sys::Object::new();
    let _ = js_sys::Reflect::set(
        &detail,
        &JsValue::from_str("chapterId"),
        &JsValue::from_str(chapter_id),
    );
    let annotation = js_sys::JSON::parse(&data.to_string()).unwrap_or(JsValue::NULL);
    let _ = js_sys::Reflect::set(
        &detail,
        &JsValue::from_str("annotation"),
        &annotation,
    );
    dispatch_custom_event(ANNOTATIONS_CHANGED_EVENT, detail.as_ref());
}

/// 选区批注对话框。协调者在编辑器面板挂载**一个**实例即可（无需传 props）。
#[component]
pub fn AnnotationDialog(#[prop(optional)] project_id: Option<String>) -> impl IntoView {
    let open = RwSignal::new(false);
    let selected_text = RwSignal::new(String::new());
    let from = RwSignal::new(0u32);
    let to = RwSignal::new(0u32);
    let chapter_id = RwSignal::new(String::new());
    let anchor_x = RwSignal::new(0.0f64);
    let anchor_y = RwSignal::new(0.0f64);
    let description = RwSignal::new(String::new());
    let color = RwSignal::new(DEFAULT_COLOR.to_string());
    let error = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);
    // 放进 `StoredValue`（Copy），让保存闭包保持 `Copy`，可安全挂到响应式视图里。
    let project_id_prop = StoredValue::new(project_id.unwrap_or_default());
    let textarea_ref = NodeRef::<leptos::html::Textarea>::new();

    // 对话框挂载 / 重新打开时自动聚焦说明输入框。
    textarea_ref.on_load(|el| {
        let _ = el.focus();
    });

    let close = move || {
        open.set(false);
        saving.set(false);
        error.set(None);
    };

    // ---- 监听 `nm:selection-annotate` ----
    {
        let listener =
            leptos::leptos_dom::helpers::window_event_listener_untyped(ANNOTATE_EVENT, move |ev| {
                let ev: web_sys::CustomEvent = ev.unchecked_into();
                let detail = ev.detail();
                let text = js_get_string(&detail, "text");
                if text.trim().is_empty() {
                    return;
                }
                let mut chapter = js_get_string(&detail, "chapterId");
                if chapter.trim().is_empty() {
                    chapter = stored_current_chapter_id();
                }

                selected_text.set(text);
                from.set(js_get_u32(&detail, "from"));
                to.set(js_get_u32(&detail, "to"));
                chapter_id.set(chapter);
                anchor_x.set(js_get_f64(&detail, "x"));
                anchor_y.set(js_get_f64(&detail, "y"));
                description.set(String::new());
                color.set(DEFAULT_COLOR.to_string());
                error.set(None);
                saving.set(false);
                open.set(true);
            });
        on_cleanup(move || listener.remove());
    }

    // ---- Esc 关闭 ----
    {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "keydown",
            move |ev| {
                let ev: web_sys::KeyboardEvent = ev.unchecked_into();
                if ev.key().to_lowercase() == "escape" && open.get_untracked() {
                    open.set(false);
                    saving.set(false);
                    error.set(None);
                }
            },
        );
        on_cleanup(move || listener.remove());
    }

    // ---- 保存 ----
    let on_save = move || {
        if saving.get_untracked() {
            return;
        }
        let selected = selected_text.get_untracked();
        if selected.trim().is_empty() {
            error.set(Some("选中文字为空，无法创建批注".to_string()));
            return;
        }
        let description_text = description.get_untracked().trim().to_string();
        if description_text.is_empty() {
            error.set(Some("请填写批注说明".to_string()));
            return;
        }
        let chapter = chapter_id.get_untracked();
        if chapter.trim().is_empty() {
            error.set(Some(
                "缺少当前章节（项目页未写入 nm:web-rs:current-chapter）".to_string(),
            ));
            return;
        }
        let prop_project_id = project_id_prop.get_value();
        let project = resolve_project_id(Some(prop_project_id.as_str()));
        if project.is_empty() {
            error.set(Some("缺少项目 id，无法创建批注".to_string()));
            return;
        }

        // 字段与后端 `AnnotationInput` 对齐（camelCase）。
        let body = serde_json::json!({
            "projectId": project,
            "chapterId": chapter,
            "type": ANNOTATION_TYPE,
            "startOffset": from.get_untracked() as i64,
            "endOffset": to.get_untracked() as i64,
            "selectedText": selected,
            "color": color.get_untracked(),
            "description": description_text,
        });

        saving.set(true);
        error.set(None);
        let event_chapter = chapter.clone();
        spawn_local(async move {
            match annotations::create_annotation(body).await {
                Ok(data) => {
                    saving.set(false);
                    open.set(false);
                    push_toast(ToastKind::Success, "已添加批注");
                    dispatch_annotations_changed(&event_chapter, &data);
                }
                Err(err) => {
                    saving.set(false);
                    let message = format!("保存失败：{}", err.message);
                    error.set(Some(message.clone()));
                    push_toast(ToastKind::Error, message);
                }
            }
        });
    };

    view! {
        <Show when=move || open.get()>
            <Portal>
                // 透明遮罩：点空白处关闭，同时不改变正文选区以外的东西。
                <div
                    class="fixed inset-0 z-[9998]"
                    on:mousedown=move |_| close()
                ></div>
                <div
                    role="dialog"
                    aria-modal="true"
                    aria-label="添加批注"
                    class="nm-annotation-dialog fixed z-[9999] rounded-xl border border-border bg-card p-3 text-sm shadow-2xl"
                    style=move || dialog_style(anchor_x.get(), anchor_y.get())
                    on:mousedown=|ev| ev.stop_propagation()
                >
                    <div class="mb-2 flex items-center justify-between">
                        <span class="text-sm font-semibold">"添加批注"</span>
                        <button
                            type="button"
                            class="rounded px-1 text-xs opacity-60 hover:opacity-100"
                            aria-label="关闭"
                            on:click=move |_| close()
                        >
                            "✕"
                        </button>
                    </div>

                    <div class="mb-2 max-h-16 overflow-y-auto rounded border border-border bg-muted/40 px-2 py-1 text-xs text-muted-foreground">
                        {move || {
                            let text = selected_text.get();
                            let count = text.chars().count();
                            let preview: String = text.chars().take(80).collect();
                            let ellipsis = if count > 80 { "…" } else { "" };
                            format!("「{preview}{ellipsis}」 {count} 字")
                        }}
                    </div>

                    <textarea
                        node_ref=textarea_ref
                        class="mb-2 h-20 w-full resize-none rounded border border-border bg-background px-2 py-1 text-sm"
                        placeholder="写点批注说明…"
                        prop:value=move || description.get()
                        on:input=move |ev| description.set(event_target_value(&ev))
                    ></textarea>

                    <div class="mb-2 flex items-center gap-1.5">
                        <span class="text-xs text-muted-foreground">"颜色"</span>
                        {COLOR_OPTIONS
                            .iter()
                            .map(|(value, label)| {
                                let value = *value;
                                let label = *label;
                                let selected = move || color.get() == value;
                                view! {
                                    <button
                                        type="button"
                                        class="h-5 w-5 rounded-full border-2 transition"
                                        class:border-foreground=selected
                                        class:border-transparent=move || !selected()
                                        style=format!("background:{value};")
                                        title=label.to_string()
                                        aria-label=label.to_string()
                                        on:click=move |_| color.set(value.to_string())
                                    ></button>
                                }
                            })
                            .collect_view()}
                    </div>

                    {move || {
                        error
                            .get()
                            .map(|message| {
                                view! {
                                    <div class="mb-2 rounded border border-destructive/40 bg-destructive/10 px-2 py-1 text-xs text-destructive">
                                        {message}
                                    </div>
                                }
                            })
                    }}

                    <div class="flex items-center justify-end gap-2">
                        <button
                            type="button"
                            class="rounded border border-border px-3 py-1 text-xs hover:bg-muted"
                            on:click=move |_| close()
                        >
                            "取消"
                        </button>
                        <button
                            type="button"
                            class="rounded bg-primary px-3 py-1 text-xs text-primary-foreground disabled:opacity-50"
                            disabled=move || saving.get() || description.get().trim().is_empty()
                            on:click=move |_| on_save()
                        >
                            {move || if saving.get() { "保存中…" } else { "保存" }}
                        </button>
                    </div>
                </div>
            </Portal>
        </Show>
    }
}
