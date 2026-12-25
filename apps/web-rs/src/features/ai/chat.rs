//! AI 对话面板（对应 React 版 `workbench/web/ai/AiChatPanel.tsx` 的核心交互）。
//!
//! 协议：`POST /api/ai/chat-stream`（SSE），请求体沿用 `ChatRequest` 的
//! `conversationHistory` / `userMessage` / `projectId` 字段。
//!
//! 视觉概念「手稿边批」：用户消息是右侧墨色文字块，助手回复通栏排版、左侧
//! 石青竖线；思考 / 工具调用收成页边小字；朱砂只留给修改提案的采纳。
//!
//! 流式增量直接写信号；停止 = 从 thread_local 注册表取出句柄并 abort。
//! 句柄不能放信号/`Rc`：Leptos 的视图闭包要求 `Send + Sync`，而 `SseHandle`
//! 持有 JS 对象。与编辑器引擎同一套做法（thread_local + u64 令牌）。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use leptos::prelude::*;
use serde_json::json;
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::spawn_local;

use crate::components::Icon;
use crate::services::{post_sse, SseHandle};

use super::models::{
    tool_label, ChatAgentMeta, ChatMessage, ChatRole, ChatStatus, ToolEntity, ToolEvent,
    ToolStatus,
};
use super::sse::parse_frame;

thread_local! {
    /// 待发送的重写请求（项目页「重写」按钮写入，面板挂载/已挂载时消费）。
    static REWRITE_QUEUE: RefCell<Vec<String>> = RefCell::new(Vec::new());
    /// 已挂载面板的 rewrite 监听器（cleanup 时按 id 注销并释放）。
    static REWRITE_LISTENERS: RefCell<std::collections::HashMap<u64, wasm_bindgen::closure::Closure<dyn FnMut()>>> =
        RefCell::new(std::collections::HashMap::new());
    static REWRITE_NEXT: Cell<u64> = const { Cell::new(1) };
    /// 已挂载面板的「当前章节切换」监听器（cleanup 时按 id 注销并释放）。
    static SCOPE_LISTENERS: RefCell<HashMap<u64, wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>>> =
        RefCell::new(HashMap::new());
    static SCOPE_NEXT: Cell<u64> = const { Cell::new(1) };
    /// 已挂载面板的「页面离开 / 隐藏」落盘监听器（刷新、关标签页时兜底保存）。
    static PAGE_LISTENERS: RefCell<HashMap<u64, Vec<wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>>>> =
        RefCell::new(HashMap::new());
    static PAGE_NEXT: Cell<u64> = const { Cell::new(1) };
    static HANDLES: RefCell<HashMap<u64, (SseHandle, Arc<AtomicBool>)>> = RefCell::new(HashMap::new());
    static NEXT_TOKEN: Cell<u64> = const { Cell::new(1) };
}

fn abort_token(token: u64) {
    if let Some((handle, cancelled)) = HANDLES.with(|map| map.borrow_mut().remove(&token)) {
        // 先标记取消：已排队的帧/错误回调会直接返回，不再触碰已切换或已卸载的信号。
        cancelled.store(true, Ordering::Relaxed);
        handle.abort();
    }
}

fn insert_handle(handle: SseHandle, cancelled: Arc<AtomicBool>) -> u64 {
    NEXT_TOKEN.with(|cell| {
        let token = cell.get();
        cell.set(token.wrapping_add(1));
        HANDLES.with(|map| map.borrow_mut().insert(token, (handle, cancelled)));
        token
    })
}

/// 流自然结束后释放句柄（不标记取消，避免 `on_end` 被当成主动中止而跳过）。
fn release_token(token: u64) {
    HANDLES.with(|map| {
        map.borrow_mut().remove(&token);
    });
}

/// 排队一个重写请求：面板已挂载时通过自定义事件立刻消费；未挂载时下次挂载消费。
pub fn queue_rewrite(text: String) {
    REWRITE_QUEUE.with(|q| q.borrow_mut().push(text.clone()));
    if let Some(window) = web_sys::window() {
        use wasm_bindgen::JsCast;
        if let Ok(event) = web_sys::CustomEvent::new("nm:rewrite-request") {
            let _ = window.dispatch_event(event.unchecked_ref());
        }
    }
    let _ = text;
}

fn take_rewrite() -> Option<String> {
    REWRITE_QUEUE.with(|q| {
        let mut q = q.borrow_mut();
        if q.is_empty() { None } else { Some(q.remove(0)) }
    })
}

/// 空状态「本章上下文」：当前选中的章节标题与字数。
#[derive(Debug, Clone, PartialEq, Eq)]
struct ChapterContext {
    title: String,
    word_count: i64,
}

struct QuickPrompt {
    label: &'static str,
    desc: &'static str,
    prompt: &'static str,
}

const QUICK_PROMPTS: [QuickPrompt; 3] = [
    QuickPrompt {
        label: "续写本章",
        desc: "接着当前段落往下写，保持文风与人物语气",
        prompt: "请续写本章接下来的内容，保持文风、人物语气与情节连贯，直接给出续写正文。",
    },
    QuickPrompt {
        label: "检查设定冲突",
        desc: "对照角色、地点、物品设定，逐条指出矛盾",
        prompt: "检查本章内容与现有角色、地点、物品设定是否有冲突，逐条列出。",
    },
    QuickPrompt {
        label: "总结人物出场",
        desc: "梳理本章出场人物、行为与关系变化",
        prompt: "总结本章出场的人物、各自做了什么，以及彼此关系的变化。",
    },
];

/// 一条消息的独立槽位：正文存在各自的 `RwSignal` 里。
///
/// 流式增量只更新正在生成的那条消息的信号，其它消息不会收到通知，因此不会
/// 重新求值、也不会重复解析 Markdown。列表本身只保存轻量槽位（id + 角色 +
/// Copy 的信号句柄），增删消息时不再克隆整份 `Vec<ChatMessage>`。
#[derive(Clone)]
struct MessageSlot {
    id: String,
    role: ChatRole,
    signal: RwSignal<ChatMessage>,
}

fn push_message(
    slots: RwSignal<Vec<MessageSlot>>,
    message: ChatMessage,
) -> (String, RwSignal<ChatMessage>) {
    let id = message.id.clone();
    let role = message.role;
    let signal = RwSignal::new(message);
    slots.update(|list| {
        list.push(MessageSlot {
            id: id.clone(),
            role,
            signal,
        });
    });
    (id, signal)
}

#[cfg(test)]
fn message_signal(slots: RwSignal<Vec<MessageSlot>>, id: &str) -> Option<RwSignal<ChatMessage>> {
    slots.with_untracked(|list| {
        list.iter()
            .find(|slot| slot.id == id)
            .map(|slot| slot.signal)
    })
}

#[cfg(test)]
fn update_message(slots: RwSignal<Vec<MessageSlot>>, id: &str, f: impl FnOnce(&mut ChatMessage)) {
    if let Some(signal) = message_signal(slots, id) {
        signal.update(f);
    }
}

fn snapshot_messages(slots: RwSignal<Vec<MessageSlot>>) -> Vec<ChatMessage> {
    slots.with_untracked(|list| {
        list.iter()
            .map(|slot| slot.signal.get_untracked())
            .collect()
    })
}

fn slots_from_history(history: Vec<ChatMessage>) -> Vec<MessageSlot> {
    // 历史消息带着上次会话的 id（m-1、m-2…）；先推进本地计数器，避免新消息撞 key。
    super::models::reserve_ids_from(&history);
    let mut seen = std::collections::HashSet::new();
    history
        .into_iter()
        .map(|mut message| {
            // 旧版本在恢复历史后曾给新消息分配出重复 id（m-1、m-1…），
            // 这里给重复项补一个新 id：键控列表 `<For>` 遇到重复 key 会错乱。
            if !seen.insert(message.id.clone()) {
                message.id = super::models::next_id();
                seen.insert(message.id.clone());
            }
            let id = message.id.clone();
            let role = message.role;
            MessageSlot {
                id,
                role,
                signal: RwSignal::new(message),
            }
        })
        .collect()
}

// ============================================================
// 对话历史持久化（与旧 React 版 `chatHistoryCache.ts` 同键同形）
// ------------------------------------------------------------
// 存储键 `nm:chat:<projectId>:<scope>`，scope = 章节 id 或 "project"。
// 落盘字段只有 id/role/content/tools/agent/status/error：
//   · 不存 thinking（思维链仅当前会话内存可见）
//   · 不存 status=streaming 的消息（半截回复刷新后无法续帧）
//   · 最多保留最近 200 条；读取时校验并归一化，坏数据静默丢弃
// ============================================================

const CHAT_STORAGE_PREFIX: &str = "nm:chat:";
const MAX_PERSISTED_MESSAGES: usize = 200;
const CHAT_SCOPE_PROJECT: &str = "project";
const CHAT_EVENT_CHAPTER_CHANGED: &str = "nm:current-chapter-changed";
const CHAT_SAVE_DEBOUNCE_MS: i32 = 500;

fn chat_scope_key(chapter_id: &str) -> String {
    if chapter_id.is_empty() {
        CHAT_SCOPE_PROJECT.to_string()
    } else {
        chapter_id.to_string()
    }
}

fn chat_storage_key(project_id: &str, scope: &str) -> String {
    format!("{CHAT_STORAGE_PREFIX}{project_id}:{scope}")
}

fn tool_to_persisted(tool: &ToolEvent) -> serde_json::Value {
    let mut object = serde_json::Map::new();
    object.insert("id".into(), json!(tool.id));
    object.insert("name".into(), json!(tool.name));
    object.insert(
        "status".into(),
        json!(match tool.status {
            ToolStatus::Calling => "calling",
            ToolStatus::Success => "success",
            ToolStatus::Error => "error",
        }),
    );
    if let Some(result) = tool.result.as_ref() {
        object.insert("result".into(), json!(result));
    }
    if let Some(entity) = tool.entity.as_ref() {
        let mut entity_object = serde_json::Map::new();
        entity_object.insert("type".into(), json!(entity.kind));
        entity_object.insert("action".into(), json!(entity.action));
        if let Some(name) = entity.name.as_ref() {
            entity_object.insert("name".into(), json!(name));
        }
        object.insert("entity".into(), serde_json::Value::Object(entity_object));
    }
    serde_json::Value::Object(object)
}

fn agent_to_persisted(agent: &ChatAgentMeta) -> serde_json::Value {
    let mut object = serde_json::Map::new();
    object.insert("id".into(), json!(agent.id));
    object.insert("name".into(), json!(agent.name));
    if let Some(short) = agent.short.as_ref() {
        object.insert("short".into(), json!(short));
    }
    if let Some(color) = agent.color.as_ref() {
        object.insert("color".into(), json!(color));
    }
    if let Some(mode) = agent.mode.as_ref() {
        object.insert("mode".into(), json!(mode));
    }
    serde_json::Value::Object(object)
}

fn message_to_persisted(message: &ChatMessage) -> serde_json::Value {
    let mut object = serde_json::Map::new();
    object.insert("id".into(), json!(message.id));
    object.insert("role".into(), json!(message.role.as_str()));
    object.insert("content".into(), json!(message.content));
    object.insert(
        "tools".into(),
        serde_json::Value::Array(message.tools.iter().map(tool_to_persisted).collect()),
    );
    object.insert("agent".into(), agent_to_persisted(&message.agent));
    object.insert(
        "status".into(),
        json!(match message.status {
            ChatStatus::Streaming => "done",
            ChatStatus::Done => "done",
            ChatStatus::Error => "error",
        }),
    );
    if let Some(error) = message.error.as_ref().filter(|error| !error.is_empty()) {
        object.insert("error".into(), json!(error));
    }
    // 注意：不写 thinking。
    serde_json::Value::Object(object)
}

fn tool_from_persisted(value: &serde_json::Value) -> Option<ToolEvent> {
    let object = value.as_object()?;
    let id = object.get("id")?.as_str()?.to_string();
    let name = object.get("name")?.as_str()?.to_string();
    let status = match object.get("status").and_then(serde_json::Value::as_str) {
        Some("calling") => ToolStatus::Calling,
        Some("error") => ToolStatus::Error,
        _ => ToolStatus::Success,
    };
    let result = object
        .get("result")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    let entity = object
        .get("entity")
        .and_then(serde_json::Value::as_object)
        .map(|entity| ToolEntity {
            kind: entity
                .get("type")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string(),
            action: entity
                .get("action")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string(),
            name: entity
                .get("name")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string),
        });
    Some(ToolEvent {
        id,
        name,
        status,
        result,
        entity,
    })
}

fn agent_from_persisted(value: &serde_json::Value) -> Option<ChatAgentMeta> {
    let object = value.as_object()?;
    let id = object.get("id")?.as_str()?.to_string();
    let name = object.get("name")?.as_str()?.to_string();
    Some(ChatAgentMeta {
        id,
        name,
        short: object
            .get("short")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string),
        color: object
            .get("color")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string),
        mode: object
            .get("mode")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string),
    })
}

fn message_from_persisted(value: &serde_json::Value) -> Option<ChatMessage> {
    let object = value.as_object()?;
    let id = object
        .get("id")
        .and_then(serde_json::Value::as_str)
        .filter(|id| !id.is_empty())?
        .to_string();
    let role = match object.get("role").and_then(serde_json::Value::as_str) {
        Some("user") => ChatRole::User,
        Some("assistant") => ChatRole::Assistant,
        _ => return None,
    };
    let content = object
        .get("content")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();
    let tools = object
        .get("tools")
        .and_then(serde_json::Value::as_array)
        .map(|list| list.iter().filter_map(tool_from_persisted).collect())
        .unwrap_or_default();
    let agent = object
        .get("agent")
        .and_then(agent_from_persisted)
        .unwrap_or_default();
    // 旧数据或中断留下的 "streaming" 统一归一化为完成态，避免恢复后一直转圈。
    let status = match object.get("status").and_then(serde_json::Value::as_str) {
        Some("error") => ChatStatus::Error,
        _ => ChatStatus::Done,
    };
    let error = object
        .get("error")
        .and_then(serde_json::Value::as_str)
        .filter(|error| !error.is_empty())
        .map(str::to_string);
    Some(ChatMessage {
        id,
        role,
        content,
        // thinking 不落盘；旧数据里即使带了也丢弃。
        thinking: String::new(),
        tools,
        agent,
        status,
        error,
    })
}

fn history_to_persisted_json(messages: &[ChatMessage]) -> serde_json::Value {
    // 正在流式生成但已经出了正文 / 工具调用的消息也要落盘（按完成态保存）：
    // 用户在生成途中关闭面板、刷新页面或点「停止」时，已生成的部分不能丢；
    // 只有完全空白的流式占位消息才跳过。
    let stable: Vec<&ChatMessage> = messages
        .iter()
        .filter(|message| {
            message.status != ChatStatus::Streaming
                || !message.content.is_empty()
                || !message.tools.is_empty()
        })
        .collect();
    let start = stable.len().saturating_sub(MAX_PERSISTED_MESSAGES);
    serde_json::Value::Array(
        stable[start..]
            .iter()
            .map(|message| message_to_persisted(message))
            .collect(),
    )
}

fn persisted_json_to_history(value: &serde_json::Value) -> Vec<ChatMessage> {
    let Some(list) = value.as_array() else {
        return Vec::new();
    };
    let mut messages: Vec<ChatMessage> = list.iter().filter_map(message_from_persisted).collect();
    let start = messages.len().saturating_sub(MAX_PERSISTED_MESSAGES);
    if start > 0 {
        messages.drain(..start);
    }
    messages
}

fn parse_chat_history(raw: &str) -> Vec<ChatMessage> {
    serde_json::from_str::<serde_json::Value>(raw)
        .map(|value| persisted_json_to_history(&value))
        .unwrap_or_default()
}

fn chat_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

fn load_chat_history(project_id: &str, scope: &str) -> Vec<ChatMessage> {
    if project_id.is_empty() {
        return Vec::new();
    }
    let Some(storage) = chat_storage() else {
        return Vec::new();
    };
    let key = chat_storage_key(project_id, scope);
    match storage.get_item(&key) {
        Ok(Some(raw)) => parse_chat_history(&raw),
        _ => Vec::new(),
    }
}

fn save_chat_history(project_id: &str, scope: &str, messages: &[ChatMessage]) {
    if project_id.is_empty() {
        return;
    }
    let Some(storage) = chat_storage() else {
        return;
    };
    let key = chat_storage_key(project_id, scope);
    let value = history_to_persisted_json(messages);
    if value.as_array().is_some_and(|list| list.is_empty()) {
        let _ = storage.remove_item(&key);
        return;
    }
    let _ = storage.set_item(&key, &value.to_string());
}

fn clear_chat_history(project_id: &str, scope: &str) {
    if project_id.is_empty() {
        return;
    }
    if let Some(storage) = chat_storage() {
        let _ = storage.remove_item(&chat_storage_key(project_id, scope));
    }
}

#[component]
pub fn AiChatPanel(#[prop(optional)] project_id: Option<String>) -> impl IntoView {
    // 发送入口可能从弹窗 / 选择器 / 事件监听器等子作用域里被调用；如果直接在当前
    // owner 下 `push_message`，新建消息信号会挂在子作用域上，子作用域销毁（例如
    // 点选参考书后关闭弹窗）会把刚创建的消息信号一起 dispose，异步预检恢复后访问
    // 就会 WASM panic。因此创建消息信号时统一切回面板自身的 owner。
    //
    // 这里必须用 WeakOwner：`begin_send` 闭包本身挂在面板 owner 下，若捕获强引用
    // 会形成 owner → 闭包 → owner 的引用环，面板卸载时 cleanup 永远不会执行。
    let panel_owner = Owner::current().map(|owner| owner.downgrade());
    let scope_owner = panel_owner.clone();
    // 面板卸载后，在途的异步任务 / 流回调 / rAF 不能再访问已释放的响应式值。
    let panel_alive = Arc::new(AtomicBool::new(true));
    let storage_pid_value = project_id.clone().unwrap_or_default();
    let storage_pid_value = if storage_pid_value.is_empty() {
        crate::services::current_project_id_snapshot().unwrap_or_default()
    } else {
        storage_pid_value
    };
    let storage_pid = StoredValue::new(storage_pid_value);
    let initial_scope = chat_scope_key(&crate::features::editor::stored_current_chapter_id());
    let current_scope = StoredValue::new(initial_scope.clone());
    // 挂载时直接载入当前项目 + 当前章节的历史；之后按 scope 切换。
    let messages = RwSignal::new(slots_from_history(load_chat_history(
        &storage_pid.get_value(),
        &initial_scope,
    )));

    // 落盘：`save_now` 同步写入（回复完成 / 停止 / 面板卸载 / 页面离开时调用，
    // 不依赖定时器与清理时机）；`schedule_save` 用于用户消息入列这类可以合并的
    // 写入（500ms 防抖）。正在流式生成但已有正文的消息也会按完成态落盘。
    let save_now = StoredValue::new(move || {
        let project = storage_pid.get_value();
        let scope = current_scope.get_value();
        let snapshot = snapshot_messages(messages);
        save_chat_history(&project, &scope, &snapshot);
    });
    let save_timer = StoredValue::new(None::<i32>);
    let pending_save = StoredValue::new(false);
    let save_generation = StoredValue::new(0u64);
    let cancel_pending_save = StoredValue::new(move || {
        save_generation.set_value(save_generation.get_value().wrapping_add(1));
        pending_save.set_value(false);
        if let Some(id) = save_timer.get_value() {
            if let Some(window) = web_sys::window() {
                window.clear_timeout_with_handle(id);
            }
            save_timer.set_value(None);
        }
    });
    let schedule_save = StoredValue::new(move || {
        if pending_save.get_value() {
            return;
        }
        pending_save.set_value(true);
        let generation = save_generation.get_value().wrapping_add(1);
        save_generation.set_value(generation);
        let callback = wasm_bindgen::closure::Closure::once_into_js(move || {
            pending_save.set_value(false);
            save_timer.set_value(None);
            if save_generation.get_value() != generation {
                return;
            }
            save_now.with_value(|f| f());
        });
        if let Some(window) = web_sys::window() {
            use wasm_bindgen::JsCast;
            if let Ok(id) = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                callback.unchecked_ref(),
                CHAT_SAVE_DEBOUNCE_MS,
            ) {
                save_timer.set_value(Some(id));
            }
        }
    });
    let (input, set_input) = signal(String::new());
    let streaming = RwSignal::new(false);
    // 生成期间用户继续输入并发送的消息：排队，本轮结束后自动发出。
    let queued = RwSignal::new(Vec::<String>::new());
    let error = RwSignal::new(None::<String>);
    // 章节修改提案：收到 propose_chapter_edit 的 tool_result 时弹窗。
    let proposal = RwSignal::new(None::<super::proposal::ChapterProposal>);
    let active = StoredValue::new(None::<u64>);
    // 防止「流式占用」卡死：
    // - `send_generation`：每次发送 / 停止 / 切换会话 / 清空历史递增，旧预检回来
    //   发现代数已变就放弃，避免在已停止或已切换的会话上偷偷发起请求；
    // - `pending_generation`：最新一次已点击发送、还在做预检 / 技能上下文、尚未真正
    //   发起 SSE 的代数（0 表示没有挂起的预检）。
    // 只要 `streaming == true` 但既没有活动流（active 为空）也没有挂起的预检，就说明
    // 状态已经陈旧（旧标签页遗留 / 回调竞态），下次发送或排空队列时自动解锁。
    let send_generation = StoredValue::new(0u64);
    let pending_generation = StoredValue::new(0u64);
    let unlock_if_stale = move || {
        if streaming.get_untracked()
            && active.get_value().is_none()
            && pending_generation.get_value() == 0
        {
            streaming.set(false);
            true
        } else {
            false
        }
    };
    // 扫榜拆书：选一本参考书 → 以官方文案发起拆书（与 React 版同口径）。
    let picker_open = RwSignal::new(false);
    // 每次打开拆书选择器递增一次，驱动参考书列表重新拉取。
    // 注意不要直接依赖 picker_open：关闭选择器时也会触发资源重跑，进而把
    // 正在执行点击回调的弹窗子树销毁掉，导致 WASM 访问已释放的响应式值而 panic。
    let references_tick = RwSignal::new(0u32);
    // 技能（润色 / 改文 / 审阅等）：挂载时拉取一次列表；激活后随请求带
    // skillId + extraContext（与 React 版手写台 AI 对话同口径）。
    let skills = RwSignal::new(Vec::<super::skills::SkillMeta>::new());
    let active_skill = RwSignal::new(None::<super::skills::SkillMeta>);
    let skill_picker_open = RwSignal::new(false);
    let skills_alive = Arc::clone(&panel_alive);
    spawn_local(async move {
        let list = super::skills::fetch_skills().await;
        if !skills_alive.load(Ordering::Relaxed) {
            return;
        }
        if !list.is_empty() {
            skills.set(list);
        }
    });
    let project_id_for_dialog = StoredValue::new(project_id.clone().unwrap_or_default());
    let references_project_id = project_id.clone().unwrap_or_default();
    let references = LocalResource::new(move || {
        // 每次打开拆书选择器时重新拉取：扫榜面板可能在本面板挂载之后才收藏新书，
        // 只挂载时拉一次会一直显示旧的空列表。
        let _ = references_tick.get();
        let prop_pid = references_project_id.clone();
        async move {
            let pid = if prop_pid.is_empty() {
                crate::services::current_project_id_snapshot().unwrap_or_default()
            } else {
                prop_pid
            };
            if pid.is_empty() {
                return Ok(Vec::new());
            }
            crate::features::writing::api::list_references(&pid).await
        }
    });

    // 空状态用的「本章上下文」：挂载时读一次当前章节（失败则显示尚未选择章节）。
    let pid_for_context = project_id.clone().unwrap_or_default();
    let chapter_context = LocalResource::new(move || {
        let prop_pid = pid_for_context.clone();
        async move {
            let pid = if prop_pid.is_empty() {
                crate::services::current_project_id_snapshot().unwrap_or_default()
            } else {
                prop_pid
            };
            if pid.is_empty() {
                return None;
            }
            let current_id = crate::features::editor::stored_current_chapter_id();
            if current_id.is_empty() {
                return None;
            }
            let chapters = crate::features::writing::api::list_chapters(&pid).await.ok()?;
            chapters
                .into_iter()
                .find(|chapter| chapter.id == current_id)
                .map(|chapter| ChapterContext {
                    title: chapter.title,
                    word_count: chapter.word_count,
                })
        }
    });

    // 滚动跟随：用户停在底部时随流式内容自动贴底；上滑后出现「回到底部」。
    let log_ref = NodeRef::<leptos::html::Div>::new();
    let input_ref = NodeRef::<leptos::html::Textarea>::new();
    let stick_to_bottom = RwSignal::new(true);
    let show_jump = RwSignal::new(false);

    let scroll_alive = Arc::clone(&panel_alive);
    let scroll_to_bottom = StoredValue::new(move || {
        let alive = Arc::clone(&scroll_alive);
        leptos::leptos_dom::helpers::request_animation_frame(move || {
            if !alive.load(Ordering::Relaxed) {
                return;
            }
            if let Some(el) = log_ref.get() {
                el.set_scroll_top(el.scroll_height());
            }
        });
    });

    // 输入框随内容增高（24–160px）。
    let resize_input = move || {
        if let Some(el) = input_ref.get() {
            let style = web_sys::HtmlElement::style(&el);
            let _ = style.set_property("height", "auto");
            let height = el.scroll_height().clamp(24, 160);
            let _ = style.set_property("height", &format!("{height}px"));
        }
    };
    let resize_alive = Arc::clone(&panel_alive);
    Effect::new(move |_| {
        let _ = input.get();
        let alive = Arc::clone(&resize_alive);
        leptos::leptos_dom::helpers::request_animation_frame(move || {
            if alive.load(Ordering::Relaxed) {
                resize_input();
            }
        });
    });

    // 消息列表变化 / 流式增量到达时，若用户仍在底部则贴底。
    // 只订阅列表与最后一条消息（正在生成的那条）的正文长度，不触碰历史消息。
    Effect::new(move |_| {
        let _ = messages.with(|list| {
            list.last().map(|slot| slot.signal.with(|m| m.content.len()))
        });
        let _ = streaming.get();
        if stick_to_bottom.get_untracked() {
            scroll_to_bottom.with_value(|f| f());
        }
    });

    // 工具开关（与 React 版一致，默认开）：关闭后只凭对话历史作答。
    let enable_tools = RwSignal::new(true);

    // 排队发送：本轮流结束（完成 / 出错 / 停止）后调用，取出队首继续发送。
    // 在 `send` 定义后填充；提前声明以便流回调直接调用。
    let drain_queue: StoredValue<Option<Box<dyn Fn() + Send + Sync>>> = StoredValue::new(None);
    let drain_next = move || {
        drain_queue.with_value(|f| {
            if let Some(f) = f.as_ref() {
                f();
            }
        });
    };

    // 真正发起流式请求（已通过预检）。助手占位消息已在点击发送时同步入列，
    // 这里只负责发请求并把增量写进它。
    let stream_panel_alive = Arc::clone(&panel_alive);
    let start_stream = move |text: String, extra_context: String, assistant_signal: RwSignal<ChatMessage>| {
        let payload_history: Vec<serde_json::Value> = messages.with_untracked(|list| {
            list.iter()
                .filter_map(|slot| {
                    slot.signal.with_untracked(|m| {
                        (m.status == ChatStatus::Done && !m.content.is_empty())
                            .then(|| json!({ "role": m.role.as_str(), "content": m.content }))
                    })
                })
                .collect()
        });

        streaming.set(true);

        let mut body = json!({
            "conversationHistory": payload_history,
            "userMessage": text,
            "projectId": project_id.clone(),
            "enableTools": enable_tools.get_untracked(),
        });
        if let Some(skill) = active_skill.get_untracked() {
            if let Some(map) = body.as_object_mut() {
                map.insert("skillId".into(), json!(skill.id));
                if !extra_context.is_empty() {
                    map.insert("extraContext".into(), json!(extra_context));
                }
            }
        }

        let cancelled = Arc::new(AtomicBool::new(false));
        let frame_cancelled = cancelled.clone();
        let err_cancelled = cancelled.clone();
        // 本轮流是否已经收到完成帧：done 帧会立即释放占用并排空队列，
        // 旧流随后到达的 `on_end` 不能再响完成音或把错误挂到新流上。
        let completed = Rc::new(Cell::new(false));
        let completed_frame = Rc::clone(&completed);
        let completed_end = Rc::clone(&completed);
        let alive_frame = Arc::clone(&stream_panel_alive);
        let alive_end = Arc::clone(&stream_panel_alive);
        // 本轮流在句柄注册表里的令牌：`on_end` 据此只清理自己这一轮的句柄，
        // 不会误清用户已发起的新一轮请求。
        let stream_token: Rc<Cell<Option<u64>>> = Rc::new(Cell::new(None));
        let end_token = Rc::clone(&stream_token);
        let frame_token = Rc::clone(&stream_token);
        let handle = post_sse(
            "/ai/chat-stream",
            JsValue::from_str(&body.to_string()),
            move |frame| {
                if frame_cancelled.load(Ordering::Relaxed)
                    || !alive_frame.load(Ordering::Relaxed)
                {
                    return;
                }
                let Some(frame) = parse_frame(&frame) else { return };
                let data = serde_json::Value::Object(frame.data.clone());
                let is_done = frame.is_done();
                let is_error = frame.is_error();
                // 章节提案：tool_result.entity 是 chapter/propose 时弹窗。
                if let Some(entity) = data
                    .get("tool_result")
                    .and_then(|r| r.get("entity"))
                {
                    if let Some(found) = super::proposal::read_chapter_proposal(entity) {
                        proposal.set(Some(found));
                    }
                }
                // 只更新当前这条助手消息的独立信号，其它消息不会收到通知。
                assistant_signal.update(|message| {
                    message.apply_event(&data);
                    if is_error && message.error.is_none() {
                        message.status = ChatStatus::Error;
                        message.error =
                            Some(frame.error_message().unwrap_or("生成失败，请重试").to_string());
                    }
                });
                if is_done {
                    // 完成帧即视为本轮流结束：立刻把消息收尾为 Done，并释放活动句柄
                    // 标记。否则旧流的 `on_end` 会误以为自己仍是当前流，把排队发送
                    // 刚启动的下一轮 `streaming` 又重置回 false。
                    completed_frame.set(true);
                    assistant_signal.update(|message| {
                        if message.status == ChatStatus::Streaming {
                            message.status = ChatStatus::Done;
                        }
                    });
                    // 完成提示音：只在正常完成时响（停止 / 失败不响）。
                    crate::features::appearance::play_done_sound();
                    if let Some(token) = frame_token.get() {
                        if active.get_value() == Some(token) {
                            active.set_value(None);
                        }
                    }
                    pending_generation.set_value(0);
                    streaming.set(false);
                    // 立即同步落盘，不依赖防抖定时器 / 面板卸载时机。
                    // 不主动 abort —— 让读取循环自然收尾，`on_end` 负责释放句柄与提示音。
                    save_now.with_value(|f| f());
                    drain_next();
                } else if is_error {
                    streaming.set(false);
                    pending_generation.set_value(0);
                    // 只中止本轮的句柄：竞态下 active 可能已经指向下一轮排队消息，
                    // 误中止会把下一轮刚发出的流掐掉。
                    if let Some(token) = frame_token.get() {
                        abort_token(token);
                        if active.get_value() == Some(token) {
                            active.set_value(None);
                        }
                    }
                    save_now.with_value(|f| f());
                    drain_next();
                }
            },
            move |err| {
                let token = end_token.get();
                if let Some(token) = token {
                    release_token(token);
                }
                if err_cancelled.load(Ordering::Relaxed)
                    || !alive_end.load(Ordering::Relaxed)
                {
                    return;
                }
                let is_current = token.is_some() && active.get_value() == token;
                if is_current {
                    active.set_value(None);
                }
                // 已完成帧收尾的流（可能已经排空并启动了下一轮）：忽略后续回调。
                if completed_end.get() {
                    return;
                }
                if let Some(message) = err {
                    // 「停止」/错误帧后主动 abort 会让读取循环报 aborted —— 这不是新错误，
                    // 否则界面上会在真正的失败原因后面再挂一条 "signal is aborted"。
                    // 但即使吞掉这条错误，也要把本轮占用释放掉，否则会永远卡在生成中。
                    if message.to_lowercase().contains("abort") {
                        assistant_signal.update(|item| {
                            if item.status == ChatStatus::Streaming {
                                item.status = ChatStatus::Done;
                            }
                        });
                        if is_current {
                            streaming.set(false);
                            pending_generation.set_value(0);
                            save_now.with_value(|f| f());
                            drain_next();
                        }
                        return;
                    }
                    error.set(Some(message.clone()));
                    assistant_signal.update(|item| {
                        if item.status == ChatStatus::Streaming {
                            item.status = ChatStatus::Error;
                            item.error = Some(message.clone());
                        }
                    });
                } else {
                    assistant_signal.update(|item| {
                        if item.status == ChatStatus::Streaming {
                            item.status = ChatStatus::Done;
                        }
                    });
                }
                if is_current {
                    streaming.set(false);
                    save_now.with_value(|f| f());
                    drain_next();
                }
            },
        );
        let token = insert_handle(handle, cancelled);
        stream_token.set(Some(token));
        active.set_value(Some(token));
    };
    let start_stream = StoredValue::new(start_stream);

    // 真正开始一轮发送（已确认空闲、消息已入队）。用户发送与队列排空共用，
    // 避免排空时再走一遍队列判断造成自激循环。
    let begin_panel_alive = Arc::clone(&panel_alive);
    let begin_send = StoredValue::new(move |text: String| {
        stick_to_bottom.set(true);
        show_jump.set(false);

        // 用户消息与助手占位先同步入列（不等预检 / 技能上下文请求），
        // 点发送即刻看到「正在写…」；即使预检失败也要留下用户消息的痕迹。
        let create_messages = || {
            let (_, user_signal) = push_message(messages, ChatMessage::user(text.clone()));
            let (assistant_id, assistant_signal) =
                push_message(messages, ChatMessage::streaming_assistant());
            (user_signal, assistant_id, assistant_signal)
        };
        let (user_signal, assistant_id, assistant_signal) = match panel_owner.as_ref() {
            Some(weak) => match weak.upgrade() {
                Some(owner) => owner.with(create_messages),
                // 面板已卸载：不再创建消息、不再发起请求。
                None => return,
            },
            None => create_messages(),
        };
        schedule_save.with_value(|f| f());
        let generation = send_generation.get_value().wrapping_add(1);
        send_generation.set_value(generation);
        pending_generation.set_value(generation);
        streaming.set(true);

        let send_alive = Arc::clone(&begin_panel_alive);
        spawn_local(async move {
            // 未配置 Key 时后端只会在 SSE 里回一句笼统的「流式对话失败」，
            // 用户无从下手。这里先查一次配置给出可操作提示（Ollama / Magpie 不需要 Key）。
            // Magpie 必须指定模型：模型为空时也先提示去拉取列表挑一个。
            let precheck_error: Option<&'static str> =
                match crate::features::settings::ai::fetch_config().await {
                    Ok(cfg) => {
                        let local_provider = matches!(cfg.provider.as_str(), "ollama" | "magpie");
                        if !local_provider && !cfg.api_key_configured {
                            Some("还没有配置 AI API Key。请到「设置 → AI 设置」填写服务商密钥后再试。")
                        } else if cfg.provider == "magpie" && cfg.model.trim().is_empty() {
                            Some("还没有选择 Magpie 模型。请到「设置 → AI 设置」点「拉取列表」挑一个模型后再试。")
                        } else {
                            None
                        }
                    }
                    // 配置接口失败不阻断（可能只是暂时不可达），按原流程继续。
                    Err(_) => None,
                };
            // 面板已卸载：信号都已释放，直接退出。
            if !send_alive.load(Ordering::Relaxed) {
                return;
            }
            // 预检期间用户点了停止 / 切换了会话 / 又发了新消息：这一轮已作废。
            if send_generation.get_value() != generation {
                return;
            }
            if let Some(message) = precheck_error {
                if pending_generation.get_value() == generation {
                    pending_generation.set_value(0);
                }
                streaming.set(false);
                // 预检失败：撤掉尚未开始的助手占位，错误只挂在用户消息下。
                messages.update(|list| list.retain(|slot| slot.id != assistant_id));
                user_signal.update(|item| {
                    item.status = ChatStatus::Error;
                    item.error = Some(message.to_string());
                });
                schedule_save.with_value(|f| f());
                drain_next();
                return;
            }
            // 技能上下文：按激活技能的 contextKeys 收集实体资料（无技能 / 无需上下文时为空）。
            let extra_context = match active_skill.get_untracked() {
                Some(skill) if !skill.context_keys.is_empty() => {
                    let pid = crate::services::current_project_id_snapshot().unwrap_or_default();
                    super::skills::build_skill_context(&pid, &skill.context_keys).await
                }
                _ => String::new(),
            };
            if !send_alive.load(Ordering::Relaxed) {
                return;
            }
            // 预检 / 技能上下文准备期间用户点了「停止」或切了会话：占位已收尾，不再发起请求。
            if send_generation.get_value() != generation
                || assistant_signal.with_untracked(|item| item.status != ChatStatus::Streaming)
            {
                if pending_generation.get_value() == generation {
                    pending_generation.set_value(0);
                }
                // 兜底保持不变量：只有确实没有新预检在跑时才释放 streaming，
                // 否则旧发送的过期回调会把新一轮（B）的预检占用误清掉。
                if active.get_value().is_none() && pending_generation.get_value() == 0 {
                    streaming.set(false);
                }
                drain_next();
                return;
            }
            start_stream.with_value(|f| f(text, extra_context, assistant_signal));
            if pending_generation.get_value() == generation {
                pending_generation.set_value(0);
            }
        });
    });

    // 发送入口：生成期间把新消息排队（不丢输入），空闲时先做 AI 配置预检再进入流式。
    let send_impl = move || {
        let text = input.get_untracked().trim().to_string();
        if text.is_empty() {
            return;
        }
        // 先自愈陈旧的「占用」状态（例如旧标签页遗留或回调竞态导致的 streaming=true，
        // 但既没有活动流也没有挂起预检）。否则用户每次发送都只会进队列，永远发不出去。
        unlock_if_stale();
        if streaming.get_untracked() {
            queued.update(|queue| queue.push(text));
            set_input.set(String::new());
            error.set(None);
            return;
        }
        // 空闲但队列里还有历史遗留的待发送消息：让旧队列先发，新消息排到队尾。
        if queued.with_untracked(|queue| !queue.is_empty()) {
            queued.update(|queue| queue.push(text));
            set_input.set(String::new());
            error.set(None);
            drain_next();
            return;
        }
        set_input.set(String::new());
        error.set(None);
        begin_send.with_value(|f| f(text));
    };

    // view! 里的多个事件闭包会各自 move 捕获，故包装成可复制的 handle。
    let send = StoredValue::new(send_impl);

    // 填充排队发送的排空函数：取队首 → 直接开始下一轮。
    drain_queue.set_value(Some(Box::new(move || {
        unlock_if_stale();
        if streaming.get_untracked() {
            return;
        }
        let next = queued.with_untracked(|queue| queue.first().cloned());
        let Some(text) = next else {
            return;
        };
        queued.update(|queue| {
            if !queue.is_empty() {
                queue.remove(0);
            }
        });
        begin_send.with_value(|f| f(text));
    })));

    // 「重写」请求：项目页顶栏排队 → 这里消费并直接发送。
    //
    // ★ 监听器必须随组件卸载注销：早期版本用 `Closure::forget()` 泄漏监听器，
    //   面板被 dockview 卸载后事件仍会触发 → 访问已释放的 signal → WASM panic。
    //   句柄存 thread_local，cleanup 时 remove + drop（只捕获 u64，满足 Send+Sync）。
    let listener_id = REWRITE_LISTENERS.with(|listeners| {
        let id = REWRITE_NEXT.with(|cell| {
            let id = cell.get();
            cell.set(id.wrapping_add(1));
            id
        });
        let handler = wasm_bindgen::closure::Closure::<dyn FnMut()>::new({
            let send = send;
            move || {
                if let Some(text) = take_rewrite() {
                    set_input.set(text);
                    send.with_value(|f| f());
                }
            }
        });
        if let Some(window) = web_sys::window() {
            use wasm_bindgen::JsCast;
            let _ = window.add_event_listener_with_callback(
                "nm:rewrite-request",
                handler.as_ref().unchecked_ref(),
            );
        }
        listeners.borrow_mut().insert(id, handler);
        id
    });
    on_cleanup(move || {
        if let Some(handler) = REWRITE_LISTENERS.with(|listeners| listeners.borrow_mut().remove(&listener_id)) {
            use wasm_bindgen::JsCast;
            if let Some(window) = web_sys::window() {
                let _ = window.remove_event_listener_with_callback(
                    "nm:rewrite-request",
                    handler.as_ref().unchecked_ref(),
                );
            }
            drop(handler);
        }
    });
    // 挂载时立即消费一次（请求可能在本面板挂载前排队）。
    if let Some(text) = take_rewrite() {
        set_input.set(text);
        send.with_value(|f| f());
    }

    let stop = move || {
        if let Some(token) = active.get_value() {
            abort_token(token);
            active.set_value(None);
        }
        // 让仍在预检 / 收集技能上下文的旧发送作废，避免停止后又偷偷发起请求。
        send_generation.set_value(send_generation.get_value().wrapping_add(1));
        pending_generation.set_value(0);
        streaming.set(false);
        // 「停止」后把正在生成的那条收尾为完成态（保留已生成的部分），并立即落盘。
        // 若还在预检阶段、占位完全为空，则直接移除，避免留下空白助手消息。
        let empty_placeholder_id = messages.with_untracked(|list| {
            let slot = list.last()?;
            let empty = slot.signal.with_untracked(|item| {
                item.status == ChatStatus::Streaming
                    && item.content.trim().is_empty()
                    && item.thinking.trim().is_empty()
                    && item.tools.is_empty()
            });
            if empty {
                Some(slot.id.clone())
            } else {
                slot.signal.update(|item| {
                    if item.status == ChatStatus::Streaming {
                        item.status = ChatStatus::Done;
                    }
                });
                None
            }
        });
        if let Some(id) = empty_placeholder_id {
            messages.update(|list| list.retain(|slot| slot.id != id));
        }
        save_now.with_value(|f| f());
        drain_next();
    };

    // 切换章节：先把旧会话立即落盘，再载入新 scope 的历史。
    // 旧会话在途的流会被取消，避免回复串到新章。
    let switch_scope = StoredValue::new(move |chapter_id: String| {
        let next_scope = chat_scope_key(&chapter_id);
        let old_scope = current_scope.get_value();
        if next_scope == old_scope {
            return;
        }
        let project = storage_pid.get_value();
        let old_snapshot = snapshot_messages(messages);
        save_chat_history(&project, &old_scope, &old_snapshot);
        cancel_pending_save.with_value(|f| f());
        if let Some(token) = active.get_value() {
            abort_token(token);
            active.set_value(None);
        }
        send_generation.set_value(send_generation.get_value().wrapping_add(1));
        pending_generation.set_value(0);
        streaming.set(false);
        error.set(None);
        proposal.set(None);
        queued.set(Vec::new());
        current_scope.set_value(next_scope.clone());
        // 切换章节事件来自项目页 Effect 的派发，当前作用域不是面板 owner；
        // 新载入的消息信号必须挂在面板 owner 下，否则下次切章时旧信号已被释放。
        let load_slots = || slots_from_history(load_chat_history(&project, &next_scope));
        let next_slots = match scope_owner.as_ref() {
            Some(weak) => match weak.upgrade() {
                Some(owner) => owner.with(load_slots),
                None => return,
            },
            None => load_slots(),
        };
        messages.set(next_slots);
        stick_to_bottom.set(true);
        show_jump.set(false);
    });

    // 监听项目页的章节切换事件（`nm:current-chapter-changed`，detail.chapterId）。
    // 与 rewrite 监听器同样存 thread_local，cleanup 时注销并释放，避免卸载后泄漏。
    let scope_listener_id = SCOPE_LISTENERS.with(|listeners| {
        let id = SCOPE_NEXT.with(|cell| {
            let id = cell.get();
            cell.set(id.wrapping_add(1));
            id
        });
        let handler =
            wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
                use wasm_bindgen::JsCast;
                let Ok(event) = event.dyn_into::<web_sys::CustomEvent>() else {
                    return;
                };
                let detail = event.detail();
                let chapter_id = js_sys::Reflect::get(&detail, &JsValue::from_str("chapterId"))
                    .ok()
                    .and_then(|value| value.as_string())
                    .unwrap_or_default();
                switch_scope.with_value(|f| f(chapter_id));
            });
        if let Some(window) = web_sys::window() {
            use wasm_bindgen::JsCast;
            let _ = window.add_event_listener_with_callback(
                CHAT_EVENT_CHAPTER_CHANGED,
                handler.as_ref().unchecked_ref(),
            );
        }
        listeners.borrow_mut().insert(id, handler);
        id
    });
    on_cleanup(move || {
        if let Some(handler) =
            SCOPE_LISTENERS.with(|listeners| listeners.borrow_mut().remove(&scope_listener_id))
        {
            use wasm_bindgen::JsCast;
            if let Some(window) = web_sys::window() {
                let _ = window.remove_event_listener_with_callback(
                    CHAT_EVENT_CHAPTER_CHANGED,
                    handler.as_ref().unchecked_ref(),
                );
            }
            drop(handler);
        }
    });

    // 页面刷新 / 关闭标签页 / 切到后台时兜底落盘：不依赖面板卸载回调，
    // 正在生成中的半截回复也会按完成态保存。
    let page_listener_id = PAGE_NEXT.with(|cell| {
        let id = cell.get();
        cell.set(id.wrapping_add(1));
        id
    });
    {
        use wasm_bindgen::JsCast;
        let flush: Rc<dyn Fn()> = Rc::new(move || save_now.with_value(|f| f()));
        let mut handlers: Vec<wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>> = Vec::new();
        if let Some(window) = web_sys::window() {
            for event_name in ["pagehide", "beforeunload"] {
                let flush = Rc::clone(&flush);
                let handler = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
                    move |_event: web_sys::Event| flush(),
                );
                let _ = window.add_event_listener_with_callback(
                    event_name,
                    handler.as_ref().unchecked_ref(),
                );
                handlers.push(handler);
            }
            if let Some(document) = window.document() {
                let flush = Rc::clone(&flush);
                let document_for_event = document.clone();
                let handler = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
                    move |_event: web_sys::Event| {
                        if document_for_event.hidden() {
                            flush();
                        }
                    },
                );
                let _ = document.add_event_listener_with_callback(
                    "visibilitychange",
                    handler.as_ref().unchecked_ref(),
                );
                handlers.push(handler);
            }
        }
        PAGE_LISTENERS.with(|listeners| {
            listeners.borrow_mut().insert(page_listener_id, handlers);
        });
    }
    on_cleanup(move || {
        // 只注销本面板注册的页面级监听器。
        use wasm_bindgen::JsCast;
        let handlers = PAGE_LISTENERS.with(|listeners| {
            listeners.borrow_mut().remove(&page_listener_id)
        });
        if let (Some(window), Some(handlers)) = (web_sys::window(), handlers) {
            for handler in &handlers {
                for event_name in ["pagehide", "beforeunload"] {
                    let _ = window.remove_event_listener_with_callback(
                        event_name,
                        handler.as_ref().unchecked_ref(),
                    );
                }
                if let Some(document) = window.document() {
                    let _ = document.remove_event_listener_with_callback(
                        "visibilitychange",
                        handler.as_ref().unchecked_ref(),
                    );
                }
            }
            drop(handlers);
        }
    });

    // 面板卸载（关闭 AI 对话面板 / 离开项目页）：取消挂起的定时写入，中止在途
    // 流，并把当前会话立即落盘（生成中的半截回复按完成态保存，不丢内容）。
    on_cleanup(move || {
        panel_alive.store(false, Ordering::Relaxed);
        if let Some(token) = active.get_value() {
            abort_token(token);
            active.set_value(None);
        }
        cancel_pending_save.with_value(|f| f());
        save_now.with_value(|f| f());
    });

    let on_scroll = move |_| {
        if let Some(el) = log_ref.get() {
            let distance = el.scroll_height() - el.scroll_top() - el.client_height();
            let at_bottom = distance <= 24;
            stick_to_bottom.set(at_bottom);
            show_jump.set(!at_bottom);
        }
    };

    // 标题栏智能体名：只在最后一条消息的身份变化时更新。
    let last_agent = Memo::new(move |_| {
        messages.with(|list| {
            list.last()
                .map(|slot| slot.signal.with(|m| m.agent.name.clone()))
                .unwrap_or_else(|| "对话智能体".to_string())
        })
    });

    view! {
        <div class="flex h-full min-h-0 flex-col">
            // 标题条：33px，与 React 版 `AiChatPanel` 同规格
            <div class="flex h-[33px] shrink-0 items-center justify-between px-3">
                <span class="text-xs font-semibold text-tone">"AI 对话"</span>
                <span class="flex items-center gap-1.5">
                    <button
                        type="button"
                        class=move || {
                            if enable_tools.get() {
                                "flex items-center gap-1 rounded-chip px-1 py-0.5 text-xs text-primary bg-primary/10"
                            } else {
                                "flex items-center gap-1 rounded-chip px-1 py-0.5 text-xs text-muted-foreground"
                            }
                        }
                        title=move || {
                            if enable_tools.get() {
                                "工具已开：AI 可查章节、角色、参考书、笔记，并能提交正文修改提案（需你确认）"
                            } else {
                                "工具已关：AI 只能凭对话内容作答，看不到书里的资料"
                            }
                        }
                        aria-pressed=move || enable_tools.get()
                        aria-label="工具调用开关"
                        on:click=move |_| enable_tools.update(|v| *v = !*v)
                    >
                        <Icon name="wrench" size=12/>
                        {move || if enable_tools.get() { "工具" } else { "工具关" }}
                    </button>
                    <span class="text-xs text-tone-3" title="当前智能体：对话智能体（chat）">
                        {last_agent}
                    </span>
                    <Show when=move || !messages.with(|list| list.is_empty())>
                        <button
                            type="button"
                            class="ai-icon-btn rounded-chip p-0.5 text-tone-3 hover:text-tone"
                            title="清空对话"
                            aria-label="清空对话"
                            on:click=move |_| {
                                if let Some(token) = active.get_value() {
                                    abort_token(token);
                                    active.set_value(None);
                                }
                                send_generation.set_value(send_generation.get_value().wrapping_add(1));
                                pending_generation.set_value(0);
                                streaming.set(false);
                                cancel_pending_save.with_value(|f| f());
                                messages.set(Vec::new());
                                error.set(None);
                                proposal.set(None);
                                queued.set(Vec::new());
                                stick_to_bottom.set(true);
                                show_jump.set(false);
                                clear_chat_history(
                                    &storage_pid.get_value(),
                                    &current_scope.get_value(),
                                );
                            }
                        >
                            <Icon name="trash-2" size=12/>
                        </button>
                    </Show>
                </span>
            </div>

            <div class="relative min-h-0 flex-1">
                <div
                    node_ref=log_ref
                    class="h-full space-y-4 overflow-y-auto px-3 py-4"
                    role="log"
                    aria-live="polite"
                    aria-label="对话消息"
                    aria-busy=move || streaming.get().to_string()
                    on:scroll=on_scroll
                >
                    <Show when=move || messages.with(|list| list.is_empty())>
                        <div class="ai-empty">
                            <div class="ai-empty-context">
                                <div class="ai-empty-label">"当前章节"</div>
                                {move || match chapter_context.get() {
                                    None => view! {
                                        <div class="ai-empty-title">"读取中…"</div>
                                    }.into_any(),
                                    Some(None) => view! {
                                        <>
                                            <div class="ai-empty-title">"尚未选择章节"</div>
                                            <div class="ai-empty-meta">"在章节列表选中一章后，AI 会围绕它作答。"</div>
                                        </>
                                    }.into_any(),
                                    Some(Some(ctx)) => view! {
                                        <>
                                            <div class="ai-empty-title">
                                                {if ctx.title.trim().is_empty() { "未命名章节".to_string() } else { ctx.title }}
                                            </div>
                                            <div class="ai-empty-meta mc-num">{format!("{} 字", ctx.word_count)}</div>
                                        </>
                                    }.into_any(),
                                }}
                            </div>
                            <div class="ai-empty-prompts">
                                {QUICK_PROMPTS
                                    .iter()
                                    .map(|item| {
                                        let prompt = item.prompt;
                                        view! {
                                            <button
                                                type="button"
                                                class="ai-prompt"
                                                on:click=move |_| {
                                                    set_input.set(prompt.to_string());
                                                    send.with_value(|f| f());
                                                }
                                            >
                                                <span class="ai-prompt-label">{item.label}</span>
                                                <span class="ai-prompt-desc">{item.desc}</span>
                                            </button>
                                        }
                                    })
                                    .collect_view()}
                            </div>
                        </div>
                    </Show>
                    // 按消息 id 键控：新增 / 清空消息只增删对应槽位，已完成消息的
                    // 组件实例保持挂载，不会重新解析 Markdown 或重播入场动画。
                    <For
                        each=move || messages.get()
                        key=|slot| slot.id.clone()
                        children=|slot: MessageSlot| match slot.role {
                            ChatRole::User => {
                                view! { <UserMessage message=slot.signal/> }.into_any()
                            }
                            ChatRole::Assistant => {
                                view! { <AssistantMessage message=slot.signal/> }.into_any()
                            }
                        }
                    />
                </div>
                <Show when=move || show_jump.get()>
                    <button
                        type="button"
                        class="ai-quiet-btn ai-icon-btn absolute bottom-3 right-4 flex items-center gap-1 px-2.5 py-1 text-xs shadow-card"
                        aria-label="回到底部"
                        on:click=move |_| {
                            stick_to_bottom.set(true);
                            show_jump.set(false);
                            scroll_to_bottom.with_value(|f| f());
                        }
                    >
                        <Icon name="chevron-down" size=12/>
                        "回到底部"
                    </button>
                </Show>
            </div>

            <Show when=move || error.get().is_some()>
                <div class="mx-3 mb-2 rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive" role="alert">
                    {move || error.get().unwrap_or_default()}
                </div>
            </Show>

            // 输入区：纸面 + 细线，focus-within 整卡描石青；下方保留快捷键提示。
            <div class="shrink-0 px-3 pb-3 pt-2">
                <div class="ai-composer">
                    <Show when=move || queued.with(|queue| !queue.is_empty())>
                        <div class="flex flex-wrap items-center gap-1 px-3 pt-2 text-xs text-tone-3">
                            <span>"待发送"</span>
                            {move || queued.get().into_iter().enumerate().map(|(index, text)| {
                                let preview: String = if text.chars().count() > 16 {
                                    format!("{}…", text.chars().take(16).collect::<String>())
                                } else {
                                    text.clone()
                                };
                                view! {
                                    <span
                                        class="flex max-w-full items-center gap-1 rounded-chip border border-border bg-muted/50 px-1.5 py-0.5 text-tone-2"
                                        title=text
                                    >
                                        <span class="truncate">{preview}</span>
                                        <button
                                            type="button"
                                            class="ai-icon-btn shrink-0 opacity-70 hover:opacity-100"
                                            aria-label="取消排队消息"
                                            title="取消排队消息"
                                            on:click=move |_| {
                                                queued.update(|queue| {
                                                    if index < queue.len() {
                                                        queue.remove(index);
                                                    }
                                                });
                                            }
                                        >
                                            <Icon name="x" size=11/>
                                        </button>
                                    </span>
                                }.into_any()
                            }).collect_view()}
                        </div>
                    </Show>
                    <div class="px-3 pt-2.5">
                        <textarea
                            node_ref=input_ref
                            class="ai-input mc-scroll"
                            rows="1"
                            placeholder="围绕这一章问点什么…"
                            prop:value=move || input.get()
                            on:input=move |ev| {
                                set_input.set(event_target_value(&ev));
                                resize_input();
                            }
                            on:keydown=move |ev: web_sys::KeyboardEvent| {
                                // 中文输入法组字期间按 Enter 是确认候选词，不能当成发送。
                                if ev.key() == "Enter" && !ev.shift_key() && !ev.is_composing() {
                                    ev.prevent_default();
                                    send.with_value(|f| f());
                                }
                            }
                        ></textarea>
                    </div>
                    <div class="flex items-end gap-1.5 px-2 pb-2 pt-1">
                        <div class="flex min-w-0 flex-1 flex-wrap items-center gap-1">
                            <button
                                type="button"
                                class="ai-icon-btn flex items-center gap-1 rounded-chip px-1 py-0.5 text-xs text-muted-foreground transition-colors hover:text-tone disabled:pointer-events-none disabled:opacity-40"
                                title="扫榜拆书：从扫榜收藏的书里选一本，AI 就地拆书，报告自动存入参考书"
                                aria-label="扫榜拆书：选择收藏的书"
                                on:click=move |_| {
                                    references_tick.update(|tick| *tick = tick.wrapping_add(1));
                                    picker_open.set(true);
                                }
                            >
                                <Icon name="book-marked" size=12/>
                                "拆书"
                            </button>
                            <button
                                type="button"
                                class="ai-icon-btn flex items-center gap-1 rounded-chip px-1 py-0.5 text-xs text-muted-foreground transition-colors hover:text-tone"
                                title="选择技能：润色 / 改文 / 审阅等（激活后本轮对话叠加专家提示词与相关资料）"
                                aria-label="选择技能"
                                on:click=move |_| skill_picker_open.set(true)
                            >
                                <Icon name="wand-2" size=12/>
                                "技能"
                            </button>
                            {move || active_skill.get().map(|skill| {
                                let color = skill.color_or_default().to_string();
                                let name = skill.name.clone();
                                let desc = skill.description.clone();
                                view! {
                                    <span
                                        class="flex max-w-full items-center gap-1 rounded-chip px-1.5 py-0.5 text-xs"
                                        style=format!("color:{color};background:hsl(var(--muted) / 0.6);border:1px solid {color}55")
                                        title=desc
                                        data-skill=skill.id.clone()
                                    >
                                        <Icon name="sparkles" size=12/>
                                        <span class="truncate">{name}</span>
                                        <button
                                            type="button"
                                            class="ai-icon-btn ml-0.5 shrink-0 opacity-70 hover:opacity-100"
                                            aria-label="取消技能"
                                            title="取消技能"
                                            on:click=move |_| active_skill.set(None)
                                        >
                                            <Icon name="x" size=12/>
                                        </button>
                                    </span>
                                }
                            })}
                        </div>
                        <Show when=move || streaming.get()>
                            <button
                                type="button"
                                class="ai-icon-btn flex size-7 shrink-0 items-center justify-center rounded-full border border-border text-xs text-tone-2 hover:bg-muted"
                                title="停止生成"
                                aria-label="停止生成"
                                on:click=move |_| stop()
                            >
                                "■"
                            </button>
                        </Show>
                        <button
                            type="button"
                            class="ai-icon-btn flex size-7 shrink-0 items-center justify-center rounded-full bg-primary text-primary-foreground transition-transform active:scale-95 disabled:opacity-40"
                            title=move || if streaming.get() { "排队发送（当前回复完成后自动发送）" } else { "发送" }
                            aria-label="发送"
                            disabled=move || input.get().trim().is_empty()
                            on:click=move |_| send.with_value(|f| f())
                        >
                            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                <path d="M12 19V5"></path>
                                <path d="m5 12 7-7 7 7"></path>
                            </svg>
                        </button>
                    </div>
                    <div class="border-t border-border px-3 py-1.5 text-xs text-tone-3">
                        "Enter 发送 · Shift+Enter 换行"
                    </div>
                </div>
            </div>
            <Show when=move || skill_picker_open.get()>
                <div
                    class="fixed inset-0 z-[9997] flex items-start justify-center bg-black/30 px-4 pt-[14vh]"
                    on:click=move |_| skill_picker_open.set(false)
                >
                    <div
                        class="flex max-h-[70vh] w-full max-w-md flex-col overflow-hidden rounded-xl border border-border bg-card shadow-2xl"
                        role="dialog"
                        aria-label="选择技能"
                        on:click=move |ev| ev.stop_propagation()
                    >
                        <div class="flex shrink-0 items-center justify-between border-b border-border px-3 py-2 text-xs font-medium">
                            <span>"选择技能（润色 / 改文 / 审阅）"</span>
                            <button
                                type="button"
                                class="ai-icon-btn rounded-chip p-0.5 text-tone-3 hover:text-tone"
                                aria-label="关闭技能选择"
                                on:click=move |_| skill_picker_open.set(false)
                            >
                                <Icon name="x" size=12/>
                            </button>
                        </div>
                        <div class="min-h-0 flex-1 overflow-y-auto p-2">
                            {move || {
                                let list = skills.get();
                                if list.is_empty() {
                                    view! {
                                        <div class="p-3 text-xs text-muted-foreground">
                                            "暂无可用技能。请确认插件已启动，或在「设置 → 技能库」中启用技能。"
                                        </div>
                                    }
                                    .into_any()
                                } else {
                                    view! {
                                        <div class="flex flex-col gap-1">
                                            {list
                                                .into_iter()
                                                .map(|skill| {
                                                    let color = skill.color_or_default().to_string();
                                                    let is_active = active_skill
                                                        .get()
                                                        .map(|current| current.id == skill.id)
                                                        .unwrap_or(false);
                                                    let name = skill.name.clone();
                                                    let desc = skill.description.clone();
                                                    let skill_for_click = skill.clone();
                                                    view! {
                                                        <button
                                                            type="button"
                                                            class=if is_active {
                                                                "rounded-lg border border-primary/40 bg-primary/10 px-2 py-1.5 text-left text-xs"
                                                            } else {
                                                                "rounded-lg border border-transparent px-2 py-1.5 text-left text-xs hover:bg-muted/60"
                                                            }
                                                            aria-pressed=is_active
                                                            on:click=move |_| {
                                                                if is_active {
                                                                    active_skill.set(None);
                                                                } else {
                                                                    active_skill.set(Some(skill_for_click.clone()));
                                                                }
                                                                skill_picker_open.set(false);
                                                            }
                                                        >
                                                            <div class="flex items-center gap-1.5 font-medium" style=format!("color:{color}")>
                                                                <Icon name="sparkles" size=12/>
                                                                <span>{name}</span>
                                                                {is_active.then(|| view! {
                                                                    <span class="ml-auto text-xs text-muted-foreground">"已激活"</span>
                                                                })}
                                                            </div>
                                                            <div class="mt-0.5 text-xs text-muted-foreground">{desc}</div>
                                                        </button>
                                                    }
                                                })
                                                .collect_view()}
                                        </div>
                                    }
                                    .into_any()
                                }
                            }}
                        </div>
                        <div class="shrink-0 border-t border-border px-3 py-1.5 text-xs text-muted-foreground">
                            "激活后叠加该技能的专家提示词，并按技能需要注入角色 / 伏笔 / 大纲等资料；AI 只能提交修改提案，写入正文仍需你确认。"
                        </div>
                    </div>
                </div>
            </Show>
            <Show when=move || picker_open.get()>
                <div
                    class="fixed inset-0 z-[9997] flex items-start justify-center bg-black/30 px-4 pt-[14vh]"
                    on:click=move |_| picker_open.set(false)
                >
                    <div
                        class="w-full max-w-md overflow-hidden rounded-xl border border-border bg-card shadow-2xl"
                        role="dialog"
                        aria-label="扫榜拆书：选择参考书"
                        on:click=move |ev| ev.stop_propagation()
                    >
                        <div class="border-b border-border px-3 py-2 text-xs font-medium">
                            "扫榜拆书：选一本参考书"
                        </div>
                        <div class="max-h-80 overflow-y-auto p-2">
                            {move || match references.get() {
                                None => view! { <div class="p-3"><crate::components::Spinner/></div> }.into_any(),
                                Some(Err(err)) => view! {
                                    <div class="p-2 text-xs text-destructive">{err.message}</div>
                                }.into_any(),
                                Some(Ok(books)) if books.is_empty() => view! {
                                    <div class="p-3 text-xs text-muted-foreground">
                                        "参考书是空的。可去「扫榜」收藏、用下方「番茄藏书」拉取一本，或上传 .txt。"
                                    </div>
                                }.into_any(),
                                Some(Ok(books)) => view! {
                                    <div class="flex flex-col gap-1">
                                        {books.into_iter().map(|book| {
                                            let title = book.title.clone();
                                            let author = book.author.clone().unwrap_or_default();
                                            let intro = book
                                                .chapters
                                                .first()
                                                .map(|chapter| chapter.content.clone())
                                                .filter(|text| !text.is_empty())
                                                .unwrap_or_else(|| book.content.clone());
                                            let title_for_click = title.clone();
                                            let author_for_click = author.clone();
                                            let send = send;
                                            view! {
                                                <button
                                                    type="button"
                                                    class="rounded-lg border px-2 py-1.5 text-left text-xs hover:bg-muted/60"
                                                    on:click=move |_| {
                                                        let mut prompt = format!(
                                                            "请对《{title_for_click}》（作者：{author_for_click}）进行拆书分析。以下是该书的官方文案：

{intro}

请分节输出：1) 题材定位与核心卖点；2) 核心冲突与钩子设计；3) 从文案推断的人物配置；4) 开篇策略；5) 可借鉴的写作手法。"
                                                        );
                                                        if author_for_click.is_empty() {
                                                            prompt = format!(
                                                                "请对《{title_for_click}》进行拆书分析。以下是该书的官方文案：

{intro}

请分节输出：1) 题材定位与核心卖点；2) 核心冲突与钩子设计；3) 从文案推断的人物配置；4) 开篇策略；5) 可借鉴的写作手法。"
                                                            );
                                                        }
                                                        set_input.set(prompt);
                                                        send.with_value(|f| f());
                                                        // 发送后再关闭选择器：先关闭会同步销毁当前点击
                                                        // 回调所在的弹窗子树，后续响应式访问可能 panic。
                                                        picker_open.set(false);
                                                    }
                                                >
                                                    <div class="font-medium">{title}</div>
                                                    {(!author.is_empty()).then(|| view! {
                                                        <div class="text-xs text-muted-foreground">{author}</div>
                                                    })}
                                                </button>
                                            }
                                        }).collect_view()}
                                    </div>
                                }.into_any(),
                            }}
                        </div>
                        <div class="flex items-center justify-between gap-2 border-t border-border px-3 py-2 text-xs">
                            <span class="text-muted-foreground">"想拆番茄小说？拉取后会自动存入参考书"</span>
                            <button
                                type="button"
                                class="ai-icon-btn flex items-center gap-1 rounded-chip border border-border px-2 py-1 text-xs text-foreground transition-colors hover:bg-muted/60"
                                title="番茄藏书：粘贴番茄分享文案 / 链接 / 书号，拉取后自动存入参考书"
                                aria-label="打开番茄藏书"
                                on:click=move |_| {
                                    // 先打开面板再关弹窗：先关会同步销毁当前点击回调所在的弹窗子树。
                                    crate::features::shell::open_panel("tomatodl");
                                    picker_open.set(false);
                                }
                            >
                                <Icon name="download" size=12/>
                                "番茄藏书"
                            </button>
                        </div>
                    </div>
                </div>
            </Show>
            <Show when=move || proposal.get().is_some()>
                {move || proposal.get().map(|item| view! {
                    <super::proposal::ChapterProposalDialog
                        proposal=item
                        project_id=project_id_for_dialog.with_value(|pid| pid.clone())
                        on_accept=Callback::new(move |accepted: super::proposal::ChapterProposal| {
                            proposal.set(None);
                            accept_proposal(
                                accepted,
                                project_id_for_dialog.with_value(|pid| pid.clone()),
                            );
                        })
                        on_close=Callback::new(move |_| proposal.set(None))
                    />
                })}
            </Show>
        </div>
    }
}

/// 用户消息：右侧墨色文字块（浅绢底 + 细线），不做气泡、不标「我」。
#[component]
fn UserMessage(message: RwSignal<ChatMessage>) -> impl IntoView {
    let content = Memo::new(move |_| message.with(|m| m.content.clone()));
    let error = Memo::new(move |_| message.with(|m| m.error.clone()));
    view! {
        <div class="ai-msg-enter flex justify-end">
            <div class="ai-user-block">
                <div>{move || content.get()}</div>
                {move || {
                    error
                        .get()
                        .map(|err| view! { <div class="ai-error" role="alert">{err}</div> }.into_any())
                }}
            </div>
        </div>
    }
}

/// 助手消息：通栏排版，左侧石青竖线 + 小号智能体名。
#[component]
fn AssistantMessage(message: RwSignal<ChatMessage>) -> impl IntoView {
    // 流式正文按帧合批：同一帧内多个 chunk 只更新一次 display_content，
    // 下游的 Markdown 解析与 DOM 更新也就每帧最多一次。
    let display_content = RwSignal::new(message.with_untracked(|m| m.content.clone()));
    let raf_scheduled = Arc::new(AtomicBool::new(false));
    Effect::new(move |_| {
        // 只读长度即可订阅正文变化，避免每个 chunk 克隆整段正文。
        let _ = message.with(|m| m.content.len());
        if raf_scheduled.swap(true, Ordering::Relaxed) {
            return;
        }
        let raf_scheduled = Arc::clone(&raf_scheduled);
        leptos::leptos_dom::helpers::request_animation_frame(move || {
            raf_scheduled.store(false, Ordering::Relaxed);
            // 消息 / 行组件可能已随清空、切章或面板卸载被 dispose：用 try_* 访问。
            let Some(latest) = message.try_with_untracked(|m| m.content.clone()) else {
                return;
            };
            if display_content
                .try_with_untracked(|current| current != &latest)
                .unwrap_or(false)
            {
                let _ = display_content.try_set(latest);
            }
        });
    });

    // 以下派生值各自成 Memo：只有对应字段变化时才通知下游，流式正文追加
    // 不会让思考 / 工具 / 错误区反复重建。
    let agent_name = Memo::new(move |_| message.with(|m| m.agent.name.clone()));
    let status = Memo::new(move |_| message.with(|m| m.status));
    let thinking = Memo::new(move |_| {
        message.with(|m| {
            if m.thinking.trim().is_empty() {
                None
            } else {
                Some(m.thinking.clone())
            }
        })
    });
    let tools = Memo::new(move |_| {
        message.with(|m| {
            if m.tools.is_empty() {
                return None;
            }
            let total = m.tools.len();
            let calling = m
                .tools
                .iter()
                .filter(|tool| tool.status == ToolStatus::Calling)
                .count();
            let failed = m
                .tools
                .iter()
                .filter(|tool| tool.status == ToolStatus::Error)
                .count();
            let summary = if calling > 0 {
                format!("正在查阅 {total} 项资料…")
            } else if failed > 0 {
                format!("查阅了 {total} 项资料（{failed} 项失败）")
            } else {
                format!("查阅了 {total} 项资料")
            };
            let rows = m
                .tools
                .iter()
                .map(|tool| (tool_label(&tool.name), tool.status))
                .collect::<Vec<_>>();
            Some((summary, rows))
        })
    });
    let error = Memo::new(move |_| message.with(|m| m.error.clone()));
    // Markdown 解析结果按帧缓存：只有 display_content 变化时才重新解析。
    let parsed = Memo::new(move |_| {
        let text = display_content.get();
        if text.trim().is_empty() {
            None
        } else {
            Some(parse_markdown(&text))
        }
    });

    let thinking_view = move || {
        thinking.get().map(|text| {
            let summary = if status.get() == ChatStatus::Streaming
                && display_content.with(|text| text.trim().is_empty())
            {
                "正在思考…"
            } else {
                "思考过程"
            };
            view! {
                <details class="ai-margin-note">
                    <summary>
                        <span class="ai-disclosure-mark" aria-hidden="true">"▸"</span>
                        {summary}
                    </summary>
                    <div class="ai-thinking-body">{text}</div>
                </details>
            }
            .into_any()
        })
    };

    let tools_view = move || {
        tools.get().map(|(summary, rows)| {
            let rows = rows
                .into_iter()
                .map(|(label, tool_status)| {
                    let (status_text, status_class) = match tool_status {
                        ToolStatus::Calling => ("进行中", "ai-tool-status-calling"),
                        ToolStatus::Success => ("完成", "ai-tool-status-ok"),
                        ToolStatus::Error => ("失败", "ai-tool-status-error"),
                    };
                    view! {
                        <li>
                            <span>{label}</span>
                            <span class=status_class>{status_text}</span>
                        </li>
                    }
                })
                .collect_view();
            view! {
                <details class="ai-margin-note">
                    <summary>
                        <span class="ai-disclosure-mark" aria-hidden="true">"▸"</span>
                        {summary}
                    </summary>
                    <ul class="ai-tools-list">{rows}</ul>
                </details>
            }
            .into_any()
        })
    };

    let body_view = move || parsed.get().map(|blocks| render_blocks(&blocks));

    let cursor_view = move || -> Option<AnyView> {
        if status.get() != ChatStatus::Streaming {
            return None;
        }
        let has_content = display_content.with(|text| !text.trim().is_empty());
        if has_content {
            Some(view! { <span class="ai-cursor" aria-hidden="true"></span> }.into_any())
        } else {
            let thinking_now = message.with(|m| !m.thinking.trim().is_empty());
            Some(
                view! {
                    <span class="ai-streaming-status" role="status">
                        <span class="ai-cursor" aria-hidden="true"></span>
                        {if thinking_now { "正在思考…" } else { "正在写…" }}
                    </span>
                }
                .into_any(),
            )
        }
    };

    let error_view = move || {
        error
            .get()
            .map(|err| view! { <div class="ai-error" role="alert">{err}</div> }.into_any())
    };

    view! {
        <div class="ai-msg-enter">
            <div class="ai-rail">
                <div class="ai-agent">{move || agent_name.get()}</div>
                {thinking_view}
                {tools_view}
                <div class="ai-md">
                    {body_view}
                    {cursor_view}
                </div>
                {error_view}
            </div>
        </div>
    }
}

/// 确认提案 → 写库。
///
/// - `append`：把提案正文追加到章节 content 末尾；
/// - `replace`：整体替换。
///
/// 提案正文是纯文本，写库前按 React 版 `plainTextToHtml` 同口径转成段落 HTML
/// （否则编辑器 / 服务端拿到的是没有 `<p>` 的裸文本）。
/// 写成功后派发 `nm:chapter-written`，项目页据此把新正文同步进编辑器与章节缓存，
/// 作者不用刷新就能看到改后的正文和「修改对比」。
///
/// 与 React 版一致：字数由服务端按 HTML 重算，这里只传 content + wordCount 提示。
fn accept_proposal(proposal: super::proposal::ChapterProposal, project_id: String) {
    use crate::services::api_put;
    use wasm_bindgen_futures::spawn_local;

    let chapter_id = proposal.chapter_id.clone();
    if chapter_id.is_empty() {
        crate::components::push_toast(
            crate::components::ToastKind::Error,
            "提案缺少章节 id，无法写入",
        );
        return;
    }

    spawn_local(async move {
        let mut html = super::plain_text_to_html(proposal.content.trim());
        if proposal.mode == super::proposal::ProposalMode::Append {
            if let Ok(chapters) =
                crate::features::writing::api::list_chapters(&project_id).await
            {
                if let Some(existing) = chapters.into_iter().find(|c| c.id == chapter_id) {
                    let base = existing.content.trim();
                    if !base.is_empty() {
                        let base_html = if base.contains('<') {
                            base.to_string()
                        } else {
                            super::plain_text_to_html(base)
                        };
                        html = format!("{base_html}{html}");
                    }
                }
            }
        }
        // 直接 PUT：不走 writing::update_chapter —— 后者要求传 project_id 并会
        // 覆盖 X-Project-Id，而聊天面板没有持有项目 id（已在挂载时设置过全局值）。
        let body = serde_json::json!({
            "content": html,
            "wordCount": proposal.next_chars.max(0),
        });
        match api_put::<serde_json::Value, _>(&format!("/chapters/{chapter_id}"), &body).await {
            Ok(_) => {
                crate::components::push_toast(
                    crate::components::ToastKind::Success,
                    "提案已写入章节",
                );
                let detail = js_sys::Object::new();
                let _ = js_sys::Reflect::set(
                    &detail,
                    &JsValue::from_str("chapterId"),
                    &JsValue::from_str(&chapter_id),
                );
                let _ = js_sys::Reflect::set(
                    &detail,
                    &JsValue::from_str("content"),
                    &JsValue::from_str(&html),
                );
                crate::features::editor::dispatch_custom_event(
                    "nm:chapter-written",
                    detail.as_ref(),
                );
            }
            Err(err) => crate::components::push_toast(
                crate::components::ToastKind::Error,
                format!("写入失败：{}", err.message),
            ),
        }
    });
}

// ============================================================
// 安全 Markdown 渲染（纯 Rust 解析 → Leptos 节点，绝不注入 innerHTML）
// ============================================================

#[derive(Debug, Clone, PartialEq, Eq)]
enum MdBlock {
    Paragraph(Vec<MdInline>),
    Heading { level: u8, inlines: Vec<MdInline> },
    Code { code: String },
    List { ordered: bool, start: u64, items: Vec<Vec<MdInline>> },
    Quote(Vec<MdInline>),
    Rule,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum MdInline {
    Text(String),
    Bold(Vec<MdInline>),
    Italic(Vec<MdInline>),
    Code(String),
    Link { text: Vec<MdInline>, href: String },
    Break,
}

fn parse_markdown(input: &str) -> Vec<MdBlock> {
    let normalized = input.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut blocks = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // 围栏代码块：流式输出里还没闭合时，剩余内容按代码渲染（安全）。
        if trimmed.starts_with("```") {
            i += 1;
            let mut code_lines: Vec<&str> = Vec::new();
            while i < lines.len() {
                if lines[i].trim().starts_with("```") {
                    i += 1;
                    break;
                }
                code_lines.push(lines[i]);
                i += 1;
            }
            blocks.push(MdBlock::Code {
                code: code_lines.join("\n"),
            });
            continue;
        }

        if let Some((level, rest)) = parse_heading(trimmed) {
            blocks.push(MdBlock::Heading {
                level,
                inlines: parse_inlines(rest),
            });
            i += 1;
            continue;
        }

        if is_rule(trimmed) {
            blocks.push(MdBlock::Rule);
            i += 1;
            continue;
        }

        if trimmed.starts_with('>') {
            let mut quote_lines: Vec<String> = Vec::new();
            while i < lines.len() {
                let t = lines[i].trim();
                if !t.starts_with('>') {
                    break;
                }
                let body = t.strip_prefix('>').unwrap_or(t).trim_start();
                quote_lines.push(body.to_string());
                i += 1;
            }
            blocks.push(MdBlock::Quote(parse_inlines(&quote_lines.join("\n"))));
            continue;
        }

        if let Some(first) = parse_list_item(trimmed) {
            let ordered = first.ordered;
            let start = first.number;
            let mut items: Vec<Vec<MdInline>> = Vec::new();
            while i < lines.len() {
                let raw = lines[i];
                let t = raw.trim();
                if t.is_empty() {
                    break;
                }
                if let Some(item) = parse_list_item(t) {
                    if item.ordered != ordered {
                        break;
                    }
                    items.push(parse_inlines(item.content));
                    i += 1;
                } else if raw.starts_with("  ") || raw.starts_with('\t') {
                    // 缩进续行并入上一项。
                    if let Some(last) = items.last_mut() {
                        last.push(MdInline::Break);
                        last.extend(parse_inlines(t));
                    }
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MdBlock::List { ordered, start, items });
            continue;
        }

        // 普通段落：遇到空行或新块起始行结束。
        let mut para_lines: Vec<String> = Vec::new();
        while i < lines.len() {
            let t = lines[i].trim();
            if t.is_empty() {
                break;
            }
            if !para_lines.is_empty() && starts_new_block(t) {
                break;
            }
            para_lines.push(t.to_string());
            i += 1;
        }
        blocks.push(MdBlock::Paragraph(parse_inlines(&para_lines.join("\n"))));
    }
    blocks
}

fn parse_heading(line: &str) -> Option<(u8, &str)> {
    let level = line.chars().take_while(|c| *c == '#').count();
    if level == 0 || level > 6 {
        return None;
    }
    let rest = &line[level..];
    if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
        Some((level as u8, rest.trim()))
    } else {
        None
    }
}

fn is_rule(line: &str) -> bool {
    let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    compact.len() >= 3
        && (compact.chars().all(|c| c == '-')
            || compact.chars().all(|c| c == '*')
            || compact.chars().all(|c| c == '_'))
}

struct ParsedListItem<'a> {
    ordered: bool,
    number: u64,
    content: &'a str,
}

fn parse_list_item(line: &str) -> Option<ParsedListItem<'_>> {
    for marker in ["- ", "* ", "+ "] {
        if let Some(rest) = line.strip_prefix(marker) {
            return Some(ParsedListItem {
                ordered: false,
                number: 0,
                content: rest.trim_start(),
            });
        }
    }
    let digits = line.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        let rest = &line[digits..];
        if let Some(after) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some(ParsedListItem {
                ordered: true,
                number: line[..digits].parse::<u64>().unwrap_or(1),
                content: after.trim_start(),
            });
        }
    }
    None
}

fn starts_new_block(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("```")
        || t.starts_with('>')
        || parse_heading(t).is_some()
        || is_rule(t)
        || parse_list_item(t).is_some()
}

fn parse_inlines(input: &str) -> Vec<MdInline> {
    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();
    parse_inline_range(&chars, 0, len)
}

fn parse_inline_range(chars: &[char], start: usize, end: usize) -> Vec<MdInline> {
    let mut out: Vec<MdInline> = Vec::new();
    let mut buf = String::new();
    let mut i = start;
    while i < end {
        let ch = chars[i];
        match ch {
            '\n' => {
                push_text(&mut out, &mut buf);
                out.push(MdInline::Break);
                i += 1;
            }
            '`' => {
                if let Some(close) = find_closing_backtick(chars, i + 1, end) {
                    push_text(&mut out, &mut buf);
                    out.push(MdInline::Code(chars[i + 1..close].iter().collect()));
                    i = close + 1;
                } else {
                    buf.push(ch);
                    i += 1;
                }
            }
            '*' | '_' => {
                let double = i + 1 < end && chars[i + 1] == ch;
                let prev_ok = ch != '_' || i == start || !chars[i - 1].is_alphanumeric();
                let next_ok = i + 1 < end && !chars[i + 1].is_whitespace();
                let allowed = prev_ok && next_ok;
                if allowed && double {
                    if let Some(close) = find_double_marker(chars, i + 2, end, ch) {
                        push_text(&mut out, &mut buf);
                        out.push(MdInline::Bold(parse_inline_range(chars, i + 2, close)));
                        i = close + 2;
                        continue;
                    }
                }
                if allowed {
                    if let Some(close) = find_single_marker(chars, i + 1, end, ch) {
                        push_text(&mut out, &mut buf);
                        out.push(MdInline::Italic(parse_inline_range(chars, i + 1, close)));
                        i = close + 1;
                        continue;
                    }
                }
                buf.push(ch);
                i += 1;
            }
            '[' => {
                if let Some((text_end, after_href, href)) = parse_link(chars, i, end) {
                    push_text(&mut out, &mut buf);
                    out.push(MdInline::Link {
                        text: parse_inline_range(chars, i + 1, text_end),
                        href,
                    });
                    i = after_href;
                } else {
                    buf.push(ch);
                    i += 1;
                }
            }
            _ => {
                buf.push(ch);
                i += 1;
            }
        }
    }
    push_text(&mut out, &mut buf);
    out
}

fn push_text(out: &mut Vec<MdInline>, buf: &mut String) {
    if !buf.is_empty() {
        out.push(MdInline::Text(std::mem::take(buf)));
    }
}

fn find_closing_backtick(chars: &[char], from: usize, end: usize) -> Option<usize> {
    (from..end).find(|&j| chars[j] == '`')
}

fn find_double_marker(chars: &[char], from: usize, end: usize, marker: char) -> Option<usize> {
    let mut j = from;
    while j + 1 < end {
        if j > from && chars[j] == marker && chars[j + 1] == marker {
            return Some(j);
        }
        j += 1;
    }
    None
}

fn find_single_marker(chars: &[char], from: usize, end: usize, marker: char) -> Option<usize> {
    let mut j = from;
    while j < end {
        if chars[j] == marker {
            let is_double = j + 1 < end && chars[j + 1] == marker;
            if !is_double && j > from && !chars[j - 1].is_whitespace() {
                return Some(j);
            }
        }
        j += 1;
    }
    None
}

fn parse_link(chars: &[char], open: usize, end: usize) -> Option<(usize, usize, String)> {
    let mut depth = 0usize;
    let mut close_bracket = None;
    let mut j = open + 1;
    while j < end {
        match chars[j] {
            '[' => depth += 1,
            ']' => {
                if depth == 0 {
                    close_bracket = Some(j);
                    break;
                }
                depth -= 1;
            }
            _ => {}
        }
        j += 1;
    }
    let close_bracket = close_bracket?;
    if close_bracket == open + 1 {
        return None;
    }
    if close_bracket + 1 >= end || chars[close_bracket + 1] != '(' {
        return None;
    }
    let mut k = close_bracket + 2;
    let mut close_paren = None;
    while k < end {
        if chars[k] == ')' {
            close_paren = Some(k);
            break;
        }
        if chars[k] == '\n' {
            return None;
        }
        k += 1;
    }
    let close_paren = close_paren?;
    let href: String = chars[close_bracket + 2..close_paren].iter().collect();
    let href = href.trim();
    if !is_safe_href(href) {
        return None;
    }
    Some((close_bracket, close_paren + 1, href.to_string()))
}

/// 只允许 http / https / mailto；`javascript:` / `data:` 等一律按普通文字渲染。
fn is_safe_href(href: &str) -> bool {
    if href.is_empty() || href.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let lower = href.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
}

fn render_blocks(blocks: &[MdBlock]) -> AnyView {
    blocks.iter().map(render_block).collect_view().into_any()
}

fn render_block(block: &MdBlock) -> AnyView {
    match block {
        MdBlock::Paragraph(inlines) => view! {
            <p>{render_inlines(inlines)}</p>
        }
        .into_any(),
        MdBlock::Heading { level, inlines } => {
            let inner = render_inlines(inlines);
            match level {
                1 | 2 => view! { <h2>{inner}</h2> }.into_any(),
                3 => view! { <h3>{inner}</h3> }.into_any(),
                _ => view! { <h4>{inner}</h4> }.into_any(),
            }
        }
        MdBlock::Code { code } => view! {
            <pre><code>{code.clone()}</code></pre>
        }
        .into_any(),
        MdBlock::List { ordered, start, items } => {
            let rows = items
                .iter()
                .map(|item| view! { <li>{render_inlines(item)}</li> })
                .collect_view();
            if *ordered {
                view! { <ol start=start.to_string()>{rows}</ol> }.into_any()
            } else {
                view! { <ul>{rows}</ul> }.into_any()
            }
        }
        MdBlock::Quote(inlines) => view! {
            <blockquote>{render_inlines(inlines)}</blockquote>
        }
        .into_any(),
        MdBlock::Rule => view! { <hr/> }.into_any(),
    }
}

fn render_inlines(inlines: &[MdInline]) -> AnyView {
    inlines
        .iter()
        .map(|inline| match inline {
            MdInline::Text(text) => view! { {text.clone()} }.into_any(),
            MdInline::Bold(inner) => view! { <strong>{render_inlines(inner)}</strong> }.into_any(),
            MdInline::Italic(inner) => view! { <em>{render_inlines(inner)}</em> }.into_any(),
            MdInline::Code(code) => view! { <code>{code.clone()}</code> }.into_any(),
            MdInline::Link { text, href } => view! {
                <a href=href.clone() target="_blank" rel="noopener noreferrer">
                    {render_inlines(text)}
                </a>
            }
            .into_any(),
            MdInline::Break => view! { <br/> }.into_any(),
        })
        .collect_view()
        .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(inlines: &[MdInline]) -> String {
        inlines
            .iter()
            .map(|inline| match inline {
                MdInline::Text(t) | MdInline::Code(t) => t.clone(),
                MdInline::Bold(inner) | MdInline::Italic(inner) => text_of(inner),
                MdInline::Link { text, .. } => text_of(text),
                MdInline::Break => "\n".to_string(),
            })
            .collect()
    }

    #[test]
    fn parses_paragraph_and_inline_formatting() {
        let blocks = parse_markdown("这是**加粗**与*斜体*，还有 `code`。");
        assert_eq!(blocks.len(), 1);
        let MdBlock::Paragraph(inlines) = &blocks[0] else {
            panic!("expected paragraph");
        };
        assert!(inlines.iter().any(|i| matches!(i, MdInline::Bold(_))));
        assert!(inlines.iter().any(|i| matches!(i, MdInline::Italic(_))));
        assert!(inlines.iter().any(|i| matches!(i, MdInline::Code(_))));
        assert_eq!(text_of(inlines), "这是加粗与斜体，还有 code。");
    }

    #[test]
    fn parses_heading_quote_and_rule() {
        let blocks = parse_markdown("## 小标题\n\n> 引一句\n\n---");
        assert_eq!(blocks.len(), 3);
        assert!(matches!(blocks[0], MdBlock::Heading { level: 2, .. }));
        assert!(matches!(blocks[1], MdBlock::Quote(_)));
        assert!(matches!(blocks[2], MdBlock::Rule));
    }

    #[test]
    fn parses_ordered_and_unordered_lists() {
        let blocks = parse_markdown("- 甲\n- 乙\n\n3. 丙\n4. 丁");
        assert_eq!(blocks.len(), 2);
        match &blocks[0] {
            MdBlock::List { ordered, items, .. } => {
                assert!(!ordered);
                assert_eq!(items.len(), 2);
                assert_eq!(text_of(&items[0]), "甲");
            }
            other => panic!("expected unordered list, got {other:?}"),
        }
        match &blocks[1] {
            MdBlock::List { ordered, start, items } => {
                assert!(ordered);
                assert_eq!(*start, 3);
                assert_eq!(items.len(), 2);
            }
            other => panic!("expected ordered list, got {other:?}"),
        }
    }

    #[test]
    fn unclosed_fence_renders_as_code_while_streaming() {
        let blocks = parse_markdown("说明：\n\n```rust\nfn main() {");
        assert_eq!(blocks.len(), 2);
        assert!(matches!(&blocks[0], MdBlock::Paragraph(_)));
        match &blocks[1] {
            MdBlock::Code { code } => assert_eq!(code, "fn main() {"),
            other => panic!("expected code block, got {other:?}"),
        }
    }

    #[test]
    fn partial_inline_markdown_does_not_panic_or_drop_text() {
        let blocks = parse_markdown("正在**加粗但还没");
        let MdBlock::Paragraph(inlines) = &blocks[0] else {
            panic!("expected paragraph");
        };
        assert_eq!(text_of(inlines), "正在**加粗但还没");
    }

    #[test]
    fn safe_links_parse_and_unsafe_links_stay_text() {
        let blocks = parse_markdown("[文档](https://example.com/a?b=1) 与 [坏](javascript:alert(1))");
        let MdBlock::Paragraph(inlines) = &blocks[0] else {
            panic!("expected paragraph");
        };
        assert!(inlines
            .iter()
            .any(|i| matches!(i, MdInline::Link { href, .. } if href == "https://example.com/a?b=1")));
        assert!(!inlines.iter().any(|i| matches!(i, MdInline::Link { href, .. } if href.contains("javascript"))));
        assert_eq!(text_of(inlines), "文档 与 [坏](javascript:alert(1))");
    }

    #[test]
    fn underscore_inside_identifier_is_not_italic() {
        let blocks = parse_markdown("调用 tool_name 即可");
        let MdBlock::Paragraph(inlines) = &blocks[0] else {
            panic!("expected paragraph");
        };
        assert!(!inlines.iter().any(|i| matches!(i, MdInline::Italic(_))));
        assert_eq!(text_of(inlines), "调用 tool_name 即可");
    }

    #[test]
    fn finished_message_is_not_reparsed_when_streaming_message_updates() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let slots = RwSignal::new(Vec::<MessageSlot>::new());
        let (first_id, first) = push_message(
            slots,
            ChatMessage::user("## 已完成的消息\n\n- 不应被重新解析"),
        );
        let (second_id, second) = push_message(slots, ChatMessage::streaming_assistant());

        // 模拟组件里的每消息渲染：只有自身信号变化时才解析 Markdown。
        let first_parses = Arc::new(AtomicUsize::new(0));
        let first_counter = Arc::clone(&first_parses);
        let first_rendered = Memo::new(move |_| {
            first_counter.fetch_add(1, Ordering::SeqCst);
            first.with(|m| parse_markdown(&m.content))
        });
        let _ = first_rendered.get_untracked();
        assert_eq!(first_parses.load(Ordering::SeqCst), 1);

        let second_parses = Arc::new(AtomicUsize::new(0));
        let second_counter = Arc::clone(&second_parses);
        let second_rendered = Memo::new(move |_| {
            second_counter.fetch_add(1, Ordering::SeqCst);
            second.with(|m| parse_markdown(&m.content))
        });
        let _ = second_rendered.get_untracked();
        assert_eq!(second_parses.load(Ordering::SeqCst), 1);

        // 流式消息连续收到多个增量：只有它自己的渲染/解析被触发。
        for chunk in ["第一段", "，第二段", "，第三段"] {
            update_message(slots, &second_id, |m| m.content.push_str(chunk));
        }
        let _ = second_rendered.get_untracked();
        let _ = first_rendered.get_untracked();
        assert!(
            second_parses.load(Ordering::SeqCst) > 1,
            "streaming message should re-parse on its own updates"
        );
        assert_eq!(
            first_parses.load(Ordering::SeqCst),
            1,
            "finished message must not be re-parsed when another message updates"
        );

        // 快照里两条消息互不影响，已完成消息正文保持不变。
        let snapshot = snapshot_messages(slots);
        assert_eq!(snapshot.len(), 2);
        assert_eq!(snapshot[0].content, "## 已完成的消息\n\n- 不应被重新解析");

        // 自己的信号更新时仍会重新解析。
        update_message(slots, &first_id, |m| m.content.push('！'));
        let _ = first_rendered.get_untracked();
        assert_eq!(first_parses.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn parse_work_does_not_grow_with_history_length_during_streaming() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let slots = RwSignal::new(Vec::<MessageSlot>::new());
        let history_parses = Arc::new(AtomicUsize::new(0));
        let mut history_memos = Vec::new();
        for i in 0..200 {
            let (_, signal) = push_message(slots, ChatMessage::user(format!("历史消息 {i}")));
            let counter = Arc::clone(&history_parses);
            let memo = Memo::new(move |_| {
                counter.fetch_add(1, Ordering::SeqCst);
                signal.with(|m| parse_markdown(&m.content))
            });
            let _ = memo.get_untracked();
            history_memos.push(memo);
        }
        assert_eq!(history_parses.load(Ordering::SeqCst), 200);

        let (streaming_id, streaming_signal) =
            push_message(slots, ChatMessage::streaming_assistant());
        let streaming_parses = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&streaming_parses);
        let streaming_memo = Memo::new(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            streaming_signal.with(|m| parse_markdown(&m.content))
        });
        let _ = streaming_memo.get_untracked();

        // 200 条历史 + 100 次流式增量：只有流式消息自身被重新解析。
        for i in 0..100 {
            update_message(slots, &streaming_id, |m| {
                m.content.push_str(&format!("第 {i} 段。"));
            });
            let _ = streaming_memo.get_untracked();
        }
        for memo in &history_memos {
            let _ = memo.get_untracked();
        }

        let history_total = history_parses.load(Ordering::SeqCst);
        let streaming_total = streaming_parses.load(Ordering::SeqCst);
        eprintln!(
            "parse counts with history={} updates=100: history={} streaming={}",
            history_memos.len(),
            history_total,
            streaming_total
        );
        assert_eq!(history_total, 200, "history messages must not be re-parsed");
        assert_eq!(
            streaming_total, 101,
            "only the streaming message re-parses per update (1 initial + 100 updates)"
        );
    }

    #[test]
    fn persisted_history_strips_thinking_and_excludes_streaming() {
        let mut assistant = ChatMessage::streaming_assistant();
        assistant.id = "a1".into();
        assistant.content = "正文".into();
        assistant.thinking = "不该落盘的思考".into();
        assistant.status = ChatStatus::Done;
        assistant.agent = ChatAgentMeta {
            id: "chat".into(),
            name: "对话智能体".into(),
            short: Some("我".into()),
            color: Some("#5B7CFA".into()),
            mode: Some("write".into()),
        };
        assistant.tools = vec![ToolEvent {
            id: "t1".into(),
            name: "read_chapter".into(),
            status: ToolStatus::Success,
            result: Some("ok".into()),
            entity: Some(ToolEntity {
                kind: "chapter".into(),
                action: "propose".into(),
                name: Some("开端".into()),
            }),
        }];
        let mut user = ChatMessage::user("你好");
        user.id = "u1".into();
        let streaming = ChatMessage::streaming_assistant();

        let json = history_to_persisted_json(&[user, assistant, streaming]);
        let array = json.as_array().expect("array");
        assert_eq!(array.len(), 2);
        let raw = json.to_string();
        assert!(!raw.contains("thinking"));
        assert_eq!(array[0]["id"], "u1");
        assert_eq!(array[0]["role"], "user");
        assert_eq!(array[0]["status"], "done");
        assert_eq!(array[1]["id"], "a1");
        assert_eq!(array[1]["role"], "assistant");
        assert_eq!(array[1]["tools"][0]["status"], "success");
        assert_eq!(array[1]["tools"][0]["entity"]["type"], "chapter");
        assert_eq!(array[1]["tools"][0]["entity"]["action"], "propose");
        assert_eq!(array[1]["agent"]["name"], "对话智能体");
        assert_eq!(array[1]["agent"]["mode"], "write");

        let restored = persisted_json_to_history(&json);
        assert_eq!(restored.len(), 2);
        assert_eq!(restored[1].content, "正文");
        assert!(restored[1].thinking.is_empty());
        assert_eq!(restored[1].tools[0].status, ToolStatus::Success);
        assert_eq!(restored[1].tools[0].result.as_deref(), Some("ok"));
        assert_eq!(restored[1].agent.mode.as_deref(), Some("write"));
    }

    #[test]
    fn persisted_history_keeps_partial_streaming_reply() {
        // 生成途中关闭面板 / 刷新页面 / 点停止：已生成的部分必须保留，且按完成态读回。
        let mut partial = ChatMessage::streaming_assistant();
        partial.id = "a-partial".into();
        partial.content = "写了一半的回复".into();
        partial.tools = vec![ToolEvent {
            id: "t1".into(),
            name: "read_chapter".into(),
            status: ToolStatus::Calling,
            result: None,
            entity: None,
        }];
        let user = ChatMessage::user("你好");

        let json = history_to_persisted_json(&[user, partial]);
        let array = json.as_array().expect("array");
        assert_eq!(array.len(), 2);
        assert_eq!(array[1]["id"], "a-partial");
        assert_eq!(array[1]["status"], "done");
        assert_eq!(array[1]["content"], "写了一半的回复");

        let restored = persisted_json_to_history(&json);
        assert_eq!(restored.len(), 2);
        assert_eq!(restored[1].status, ChatStatus::Done);
        assert_eq!(restored[1].content, "写了一半的回复");
        assert_eq!(restored[1].tools.len(), 1);
    }

    #[test]
    fn persisted_history_normalizes_legacy_and_drops_bad_entries() {
        let raw = json!([
            null,
            "bad",
            {"id": "", "role": "user", "content": "缺 id"},
            {"id": "bad-role", "role": "system", "content": "非法角色"},
            {
                "id": "m2",
                "role": "assistant",
                "content": "半截回复",
                "status": "streaming",
                "thinking": "旧思考",
                "tools": [
                    {"id": "t1", "name": "list_chapters", "status": "calling"},
                    {"bad": true},
                    {"id": "t2", "name": "read_chapter", "status": "error", "result": "失败"}
                ]
            },
            {"id": "m3", "role": "user", "content": 123, "status": "weird", "error": ""},
            {
                "id": "m4",
                "role": "user",
                "content": "出错",
                "status": "error",
                "error": "生成失败",
                "agent": {"id": "custom", "name": "改写智能体", "short": "改"}
            }
        ])
        .to_string();
        let messages = parse_chat_history(&raw);
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[0].id, "m2");
        assert_eq!(messages[0].status, ChatStatus::Done);
        assert!(messages[0].thinking.is_empty());
        assert_eq!(messages[0].tools.len(), 2);
        assert_eq!(messages[0].tools[0].status, ToolStatus::Calling);
        assert_eq!(messages[0].tools[1].status, ToolStatus::Error);
        assert_eq!(messages[0].tools[1].result.as_deref(), Some("失败"));
        assert_eq!(messages[0].agent, ChatAgentMeta::default());
        assert_eq!(messages[1].id, "m3");
        assert_eq!(messages[1].content, "");
        assert_eq!(messages[1].status, ChatStatus::Done);
        assert!(messages[1].error.is_none());
        assert_eq!(messages[2].status, ChatStatus::Error);
        assert_eq!(messages[2].error.as_deref(), Some("生成失败"));
        assert_eq!(messages[2].agent.id, "custom");
        assert_eq!(messages[2].agent.name, "改写智能体");

        // 损坏数据 / 非数组 → 空，不 panic。
        assert!(parse_chat_history("{not json").is_empty());
        assert!(parse_chat_history("{\"id\":\"x\"}").is_empty());
        assert!(parse_chat_history("null").is_empty());
        assert!(parse_chat_history("[]").is_empty());
    }

    #[test]
    fn restored_history_ids_do_not_collide_with_new_messages() {
        let mut first = ChatMessage::user("旧问题");
        first.id = "m-1".to_string();
        let mut second = ChatMessage::streaming_assistant();
        second.id = "m-2".to_string();
        second.status = ChatStatus::Done;
        let slots = slots_from_history(vec![first, second]);
        assert_eq!(slots.len(), 2);

        let user = ChatMessage::user("新问题");
        let assistant = ChatMessage::streaming_assistant();
        assert_ne!(user.id, "m-1");
        assert_ne!(user.id, "m-2");
        assert_ne!(assistant.id, user.id);
        assert_ne!(assistant.id, "m-1");
        assert_ne!(assistant.id, "m-2");
    }

    #[test]
    fn restored_history_dedupes_duplicate_ids() {
        let mut a = ChatMessage::user("一");
        a.id = "m-1".to_string();
        let mut b = ChatMessage::user("二");
        b.id = "m-1".to_string();
        let mut c = ChatMessage::user("三");
        c.id = "m-2".to_string();
        let slots = slots_from_history(vec![a, b, c]);
        let ids: std::collections::HashSet<String> =
            slots.iter().map(|slot| slot.id.clone()).collect();
        assert_eq!(slots.len(), 3);
        assert_eq!(ids.len(), 3, "duplicate ids must be rewritten: {ids:?}");
    }

    #[test]
    fn persisted_history_caps_at_200_keeping_latest() {
        let messages: Vec<ChatMessage> = (0..250)
            .map(|index| {
                let mut message = ChatMessage::user(format!("消息 {index}"));
                message.id = format!("m-{index}");
                message
            })
            .collect();
        let json = history_to_persisted_json(&messages);
        let array = json.as_array().expect("array");
        assert_eq!(array.len(), MAX_PERSISTED_MESSAGES);
        assert_eq!(array[0]["content"], "消息 50");
        assert_eq!(array[199]["content"], "消息 249");

        // 流式消息不占 200 条名额，也不落盘。
        let mut with_streaming = messages.clone();
        with_streaming.push(ChatMessage::streaming_assistant());
        let json = history_to_persisted_json(&with_streaming);
        let array = json.as_array().expect("array");
        assert_eq!(array.len(), MAX_PERSISTED_MESSAGES);
        assert_eq!(array[199]["content"], "消息 249");

        // 读取超长旧数据同样只留最近 200 条。
        let oversized = serde_json::Value::Array(
            (0..250)
                .map(|index| {
                    json!({
                        "id": format!("old-{index}"),
                        "role": "user",
                        "content": format!("旧 {index}")
                    })
                })
                .collect(),
        );
        let restored = persisted_json_to_history(&oversized);
        assert_eq!(restored.len(), MAX_PERSISTED_MESSAGES);
        assert_eq!(restored[0].id, "old-50");
        assert_eq!(restored[199].id, "old-249");
    }

    #[test]
    fn chat_scope_keys_are_isolated_per_project_and_chapter() {
        assert_eq!(chat_scope_key(""), "project");
        assert_eq!(chat_scope_key("chapter-1"), "chapter-1");
        assert_eq!(
            chat_storage_key("p1", &chat_scope_key("")),
            "nm:chat:p1:project"
        );
        assert_eq!(chat_storage_key("p1", &chat_scope_key("c1")), "nm:chat:p1:c1");
        assert_ne!(chat_storage_key("p1", "c1"), chat_storage_key("p1", "c2"));
        assert_ne!(chat_storage_key("p1", "c1"), chat_storage_key("p2", "c1"));
        assert_ne!(
            chat_storage_key("p1", "c1"),
            chat_storage_key("p1", "project")
        );

        // 同一项目下不同章节的序列化数据各自独立、互不覆盖。
        let mut store: HashMap<String, String> = HashMap::new();
        let mut chapter_a = ChatMessage::user("第一章的对话");
        chapter_a.id = "a".into();
        let mut chapter_b = ChatMessage::user("第二章的对话");
        chapter_b.id = "b".into();
        store.insert(
            chat_storage_key("p1", "c1"),
            history_to_persisted_json(&[chapter_a]).to_string(),
        );
        store.insert(
            chat_storage_key("p1", "c2"),
            history_to_persisted_json(&[chapter_b]).to_string(),
        );
        let restored_a =
            parse_chat_history(store.get(&chat_storage_key("p1", "c1")).unwrap());
        let restored_b =
            parse_chat_history(store.get(&chat_storage_key("p1", "c2")).unwrap());
        assert_eq!(restored_a.len(), 1);
        assert_eq!(restored_a[0].content, "第一章的对话");
        assert_eq!(restored_b.len(), 1);
        assert_eq!(restored_b[0].content, "第二章的对话");
    }
}
