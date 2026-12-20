//! AI 对话面板（对应 React 版 `workbench/web/ai/AiChatPanel.tsx` 的核心交互）。
//!
//! 协议：`POST /api/ai/chat-stream`（SSE），请求体沿用 `ChatRequest` 的
//! `conversationHistory` / `userMessage` / `projectId` 字段。
//!
//! 流式增量直接写信号；停止 = 从 thread_local 注册表取出句柄并 abort。
//! 句柄不能放信号/`Rc`：Leptos 的视图闭包要求 `Send + Sync`，而 `SseHandle`
//! 持有 JS 对象。与编辑器引擎同一套做法（thread_local + u64 令牌）。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use leptos::prelude::*;
use serde_json::json;
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::spawn_local;

use crate::components::Icon;
use crate::services::{post_sse, SseHandle};

use super::models::{tool_label, ChatMessage, ChatRole, ChatStatus};
use super::sse::parse_frame;

thread_local! {
    /// 待发送的重写请求（项目页「重写」按钮写入，面板挂载/已挂载时消费）。
    static REWRITE_QUEUE: RefCell<Vec<String>> = RefCell::new(Vec::new());
    /// 已挂载面板的 rewrite 监听器（cleanup 时按 id 注销并释放）。
    static REWRITE_LISTENERS: RefCell<std::collections::HashMap<u64, wasm_bindgen::closure::Closure<dyn FnMut()>>> =
        RefCell::new(std::collections::HashMap::new());
    static REWRITE_NEXT: Cell<u64> = const { Cell::new(1) };
    static HANDLES: RefCell<HashMap<u64, SseHandle>> = RefCell::new(HashMap::new());
    static NEXT_TOKEN: Cell<u64> = const { Cell::new(1) };
}

fn abort_token(token: u64) {
    if let Some(handle) = HANDLES.with(|map| map.borrow_mut().remove(&token)) {
        handle.abort();
    }
}

fn insert_handle(handle: SseHandle) -> u64 {
    NEXT_TOKEN.with(|cell| {
        let token = cell.get();
        cell.set(token.wrapping_add(1));
        HANDLES.with(|map| map.borrow_mut().insert(token, handle));
        token
    })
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

#[component]
pub fn AiChatPanel(#[prop(optional)] project_id: Option<String>) -> impl IntoView {
    let messages = RwSignal::new(Vec::<ChatMessage>::new());
    let (input, set_input) = signal(String::new());
    let streaming = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    // 章节修改提案：收到 propose_chapter_edit 的 tool_result 时弹窗。
    let proposal = RwSignal::new(None::<super::proposal::ChapterProposal>);
    let active = StoredValue::new(None::<u64>);
    // 扫榜拆书：选一本参考书 → 以官方文案发起拆书（与 React 版同口径）。
    let picker_open = RwSignal::new(false);
    // 技能（润色 / 改文 / 审阅等）：挂载时拉取一次列表；激活后随请求带
    // skillId + extraContext（与 React 版手写台 AI 对话同口径）。
    let skills = RwSignal::new(Vec::<super::skills::SkillMeta>::new());
    let active_skill = RwSignal::new(None::<super::skills::SkillMeta>);
    let skill_picker_open = RwSignal::new(false);
    spawn_local(async move {
        let list = super::skills::fetch_skills().await;
        if !list.is_empty() {
            skills.set(list);
        }
    });
    let project_id_for_dialog = StoredValue::new(project_id.clone().unwrap_or_default());
    let references = LocalResource::new(move || async move {
        let pid = crate::services::current_project_id_snapshot();
        match pid {
            Some(pid) if !pid.is_empty() => {
                crate::features::writing::api::list_references(&pid).await
            }
            _ => Ok(Vec::new()),
        }
    });

    // 真正发起流式请求（已通过预检）。
    let start_stream = move |text: String, extra_context: String| {
        let payload_history: Vec<serde_json::Value> = messages
            .get_untracked()
            .iter()
            .filter(|m| m.status == ChatStatus::Done && !m.content.is_empty())
            .map(|m| json!({ "role": m.role.as_str(), "content": m.content }))
            .collect();

        let assistant = ChatMessage::streaming_assistant();
        let assistant_id = assistant.id.clone();
        messages.update(|list| list.push(assistant));
        streaming.set(true);

        let mut body = json!({
            "conversationHistory": payload_history,
            "userMessage": text,
            "projectId": project_id.clone(),
            "enableTools": true,
        });
        if let Some(skill) = active_skill.get_untracked() {
            if let Some(map) = body.as_object_mut() {
                map.insert("skillId".into(), json!(skill.id));
                if !extra_context.is_empty() {
                    map.insert("extraContext".into(), json!(extra_context));
                }
            }
        }

        let frame_id = assistant_id.clone();
        let end_id = assistant_id.clone();
        let handle = post_sse(
            "/ai/chat-stream",
            JsValue::from_str(&body.to_string()),
            move |frame| {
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
                let assistant_id = frame_id.clone();
                messages.update(|list| {
                    if let Some(message) = list.iter_mut().find(|m| m.id == assistant_id) {
                        message.apply_event(&data);
                        if is_error && message.error.is_none() {
                            message.status = ChatStatus::Error;
                            message.error =
                                Some(frame.error_message().unwrap_or("生成失败，请重试").to_string());
                        }
                    }
                });
                if is_done || is_error {
                    streaming.set(false);
                    if let Some(token) = active.get_value() {
                        abort_token(token);
                        active.set_value(None);
                    }
                }
            },
            move |err| {
                let assistant_id = end_id.clone();
                if let Some(message) = err {
                    // 「停止」/错误帧后主动 abort 会让读取循环报 aborted —— 这不是新错误，
                    // 否则界面上会在真正的失败原因后面再挂一条 "signal is aborted"。
                    if message.to_lowercase().contains("abort") {
                        streaming.set(false);
                        active.set_value(None);
                        return;
                    }
                    error.set(Some(message.clone()));
                    messages.update(|list| {
                        if let Some(item) = list.iter_mut().find(|m| m.id == assistant_id) {
                            if item.status == ChatStatus::Streaming {
                                item.status = ChatStatus::Error;
                                item.error = Some(message.clone());
                            }
                        }
                    });
                } else {
                    messages.update(|list| {
                        if let Some(item) = list.iter_mut().find(|m| m.id == assistant_id) {
                            if item.status == ChatStatus::Streaming {
                                item.status = ChatStatus::Done;
                            }
                        }
                    });
                    // 完成提示音：只在正常结束时响（停止 / 失败不响）。
                    crate::features::appearance::play_done_sound();
                }
                streaming.set(false);
                active.set_value(None);
            },
        );
        let token = insert_handle(handle);
        active.set_value(Some(token));
    };
    let start_stream = StoredValue::new(start_stream);

    // 发送入口：先做 AI 配置预检，再进入流式。
    let send_impl = move || {
        if streaming.get_untracked() {
            return;
        }
        let text = input.get_untracked().trim().to_string();
        if text.is_empty() {
            return;
        }
        set_input.set(String::new());
        error.set(None);

        // 用户消息先入列（即使预检失败也要留下痕迹）。
        let user_msg = ChatMessage::user(text.clone());
        let user_id = user_msg.id.clone();
        messages.update(|list| list.push(user_msg));
        streaming.set(true);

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
            if let Some(message) = precheck_error {
                streaming.set(false);
                // 只挂在用户消息下，不再额外弹顶部错误条（同一句话出现两次很吵）。
                messages.update(|list| {
                    if let Some(item) = list.iter_mut().find(|m| m.id == user_id) {
                        item.status = ChatStatus::Error;
                        item.error = Some(message.to_string());
                    }
                });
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
            start_stream.with_value(|f| f(text, extra_context));
        });
    };

    // view! 里的多个事件闭包会各自 move 捕获，故包装成可复制的 handle。
    let send = StoredValue::new(send_impl);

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
        streaming.set(false);
    };

    // 工具开关（与 React 版一致，默认开）：关闭后只凭对话历史作答。
    let enable_tools = RwSignal::new(true);

    view! {
        <div class="flex h-full min-h-0 flex-col">
            // 标题条：33px，与 React 版 `AiChatPanel` 同规格
            <div class="flex h-[33px] shrink-0 items-center justify-between px-3">
                <span class="flex items-center gap-1.5 text-xs font-semibold text-tone">
                    <Icon name="sparkles" size=12 class="text-tone-3"/>
                    "AI 对话"
                </span>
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
                        on:click=move |_| enable_tools.update(|v| *v = !*v)
                    >
                        <Icon name="wrench" size=11/>
                        {move || if enable_tools.get() { "工具" } else { "工具关" }}
                    </button>
                    <span class="text-xs text-tone-3" title="当前智能体：对话智能体（chat）">
                        {move || messages.get().last().map(|m| m.agent.name.clone()).unwrap_or_else(|| "对话智能体".into())}
                    </span>
                    <Show when=move || !messages.get().is_empty()>
                        <button
                            type="button"
                            class="rounded-chip p-0.5 text-tone-3 hover:text-tone"
                            title="清空对话"
                            aria-label="清空对话"
                            on:click=move |_| messages.set(Vec::new())
                        >
                            <Icon name="trash-2" size=12/>
                        </button>
                    </Show>
                </span>
            </div>

            <div class="min-h-0 flex-1 space-y-3 overflow-y-auto px-3 py-3" role="log" aria-live="polite" aria-label="对话消息">
                {move || {
                    let list = messages.get();
                    if list.is_empty() {
                        const SUGGESTIONS: [(&str, &str); 3] = [
                            (
                                "续写本章",
                                "请续写本章接下来的内容，保持文风、人物语气与情节连贯，直接给出续写正文。",
                            ),
                            (
                                "检查设定冲突",
                                "检查本章内容与现有角色、地点、物品设定是否有冲突，逐条列出。",
                            ),
                            (
                                "总结人物出场",
                                "总结本章出场的人物、各自做了什么，以及彼此关系的变化。",
                            ),
                        ];
                        return view! {
                            <div class="flex flex-col items-center gap-3 px-4 py-8 text-center">
                                <span class="flex size-9 items-center justify-center rounded-full border border-border bg-muted/50 text-tone-3">
                                    <Icon name="sparkles" size=16/>
                                </span>
                                <div>
                                    <p class="text-xs font-medium text-tone">"开始与 AI 讨论这一章"</p>
                                    <p class="mt-1 text-xs leading-[1.7] text-tone-3">
                                        "续写、润色、查设定冲突，或直接提问。AI 只能提交修改提案，写入正文需你确认。"
                                    </p>
                                </div>
                                <div class="flex flex-wrap justify-center gap-1.5">
                                    {SUGGESTIONS
                                        .iter()
                                        .map(|(label, prompt)| {
                                            let prompt = *prompt;
                                            view! {
                                                <button
                                                    type="button"
                                                    class="rounded-full border border-border bg-paper px-2.5 py-1 text-xs text-tone-3 transition-colors hover:border-primary/40 hover:bg-primary/10 hover:text-tone"
                                                    on:click=move |_| {
                                                        if streaming.get_untracked() {
                                                            return;
                                                        }
                                                        set_input.set(prompt.to_string());
                                                        send.with_value(|f| f());
                                                    }
                                                >
                                                    {*label}
                                                </button>
                                            }
                                        })
                                        .collect_view()}
                                </div>
                            </div>
                        }
                        .into_any();
                    }
                    list.into_iter().map(render_message).collect_view().into_any()
                }}
            </div>

            <Show when=move || error.get().is_some()>
                <div class="mx-3 mb-2 rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive">
                    {move || error.get().unwrap_or_default()}
                </div>
            </Show>

            // 输入区：与 React 版 AiChatPanel 同构的「圆角卡片」——
            // 卡片内 = textarea + 工具行（拆书 / 圆形发送），卡片外下方是快捷键提示条。
            <div class="shrink-0 border-t px-2.5 pb-2.5 pt-2">
                <div class="w-full rounded-window border border-paper-line bg-paper shadow-card">
                    <div class="px-2.5 pt-2.5">
                        <textarea
                            class="mc-scroll block w-full resize-none bg-transparent text-xs leading-[1.55] text-tone outline-none"
                            rows="1"
                            style="max-height:120px"
                            placeholder="问点什么..."
                            prop:value=move || input.get()
                            on:input=move |ev| set_input.set(event_target_value(&ev))
                            on:keydown=move |ev: web_sys::KeyboardEvent| {
                                if ev.key() == "Enter" && !ev.shift_key() {
                                    ev.prevent_default();
                                    send.with_value(|f| f());
                                }
                            }
                        ></textarea>
                    </div>
                    <div class="flex items-end gap-1.5 px-1.5 pb-1.5 pt-1">
                        <div class="flex min-w-0 flex-1 flex-wrap items-center gap-1">
                            <button
                                type="button"
                                class="flex items-center gap-1 rounded-chip px-1 py-0.5 text-xs text-muted-foreground transition-colors disabled:pointer-events-none disabled:opacity-40"
                                title="扫榜拆书：从扫榜收藏的书里选一本，AI 就地拆书，报告自动存入参考书"
                                aria-label="扫榜拆书：选择收藏的书"
                                on:click=move |_| picker_open.set(true)
                            >
                                <Icon name="book-marked" size=11/>
                                "拆书"
                            </button>
                            <button
                                type="button"
                                class="flex items-center gap-1 rounded-chip px-1 py-0.5 text-xs text-muted-foreground transition-colors hover:text-tone"
                                title="选择技能：润色 / 改文 / 审阅等（激活后本轮对话叠加专家提示词与相关资料）"
                                aria-label="选择技能"
                                on:click=move |_| skill_picker_open.set(true)
                            >
                                <Icon name="wand-2" size=11/>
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
                                        <Icon name="sparkles" size=10/>
                                        <span class="truncate">{name}</span>
                                        <button
                                            type="button"
                                            class="ml-0.5 shrink-0 opacity-70 hover:opacity-100"
                                            aria-label="取消技能"
                                            title="取消技能"
                                            on:click=move |_| active_skill.set(None)
                                        >
                                            <Icon name="x" size=10/>
                                        </button>
                                    </span>
                                }
                            })}
                        </div>
                        <Show when=move || streaming.get()>
                            <button
                                type="button"
                                class="flex size-7 shrink-0 items-center justify-center rounded-full border border-border text-xs"
                                title="停止生成"
                                aria-label="停止生成"
                                on:click=move |_| stop()
                            >
                                "■"
                            </button>
                        </Show>
                        <button
                            type="button"
                            class="flex size-7 shrink-0 items-center justify-center rounded-full bg-primary text-primary-foreground transition-transform active:scale-95 disabled:opacity-40"
                            title="发送"
                            aria-label="发送"
                            disabled=move || streaming.get() || input.get().trim().is_empty()
                            on:click=move |_| send.with_value(|f| f())
                        >
                            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                <path d="M12 19V5"></path>
                                <path d="m5 12 7-7 7 7"></path>
                            </svg>
                        </button>
                    </div>
                    <div class="border-t border-paper-line px-3 py-1.5 text-xs text-tone-3">
                        <span class="flex items-center justify-between">
                            <span>"Enter 发送 · Shift+Enter 换行"</span>
                            <span class="mc-num"></span>
                        </span>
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
                                class="rounded-chip p-0.5 text-tone-3 hover:text-tone"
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
                                                                <Icon name="sparkles" size=11/>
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
                                        "参考书是空的。先去「扫榜」面板收藏几本，或上传 .txt。"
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
                                                        picker_open.set(false);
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

fn render_message(message: ChatMessage) -> AnyView {
    let is_user = message.role == ChatRole::User;
    let role_label = if is_user {
        "我".to_string()
    } else {
        message
            .agent
            .short
            .clone()
            .unwrap_or_else(|| message.agent.name.clone())
    };
    let status_hint = match message.status {
        ChatStatus::Streaming => "生成中…",
        ChatStatus::Error => "失败",
        ChatStatus::Done => "",
    };
    let content = message.content.clone();
    let thinking = message.thinking.clone();
    let error = message.error.clone();
    let tools: Vec<(String, String)> = message
        .tools
        .iter()
        .map(|tool| (tool_label(&tool.name), format!("{:?}", tool.status)))
        .collect();

    let thinking_view = thinking.clone();
    let tools_view = StoredValue::new(tools);
    let error_view = error.clone();

    view! {
        <div class=if is_user { "flex justify-end" } else { "flex justify-start" }>
            <div class=if is_user {
                "max-w-[85%] rounded-lg bg-primary px-3 py-2 text-sm text-primary-foreground"
            } else {
                "max-w-[85%] rounded-lg border border-border bg-card px-3 py-2 text-sm"
            }>
                <div class="mb-1 text-xs opacity-70">{role_label} " " {status_hint}</div>
                <Show when=move || !thinking_view.is_empty()>
                    <details class="mb-1 text-xs opacity-70">
                        <summary>"思考过程"</summary>
                        <div class="whitespace-pre-wrap">{thinking.clone()}</div>
                    </details>
                </Show>
                <Show when=move || !tools_view.get_value().is_empty()>
                    <div class="mb-1 flex flex-wrap gap-1">
                        {tools_view
                            .get_value()
                            .into_iter()
                            .map(|(label, status)| {
                                view! {
                                    <span class="rounded bg-muted px-1.5 py-0.5 text-xs text-muted-foreground">
                                        {label} " · " {status}
                                    </span>
                                }
                            })
                            .collect_view()}
                    </div>
                </Show>
                <div class="whitespace-pre-wrap break-words">{content.clone()}</div>
                <Show when=move || error_view.is_some()>
                    <div class="mt-1 text-xs text-destructive">
                        {error.clone().unwrap_or_default()}
                    </div>
                </Show>
            </div>
        </div>
    }
    .into_any()
}
