//! Ghost Text：AI 续写建议（对应 React `useGhostText.ts` + `GhostTextExtension.ts`）。
//!
//! 触发：编辑器聚焦、无 IME 组合态、停笔 1500ms、正文非空且光标前有足够上下文。
//! 请求：`POST /api/ai/ghost`，body 字段与后端 `ai-api/src/ghost.rs` 的
//! `GhostRequest`（camelCase）一致。返回的 `ghost` 通过 JS 句柄
//! `insertGhostText` 以 ProseMirror Decoration.widget 的灰色占位显示在文档末尾。
//!
//! 接受：编辑器内按 `Tab`（JS 扩展里的快捷键）或调用 `acceptGhostText`；
//! 任何输入 / 光标移动 / 失焦都会清除占位（「动笔就消失」）。
//!
//! 降级：无 API key 时服务端返回 200 + 空 ghost；网络错误 / 超时 / 非 2xx 也
//! 一律静默，不弹错、不打断写作。未实现：故事笔记（storyNote）与后文
//! （afterText）——本批次只发送光标前文本与可选章节标题。
//!
//! 本组件是 headless（不渲染可见 DOM），由协调者挂在 `EditorHost` 附近。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

use crate::services::{api_post, set_current_project_id};

use super::{
    add_document_listener, editor_has_focus, remove_document_listener, sleep_ms,
    with_active_editor,
};

/// 停笔多久后请求（与 React 版一致）。
const IDLE_MS: i32 = 1500;
/// 光标前至少要有这么多字，否则开头的提示没有意义。
const MIN_CONTEXT_CHARS: usize = 12;
/// 只取光标前最后 N 字作为上下文（后端上限 2000）。
const BEFORE_MAX_CHARS: usize = 600;

#[derive(Debug, Default, Deserialize)]
struct GhostData {
    #[serde(default)]
    ghost: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct GhostRequest<'a> {
    before_text: &'a str,
    after_text: Option<&'a str>,
    story_note: Option<&'a str>,
    chapter_title: Option<&'a str>,
    max_chars: i64,
}

/// 取最后 `max` 个 Unicode 标量（中文按字计数）。
fn tail_chars(text: &str, max: usize) -> String {
    let mut chars: Vec<char> = text.chars().rev().take(max).collect();
    chars.reverse();
    chars.into_iter().collect()
}

async fn request_ghost(
    alive: Arc<AtomicBool>,
    project_id: Option<String>,
    chapter_title: Option<String>,
    max_chars: i64,
) {
    if !alive.load(Ordering::Relaxed) || !editor_has_focus() {
        return;
    }
    // IME 组合态期间不请求，避免把半截拼音当成上下文。
    if with_active_editor(|handle| handle.is_composing()).unwrap_or(false) {
        return;
    }
    let text = match with_active_editor(|handle| handle.get_text()) {
        Some(text) => text,
        None => return,
    };
    if text.trim().is_empty() {
        return;
    }
    // 已经有一条建议在显示时不要重复请求。
    if with_active_editor(|handle| handle.has_ghost_text()).unwrap_or(false) {
        return;
    }
    let before = tail_chars(&text, BEFORE_MAX_CHARS);
    if before.trim().chars().count() < MIN_CONTEXT_CHARS {
        return;
    }

    if let Some(project_id) = project_id.as_deref() {
        if !project_id.is_empty() {
            set_current_project_id(Some(project_id.to_string()));
        }
    }

    let body = GhostRequest {
        before_text: before.as_str(),
        after_text: None,
        story_note: None,
        chapter_title: chapter_title.as_deref(),
        max_chars,
    };

    // 旁路能力：无 API key（服务端 200 + 空 ghost）/ 网络失败 / 超时一律静默。
    let Ok(data) = api_post::<GhostData, _>("/ai/ghost", &body).await else {
        return;
    };
    if !alive.load(Ordering::Relaxed) {
        return;
    }
    let ghost = data.ghost.trim();
    if ghost.is_empty() || !editor_has_focus() {
        return;
    }
    let _ = with_active_editor(|handle| handle.insert_ghost_text(ghost));
}

#[component]
pub fn GhostText(
    // 当前项目 id；缺省时沿用全局 `set_current_project_id`（章节列表已设置）。
    #[prop(optional)]
    project_id: Option<String>,
    // 章节标题（可选，只用于提示质量）。
    #[prop(optional)]
    chapter_title: Option<String>,
    // 单次建议最大字数（后端限制 8..=25）。
    #[prop(default = 18)]
    max_chars: i64,
) -> impl IntoView {
    // 防抖代际 + 存活标记；两者都 ?Send + Sync，便于 on_cleanup 捕获。
    let generation = RwSignal::new(0u32);
    let alive = Arc::new(AtomicBool::new(true));

    let cancel: std::rc::Rc<dyn Fn()> = {
        let alive = Arc::clone(&alive);
        std::rc::Rc::new(move || {
            if !alive.load(Ordering::Relaxed) {
                return;
            }
            generation.update(|n| *n = n.wrapping_add(1));
            let _ = with_active_editor(|handle| handle.clear_ghost_text());
        })
    };

    let schedule: std::rc::Rc<dyn Fn()> = {
        let alive = Arc::clone(&alive);
        let project_id = project_id.clone();
        let chapter_title = chapter_title.clone();
        std::rc::Rc::new(move || {
            if !alive.load(Ordering::Relaxed) {
                return;
            }
            let current_generation = generation.get_untracked().wrapping_add(1);
            generation.set(current_generation);
            // 新的停笔周期开始：先撤掉旧建议。
            let _ = with_active_editor(|handle| handle.clear_ghost_text());

            let alive = Arc::clone(&alive);
            let project_id = project_id.clone();
            let chapter_title = chapter_title.clone();
            spawn_local(async move {
                sleep_ms(IDLE_MS).await;
                if !alive.load(Ordering::Relaxed)
                    || generation.get_untracked() != current_generation
                {
                    return;
                }
                request_ghost(alive, project_id, chapter_title, max_chars).await;
            });
        })
    };

    // ---- 事件接线 ----
    {
        let schedule = std::rc::Rc::clone(&schedule);
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "input",
            move |_| {
                // 只关心正文输入；焦点在输入框时 `EditorHost` 不会聚焦。
                if editor_has_focus() {
                    schedule();
                }
            },
        );
        on_cleanup(move || listener.remove());
    }
    {
        let cancel = std::rc::Rc::clone(&cancel);
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "compositionstart",
            move |_| {
                if editor_has_focus() {
                    cancel();
                }
            },
        );
        on_cleanup(move || listener.remove());
    }
    {
        let schedule = std::rc::Rc::clone(&schedule);
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "compositionend",
            move |_| {
                if editor_has_focus() {
                    schedule();
                }
            },
        );
        on_cleanup(move || listener.remove());
    }
    {
        let schedule = std::rc::Rc::clone(&schedule);
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "focusin",
            move |_| {
                if editor_has_focus() {
                    schedule();
                }
            },
        );
        on_cleanup(move || listener.remove());
    }
    {
        let cancel = std::rc::Rc::clone(&cancel);
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "blur",
            move |_| cancel(),
        );
        on_cleanup(move || listener.remove());
    }
    {
        let cancel = std::rc::Rc::clone(&cancel);
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "keydown",
            move |ev| {
                let ev: web_sys::KeyboardEvent = ev.unchecked_into();
                if ev.key().to_lowercase() == "escape" {
                    cancel();
                }
            },
        );
        on_cleanup(move || listener.remove());
    }

    // 光标移动 / 选区变化：旧建议失效，重新计时。
    let selection_listener = {
        let schedule = std::rc::Rc::clone(&schedule);
        let cancel = std::rc::Rc::clone(&cancel);
        add_document_listener("selectionchange", move |_| {
            if editor_has_focus() {
                cancel();
                schedule();
            } else {
                cancel();
            }
        })
    };

    on_cleanup(move || {
        alive.store(false, Ordering::Relaxed);
        generation.update(|n| *n = n.wrapping_add(1));
        let _ = with_active_editor(|handle| handle.clear_ghost_text());
        if let Some(id) = selection_listener {
            remove_document_listener(id);
        }
    });

    // 首次挂载若编辑器已经聚焦且正文非空，也排一次。
    schedule();

    // headless：不渲染任何可见 DOM。
    view! { <></> }
}
