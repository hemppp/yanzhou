//! Ghost 预判组件（对应设计稿 P0）。
//!
//! 触发：编辑器聚焦、无 IME 组合态、空选区、**停笔 1200ms**（只由 `input` /
//! `compositionend` 触发，不再由 `focusin` / `selectionchange` 单独触发）。
//! 请求：`POST /api/ai/ghost`，携带光标前后文（`getContext`）、章节 / 项目
//! 标识（服务端自建设定卡）、风格摘要（`novelmuse:styleProfile`）。
//! 显示：通过 `EditorHandle::set_inline_draft` 以 ProseMirror Decoration
//! 在**光标处**显示灰色占位；`Tab` 采纳、`Esc` 忽略、`Alt+]` 换一条。
//!
//! 取消：任何输入 / 光标移动 / 失焦 / IME 组合 / 切章都会立即清占位并
//! **abort 在途请求**；同锚点 `Esc` 后 4s 冷却，连续忽略 3 次则本次停笔
//! 周期内不再请求。失败一律静默（不弹错、不打断写作）。
//!
//! 本组件是 headless（不渲染可见 DOM），由项目页挂在 `EditorHost` 附近。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::AbortController;

use crate::features::creative::style;
use crate::services::set_current_project_id;

use super::super::{
    add_document_listener, editor_has_focus, remove_document_listener, sleep_ms,
    with_active_editor,
};

/// 停笔多久后请求。
const IDLE_MS: i32 = 1200;
/// 光标前至少要有这么多字，否则开头的提示没有意义。
const MIN_CONTEXT_CHARS: usize = 8;
/// 光标前 / 后取多少字作为上下文（后端上限 2000）。
const BEFORE_MAX_CHARS: u32 = 800;
const AFTER_MAX_CHARS: u32 = 200;
/// 发给后端的后文长度上限。
const AFTER_TEXT_LIMIT: usize = 200;
/// 同锚点 Esc 后的冷却时间。
const COOLDOWN_MS: f64 = 4_000.0;
/// 同锚点连续忽略达到上限后的抑制时长。
const HARD_SUPPRESS_MS: f64 = 60_000.0;
const DISMISS_LIMIT: u32 = 3;
/// 同锚点结果缓存（LRU 4 条 / 60s）。
const CACHE_TTL_MS: f64 = 60_000.0;
const CACHE_CAP: usize = 4;
/// 风格摘要最大长度（后端限制 500）。
const STYLE_PROFILE_MAX_CHARS: usize = 500;

#[derive(Debug, Default, Deserialize)]
struct GhostData {
    #[serde(default)]
    ghost: String,
    #[serde(default)]
    #[allow(dead_code)]
    cached: bool,
}

#[derive(Debug, Deserialize)]
struct Envelope<T> {
    data: T,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct GhostRequest<'a> {
    before_text: &'a str,
    after_text: Option<&'a str>,
    story_note: Option<&'a str>,
    style_profile: Option<&'a str>,
    project_name: Option<&'a str>,
    project_id: Option<&'a str>,
    chapter_id: Option<&'a str>,
    chapter_title: Option<&'a str>,
    max_chars: i64,
    avoid: Option<Vec<&'a str>>,
}

/// 取最后 `max` 个 Unicode 标量（中文按字计数）。
fn tail_chars(text: &str, max: usize) -> String {
    let mut chars: Vec<char> = text.chars().rev().take(max).collect();
    chars.reverse();
    chars.into_iter().collect()
}

fn head_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn now_ms() -> f64 {
    js_sys::Date::now()
}

/// 当前活动编辑器的 (锚点 from, 是否空选区)。
fn current_anchor() -> Option<(u32, bool)> {
    with_active_editor(|handle| {
        let sel = handle.selection_snapshot();
        (sel.from, sel.empty)
    })
}

/// 只清除 `ghost` 草稿（不碰 P1 的内联续写草稿）。
fn clear_ghost_draft() {
    let _ = with_active_editor(|handle| {
        if let Some(draft) = handle.get_inline_draft() {
            if draft.kind == "ghost" {
                handle.clear_inline_draft(Some(&draft.id));
            }
        }
    });
}

fn has_ghost_draft() -> bool {
    with_active_editor(|handle| {
        handle
            .get_inline_draft()
            .map(|draft| draft.kind == "ghost")
            .unwrap_or(false)
    })
    .unwrap_or(false)
}

/// 风格摘要（来自「风格蒸馏」落盘的 `novelmuse:styleProfile`）。
fn style_summary() -> Option<String> {
    let profile = style::read_profile()?;
    let mut parts = vec![
        format!("人称：{}", profile.perspective_label()),
        format!("句长：{}", profile.sentence_label()),
        format!("对话：{}", profile.dialogue_label()),
        format!("段落：{}", profile.paragraph_label()),
    ];
    if profile.avg_sentence_chars > 0.0 {
        parts.push(format!("平均句长约 {:.0} 字", profile.avg_sentence_chars));
    }
    let summary = parts.join("；");
    Some(head_chars(&summary, STYLE_PROFILE_MAX_CHARS))
}

async fn post_ghost(body: &GhostRequest<'_>, controller: &AbortController) -> Result<GhostData, ()> {
    let signal = controller.signal();
    let request = gloo_net::http::Request::post("/api/ai/ghost")
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .abort_signal(Some(&signal))
        .json(body)
        .map_err(|_| ())?;
    let response = request.send().await.map_err(|_| ())?;
    if !response.ok() {
        return Err(());
    }
    let envelope: Envelope<GhostData> = response.json().await.map_err(|_| ())?;
    Ok(envelope.data)
}

#[derive(Default)]
struct GhostState {
    generation: Cell<u32>,
    inflight: RefCell<Option<AbortController>>,
    /// 已排期（或正在显示）的请求锚点；`selectionchange` 据此区分「输入导致的
    /// 光标移动」与「用户主动移动光标」。
    pending_anchor: Cell<Option<u32>>,
    /// 是否有正在防抖 / 在途的请求（Esc 仅在这时或已显示 ghost 时算「忽略」）。
    request_pending: Cell<bool>,
    /// anchor → (冷却截止 ms, 连续忽略次数)
    cooldowns: RefCell<HashMap<u32, (f64, u32)>>,
    /// 同锚点结果缓存：(anchor, 指纹, 过期 ms, ghost)
    cache: RefCell<Vec<(u32, String, f64, String)>>,
    last_ghost: RefCell<Option<String>>,
}

impl GhostState {
    fn next_generation(&self) -> u32 {
        let next = self.generation.get().wrapping_add(1);
        self.generation.set(next);
        next
    }

    fn abort_inflight(&self) {
        if let Some(controller) = self.inflight.borrow_mut().take() {
            controller.abort();
        }
    }

    fn in_cooldown(&self, anchor: u32) -> bool {
        let now = now_ms();
        let mut map = self.cooldowns.borrow_mut();
        if let Some((expiry, _)) = map.get(&anchor) {
            if *expiry > now {
                return true;
            }
            map.remove(&anchor);
        }
        false
    }

    fn record_dismiss(&self, anchor: u32) {
        let now = now_ms();
        let mut map = self.cooldowns.borrow_mut();
        let entry = map.entry(anchor).or_insert((0.0, 0));
        entry.1 = entry.1.saturating_add(1);
        entry.0 = now
            + if entry.1 >= DISMISS_LIMIT {
                HARD_SUPPRESS_MS
            } else {
                COOLDOWN_MS
            };
    }

    fn reset_dismiss(&self, anchor: u32) {
        self.cooldowns.borrow_mut().remove(&anchor);
    }

    fn cache_get(&self, anchor: u32, fingerprint: &str) -> Option<String> {
        let now = now_ms();
        let mut cache = self.cache.borrow_mut();
        cache.retain(|(_, _, expiry, _)| *expiry > now);
        cache
            .iter()
            .find(|(a, fp, _, _)| *a == anchor && fp == fingerprint)
            .map(|(_, _, _, text)| text.clone())
    }

    fn cache_put(&self, anchor: u32, fingerprint: String, ghost: String) {
        let now = now_ms();
        let mut cache = self.cache.borrow_mut();
        cache.retain(|(a, fp, expiry, _)| {
            *expiry > now && !(*a == anchor && *fp == fingerprint)
        });
        cache.insert(0, (anchor, fingerprint, now + CACHE_TTL_MS, ghost));
        cache.truncate(CACHE_CAP);
    }
}

struct RequestParams {
    project_id: Option<String>,
    chapter_id: Option<String>,
    chapter_title: Option<String>,
    project_name: Option<String>,
    max_chars: Option<i64>,
}

// `on_cleanup` 要求闭包 Send + Sync，而 `Rc<GhostState>` 不是；按组件 id 存在
// 主线程 thread_local 里，卸载闭包只捕获 u32（与 editor/mod.rs 的 MOUNTS 同思路）。
thread_local! {
    static STATES: RefCell<HashMap<u32, Rc<GhostState>>> = RefCell::new(HashMap::new());
    static NEXT_STATE_ID: Cell<u32> = const { Cell::new(1) };
}

fn register_state(state: Rc<GhostState>) -> u32 {
    NEXT_STATE_ID.with(|cell| {
        let id = cell.get();
        cell.set(id.wrapping_add(1));
        STATES.with(|map| {
            map.borrow_mut().insert(id, state);
        });
        id
    })
}

fn show_ghost(state: &Rc<GhostState>, generation: u32, anchor: u32, text: &str) {
    if state.generation.get() != generation {
        return;
    }
    let id = format!("ghost-{generation}");
    let _ = with_active_editor(|handle| {
        handle.set_inline_draft(&id, "ghost", anchor, anchor, text, "ready");
    });
}

async fn request_ghost(
    alive: Arc<AtomicBool>,
    state: Rc<GhostState>,
    params: Rc<RequestParams>,
    generation: u32,
    avoid: Option<String>,
) {
    request_ghost_inner(Arc::clone(&alive), Rc::clone(&state), params, generation, avoid).await;
    // 无论提前返回、失败还是成功，只要代次未变，就结束本次「排期 / 在途」状态。
    if alive.load(Ordering::Relaxed) && state.generation.get() == generation {
        let _ = state.inflight.borrow_mut().take();
        state.request_pending.set(false);
    }
}

async fn request_ghost_inner(
    alive: Arc<AtomicBool>,
    state: Rc<GhostState>,
    params: Rc<RequestParams>,
    generation: u32,
    avoid: Option<String>,
) {
    if !alive.load(Ordering::Relaxed) || state.generation.get() != generation {
        return;
    }
    if !super::ghost_enabled() || !editor_has_focus() {
        return;
    }
    // IME 组合态期间不请求，避免把半截拼音当成上下文。
    if with_active_editor(|handle| handle.is_composing()).unwrap_or(false) {
        return;
    }
    // 锚点以 state 里的最新值为准：输入事件触发 schedule 时 ProseMirror 的选区
    // 可能还没推进，随后 selectionchange 会把 pending_anchor 校正到真实光标位置。
    let Some(anchor) = state.pending_anchor.get() else {
        return;
    };
    let Some((from_now, empty)) = current_anchor() else {
        return;
    };
    if !empty || from_now != anchor {
        return;
    }
    if state.in_cooldown(anchor) {
        return;
    }

    let context = match with_active_editor(|handle| {
        handle.get_context(BEFORE_MAX_CHARS, AFTER_MAX_CHARS)
    }) {
        Some(context) => context,
        None => return,
    };
    let before = context.before;
    if before.trim().chars().count() < MIN_CONTEXT_CHARS {
        return;
    }
    let after_trimmed = context.after.trim();
    let after_text = if after_trimmed.is_empty() {
        None
    } else {
        Some(head_chars(after_trimmed, AFTER_TEXT_LIMIT))
    };

    // 同锚点 + 同前文指纹 → 命中本地缓存，不再计费。
    let fingerprint = format!("{}:{}", before.chars().count(), tail_chars(&before, 32));
    if avoid.is_none() {
        if let Some(cached) = state.cache_get(anchor, &fingerprint) {
            show_ghost(&state, generation, anchor, &cached);
            return;
        }
    }

    if let Some(project_id) = params.project_id.as_deref().filter(|v| !v.is_empty()) {
        set_current_project_id(Some(project_id.to_string()));
    }

    let style_profile = style_summary();
    let max_chars = params.max_chars.unwrap_or_else(super::ghost_max_chars);
    let avoid_list: Option<Vec<&str>> = avoid.as_deref().map(|text| vec![text]);
    let body = GhostRequest {
        before_text: before.as_str(),
        after_text: after_text.as_deref(),
        story_note: None,
        style_profile: style_profile.as_deref(),
        project_name: params
            .project_name
            .as_deref()
            .filter(|value| !value.is_empty()),
        project_id: params
            .project_id
            .as_deref()
            .filter(|value| !value.is_empty()),
        chapter_id: params
            .chapter_id
            .as_deref()
            .filter(|value| !value.is_empty()),
        chapter_title: params
            .chapter_title
            .as_deref()
            .filter(|value| !value.is_empty()),
        max_chars,
        avoid: avoid_list,
    };

    let controller = match AbortController::new() {
        Ok(controller) => controller,
        Err(_) => return,
    };
    if let Some(previous) = state.inflight.borrow_mut().replace(controller.clone()) {
        previous.abort();
    }

    let result = post_ghost(&body, &controller).await;

    let Ok(data) = result else {
        return;
    };
    if !alive.load(Ordering::Relaxed) || state.generation.get() != generation {
        return;
    }
    if !editor_has_focus() {
        return;
    }
    let Some((from_after, empty_after)) = current_anchor() else {
        return;
    };
    if !empty_after || from_after != anchor {
        return;
    }
    let ghost = data.ghost.trim();
    if ghost.is_empty() {
        return;
    }
    *state.last_ghost.borrow_mut() = Some(ghost.to_string());
    if avoid.is_none() {
        state.cache_put(anchor, fingerprint, ghost.to_string());
    }
    show_ghost(&state, generation, anchor, ghost);
}

#[component]
pub fn GhostText(
    /// 当前项目 id。
    #[prop(optional)]
    project_id: Option<String>,
    /// 当前章节 id（服务端按项目 + 章节构建精简设定卡）。
    #[prop(optional)]
    chapter_id: Option<String>,
    /// 章节标题（仅用于提示质量）。
    #[prop(optional)]
    chapter_title: Option<String>,
    /// 书名（可选，仅用于提示质量）。
    #[prop(optional)]
    project_name: Option<String>,
    /// 覆盖单次建议最大字数（缺省按设置里的长度档位）。
    #[prop(optional)]
    max_chars: Option<i64>,
) -> impl IntoView {
    let alive = Arc::new(AtomicBool::new(true));
    let state = Rc::new(GhostState::default());
    let state_id = register_state(Rc::clone(&state));
    let params = Rc::new(RequestParams {
        project_id,
        chapter_id,
        chapter_title,
        project_name,
        max_chars,
    });

    let cancel: Rc<dyn Fn()> = {
        let alive = Arc::clone(&alive);
        let state = Rc::clone(&state);
        Rc::new(move || {
            if !alive.load(Ordering::Relaxed) {
                return;
            }
            state.next_generation();
            state.abort_inflight();
            state.pending_anchor.set(None);
            state.request_pending.set(false);
            clear_ghost_draft();
        })
    };

    let schedule: Rc<dyn Fn()> = {
        let alive = Arc::clone(&alive);
        let state = Rc::clone(&state);
        let params = Rc::clone(&params);
        Rc::new(move || {
            if !alive.load(Ordering::Relaxed) || !super::ghost_enabled() {
                return;
            }
            if !editor_has_focus() {
                return;
            }
            if with_active_editor(|handle| handle.is_composing()).unwrap_or(false) {
                return;
            }
            let Some((anchor, empty)) = current_anchor() else {
                return;
            };
            let generation = state.next_generation();
            state.abort_inflight();
            clear_ghost_draft();
            if !empty {
                state.pending_anchor.set(None);
                state.request_pending.set(false);
                return;
            }
            // 文档有变化（新的停笔周期）→ 清掉该锚点之前的忽略计数。
            state.reset_dismiss(anchor);
            state.pending_anchor.set(Some(anchor));
            state.request_pending.set(true);

            let alive = Arc::clone(&alive);
            let state = Rc::clone(&state);
            let params = Rc::clone(&params);
            spawn_local(async move {
                sleep_ms(IDLE_MS).await;
                if !alive.load(Ordering::Relaxed) || state.generation.get() != generation {
                    return;
                }
                request_ghost(alive, state, params, generation, None).await;
            });
        })
    };

    // ---- 事件接线 ----
    {
        let schedule = Rc::clone(&schedule);
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "input",
            move |_| {
                if editor_has_focus() {
                    schedule();
                }
            },
        );
        on_cleanup(move || listener.remove());
    }
    {
        let cancel = Rc::clone(&cancel);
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
        let schedule = Rc::clone(&schedule);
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
        let cancel = Rc::clone(&cancel);
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "blur",
            move |_| cancel(),
        );
        on_cleanup(move || listener.remove());
    }
    {
        // Esc 忽略（同锚点冷却）；Alt+] 换一条。
        let cancel = Rc::clone(&cancel);
        let alive = Arc::clone(&alive);
        let state = Rc::clone(&state);
        let params = Rc::clone(&params);
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "keydown",
            move |ev| {
                if !editor_has_focus() {
                    return;
                }
                let ev: web_sys::KeyboardEvent = ev.unchecked_into();
                let key = ev.key();
                if key == "Escape" {
                    if has_ghost_draft() || state.request_pending.get() {
                        if let Some(anchor) = state
                            .pending_anchor
                            .get()
                            .or_else(|| current_anchor().map(|(anchor, _)| anchor))
                        {
                            state.record_dismiss(anchor);
                        }
                        cancel();
                    }
                    return;
                }
                if ev.alt_key() && key == "]" {
                    if !has_ghost_draft() {
                        return;
                    }
                    ev.prevent_default();
                    let Some((anchor, empty)) = current_anchor() else {
                        return;
                    };
                    if !empty || state.in_cooldown(anchor) {
                        return;
                    }
                    let avoid = state.last_ghost.borrow().clone();
                    let generation = state.next_generation();
                    state.abort_inflight();
                    clear_ghost_draft();
                    state.pending_anchor.set(Some(anchor));
                    state.request_pending.set(true);
                    let alive = Arc::clone(&alive);
                    let state = Rc::clone(&state);
                    let params = Rc::clone(&params);
                    spawn_local(async move {
                        request_ghost(alive, state, params, generation, avoid).await;
                    });
                }
            },
        );
        on_cleanup(move || listener.remove());
    }

    // 光标移动 / 选区变化：输入导致的锚点微移跟随更新；真正移走才取消。
    // （ProseMirror 的文档变更会由 JS 插件自动清掉草稿，这里只负责在途请求与排期。）
    let selection_listener = {
        let cancel = Rc::clone(&cancel);
        let state = Rc::clone(&state);
        add_document_listener("selectionchange", move |_| {
            if !editor_has_focus() {
                cancel();
                return;
            }
            let Some((anchor, empty)) = current_anchor() else {
                cancel();
                return;
            };
            if !empty {
                cancel();
                return;
            }
            match state.pending_anchor.get() {
                Some(previous) if (anchor as i64 - previous as i64).abs() <= 4 => {
                    // 打字引起的光标推进（或相邻微调）：把排期 / 在途请求的锚点跟上。
                    state.pending_anchor.set(Some(anchor));
                }
                _ => cancel(),
            }
        })
    };

    on_cleanup(move || {
        alive.store(false, Ordering::Relaxed);
        let removed = STATES.with(|map| map.borrow_mut().remove(&state_id));
        if let Some(state) = removed {
            state.next_generation();
            state.abort_inflight();
            state.pending_anchor.set(None);
        }
        clear_ghost_draft();
        if let Some(id) = selection_listener {
            remove_document_listener(id);
        }
    });

    // headless：不渲染任何可见 DOM。
    view! { <></> }
}
