//! 正文批注高亮层（headless）。
//!
//! 数据流：
//! 1. 按 `project_id` 拉取 `/api/annotations/projects/{id}`（项目下全部标注）；
//! 2. 过滤出 `chapter_id` 匹配、且有有效区间的标注，转成 JS 数组
//!    `[{ id, from, to, text, description }]`（`text` 即 `selectedText`）；
//! 3. 调活动编辑器句柄的 `setAnnotations(list)` —— JS 侧用
//!    `Decoration.inline` 渲染底色（不进文档 / undo / onChange）；
//! 4. 监听 `nm:annotations-changed`（创建 / 更新 / 删除后派发）重新拉取；
//! 5. `chapter_id` / `project_id` 变化时先 `clearAnnotations()`，避免旧章
//!    高亮残留，再按新值拉取。
//!
//! offset 语义：数据库里的 `startOffset` / `endOffset` 是 **ProseMirror 文档
//! 位置**（创建批注时取自编辑器选区快照的 `from` / `to`，不是正文纯文本的
//! 字符下标）。因此这里原样传给 JS；越界夹紧由 JS 侧统一处理。
//!
//! 编辑后 offset 可能失效：JS 侧会用 `selectedText`（这里传成 `text`）校验
//! 原文，并在附近 / 全文搜索重锚定；结果写入 `window.__nmAnnotationDrift`，
//! 本模块只记一条 `console.info`，找不到的批注静默跳过。
//!
//! 降级：引擎未加载 / 编辑器尚未挂载 / 列表请求失败时静默跳过（高亮是旁路
//! 能力，不弹错、不影响写作）。挂载竞态用有限次重试兜底。

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use leptos::prelude::*;
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::spawn_local;

use crate::features::entities::annotations::{self, Annotation};

use super::annotation_dialog::resolve_project_id;
use super::{sleep_ms, stored_current_chapter_id, with_active_editor};

/// 编辑器可能晚于本组件挂载：最多重试多少次 × [`RETRY_INTERVAL_MS`]。
const RETRY_ATTEMPTS: u32 = 50;
const RETRY_INTERVAL_MS: i32 = 100;

/// 标注列表 → JS 数组。只保留本章、区间有效（`end > start`）的项。
fn annotations_to_js(items: &[Annotation], chapter_id: &str) -> JsValue {
    let array = js_sys::Array::new();
    for item in items {
        if item.chapter_id != chapter_id {
            continue;
        }
        // 实体引用类标注可能没有选区（0/0），没有可高亮的正文区间。
        if item.start_offset < 0 || item.end_offset <= item.start_offset {
            continue;
        }
        let entry = js_sys::Object::new();
        let set = |key: &str, value: &JsValue| {
            let _ = js_sys::Reflect::set(&entry, &JsValue::from_str(key), value);
        };
        set("id", &JsValue::from_str(&item.id));
        // ProseMirror 文档位置，原样传递。
        set("from", &JsValue::from_f64(item.start_offset as f64));
        set("to", &JsValue::from_f64(item.end_offset as f64));
        // 创建时的原文：JS 侧用它校验 offset，漂移时重新定位。
        set("text", &JsValue::from_str(&item.selected_text));
        set(
            "color",
            &JsValue::from_str(item.color.as_deref().unwrap_or_default()),
        );
        set(
            "description",
            &JsValue::from_str(item.description.as_deref().unwrap_or_default()),
        );
        array.push(&entry);
    }
    array.into()
}

fn clear_highlights() {
    let _ = with_active_editor(|handle| handle.clear_annotations());
}

/// 读取 JS 侧写入 `window.__nmAnnotationDrift` 的统计。
///
/// 重锚定是旁路能力：只写一条 `console.info`，不弹错、不打断写作。
fn log_anchor_drift() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Ok(value) = js_sys::Reflect::get(&window, &JsValue::from_str("__nmAnnotationDrift"))
    else {
        return;
    };
    if value.is_null() || value.is_undefined() {
        return;
    }
    let read = |key: &str| {
        js_sys::Reflect::get(&value, &JsValue::from_str(key))
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
    };
    let reanchored = read("reanchored");
    let dropped = read("dropped");
    if reanchored > 0.0 || dropped > 0.0 {
        web_sys::console::info_1(&JsValue::from_str(&format!(
            "[annotations] 重锚定 {reanchored} 条，丢弃 {dropped} 条"
        )));
    }
}

/// 等编辑器挂载后应用；若期间切章 / 卸载（代际变化）则放弃。
async fn apply_with_retry(list: &JsValue, generation: RwSignal<u32>, current: u32) {
    for _ in 0..RETRY_ATTEMPTS {
        if generation.get_untracked() != current {
            return;
        }
        if with_active_editor(|handle| handle.set_annotations(list)).is_some() {
            log_anchor_drift();
            return;
        }
        sleep_ms(RETRY_INTERVAL_MS).await;
    }
}

async fn fetch_and_apply(
    project_id: String,
    chapter_id: String,
    generation: RwSignal<u32>,
    current: u32,
) {
    // 旁路能力：网络 / 服务端错误一律静默。
    let Ok(items) = annotations::list_annotations(&project_id).await else {
        return;
    };
    if generation.get_untracked() != current {
        return;
    }
    let list = annotations_to_js(&items, &chapter_id);
    apply_with_retry(&list, generation, current).await;
}

/// 批注高亮层。headless：不渲染可见 DOM，协调者挂在 `EditorHost` 附近即可。
///
/// `project_id` / `chapter_id` 接受 `Signal`，因此章节切换会自动重拉；
/// 两者为空时分别回落到 localStorage / URL 的项目解析与
/// `nm:web-rs:current-chapter`。
#[component]
pub fn AnnotationLayer(
    #[prop(into)] project_id: Signal<String>,
    #[prop(into)] chapter_id: Signal<String>,
) -> impl IntoView {
    // 每次刷新 +1；异步结果醒来时对比，丢弃过期响应。
    let generation = RwSignal::new(0u32);
    let alive = Arc::new(AtomicBool::new(true));

    let refresh: Rc<dyn Fn(bool)> = {
        let alive = Arc::clone(&alive);
        Rc::new(move |clear_first: bool| {
            if !alive.load(Ordering::Relaxed) {
                return;
            }
            let project = {
                let value = project_id.get_untracked();
                if value.trim().is_empty() {
                    resolve_project_id(None)
                } else {
                    value
                }
            };
            let chapter = {
                let value = chapter_id.get_untracked();
                if value.trim().is_empty() {
                    stored_current_chapter_id()
                } else {
                    value
                }
            };

            let current = generation.get_untracked().wrapping_add(1);
            generation.set(current);
            if clear_first {
                clear_highlights();
            }
            if project.trim().is_empty() || chapter.trim().is_empty() {
                clear_highlights();
                return;
            }
            spawn_local(fetch_and_apply(project, chapter, generation, current));
        })
    };

    // 章节 / 项目变化：先清空旧高亮，再拉新章。
    {
        let refresh = Rc::clone(&refresh);
        Effect::new(move |_| {
            // 读取以建立响应式依赖（refresh 内部使用 get_untracked）。
            let _ = project_id.get();
            let _ = chapter_id.get();
            refresh(true);
        });
    }

    // 创建 / 更新 / 删除批注后重拉；不清空，避免闪烁。
    {
        let refresh = Rc::clone(&refresh);
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "nm:annotations-changed",
            move |_| refresh(false),
        );
        on_cleanup(move || listener.remove());
    }

    on_cleanup(move || {
        alive.store(false, Ordering::Relaxed);
        generation.update(|n| *n = n.wrapping_add(1));
        clear_highlights();
    });

    // headless：不渲染任何可见 DOM。
    view! { <></> }
}
