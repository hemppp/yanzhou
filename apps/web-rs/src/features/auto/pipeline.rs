//! 流水线面板（对应 React `pipeline/PipelinePanel.tsx` 的写操作版）。
//!
//! 数据源与动作：
//! - `GET  /plugins/autowrite/pipeline`          只读状态（各阶段 / 台账）
//! - `POST /plugins/autowrite/pipeline/start`    启动 / 续跑
//! - `POST /plugins/autowrite/pipeline/advance`  跑一个阶段（SSE，可停止）
//! - `POST /plugins/autowrite/pipeline/decision` 闸门三态：批准 / 打回（必填批注）/ 放弃
//!
//! SSE 期间把每个事件（事件名 + 人读文本）追加到日志区；停止 = abort 句柄。
//! 每次写操作（成功或失败）都弹 toast，并无条件回读一次服务端状态 ——
//! 批准在服务端是同步落库（可能超过客户端超时），只把本地状态当真相会留下
//! 「服务端已前进、界面没动」的鬼状态。
//!
//! 无 sidecar（503）时只读区显示「AI 写作服务未启动」；写操作的错误
//! 按后端 `code` 原样展示（NO_BRIEF / NOT_STARTED / CONFLICT / NOTE_REQUIRED /
//! NOT_IMPLEMENTED …）。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::components::{push_toast, Spinner, ToastKind};

use super::api::{
    advance_pipeline, decision, fetch_pipeline, stage_label, start_pipeline, stats_summary,
    DecisionEntry, PipelineEventLine, PipelineEventTone, PipelineStatus, PipelineView, TrackEntry,
};
use super::sse::PluginSseHandle;
use super::ui::{
    decision_action_label, error_view, fmt_time, stage_status_class, stage_status_label,
    PanelHeader,
};

thread_local! {
    static HANDLES: RefCell<HashMap<u64, PluginSseHandle>> = RefCell::new(HashMap::new());
    static NEXT_TOKEN: Cell<u64> = const { Cell::new(1) };
}

fn insert_handle(handle: PluginSseHandle) -> u64 {
    NEXT_TOKEN.with(|cell| {
        let token = cell.get();
        cell.set(token.wrapping_add(1));
        HANDLES.with(|map| map.borrow_mut().insert(token, handle));
        token
    })
}

fn abort_token(token: u64) {
    if let Some(handle) = HANDLES.with(|map| map.borrow_mut().remove(&token)) {
        handle.abort();
    }
}

/// 面板写操作的共享句柄（全是 `Copy`，可安全塞进多个视图闭包）。
#[derive(Clone, Copy)]
struct PipelineActions {
    busy: RwSignal<bool>,
    running: RwSignal<Option<String>>,
    note: RwSignal<String>,
    log: RwSignal<Vec<PipelineEventLine>>,
    inline_error: RwSignal<Option<String>>,
    start: Callback<(), ()>,
    run_stage: Callback<String, ()>,
    decide: Callback<(String, String), ()>,
    stop: Callback<(), ()>,
}

#[component]
pub fn PipelinePanel(project_id: String) -> impl IntoView {
    let pid = StoredValue::new(project_id);
    let tick = RwSignal::new(0u32);

    let status = LocalResource::new(move || {
        let _ = tick.get();
        let pid = pid.get_value();
        async move { fetch_pipeline(&pid).await }
    });

    let loading = Signal::derive(move || status.get().is_none());

    let busy = RwSignal::new(false);
    let running = RwSignal::new(None::<String>);
    let note = RwSignal::new(String::new());
    let log = RwSignal::new(Vec::<PipelineEventLine>::new());
    let inline_error = RwSignal::new(None::<String>);
    // 本轮 SSE 是否由用户主动停止（abort 会以读流错误收尾，别当失败报）。
    let stopped = RwSignal::new(false);
    let had_error = RwSignal::new(false);
    let awaiting = RwSignal::new(false);
    let active = StoredValue::new(None::<u64>);
    // 每次运行 / 主动停止都递增；旧流的 on_end 晚到时据此丢弃，避免清掉新一轮的状态。
    let run_gen = RwSignal::new(0u64);

    // ---- 启动 / 续跑 ----
    let on_start = Callback::new(move |_: ()| {
        if busy.get_untracked() || running.get_untracked().is_some() {
            return;
        }
        busy.set(true);
        inline_error.set(None);
        let pid = pid.get_value();
        let note_text = note.get_untracked();
        spawn_local(async move {
            match start_pipeline(&pid, &note_text).await {
                Ok(result) => {
                    push_toast(ToastKind::Success, "流水线已启动");
                    if result.baseline_mismatch {
                        push_toast(
                            ToastKind::Info,
                            "开书设定有变：已定稿阶段已标记为过期，建议从最早那段重跑",
                        );
                    }
                }
                Err(err) => {
                    let text = format!("{}：{}", err.code, err.message);
                    inline_error.set(Some(text.clone()));
                    push_toast(ToastKind::Error, format!("启动失败 — {text}"));
                }
            }
            busy.set(false);
            // 成功失败都回读：服务端可能已经前进 / 已写入基线。
            tick.update(|n| *n += 1);
        });
    });

    // ---- 闸门决策 ----
    let on_decide = Callback::new(move |(stage, action): (String, String)| {
        if busy.get_untracked() {
            return;
        }
        let note_text = note.get_untracked();
        // 打回必须写批注：没批注的重跑等于原样再来一遍。
        if action == "revise" && note_text.trim().is_empty() {
            push_toast(
                ToastKind::Error,
                "打回必须写批注：告诉智能体哪里不对，否则重跑只是原样再来一遍",
            );
            return;
        }
        busy.set(true);
        inline_error.set(None);
        let pid = pid.get_value();
        spawn_local(async move {
            match decision(&pid, &stage, &action, &note_text).await {
                Ok(result) => {
                    note.set(String::new());
                    match action.as_str() {
                        "approve" => {
                            push_toast(ToastKind::Success, stats_summary(result.stats.as_ref()));
                            if let Some(stats) = result.stats.as_ref() {
                                for hint in &stats.notes {
                                    push_toast(ToastKind::Info, hint.clone());
                                }
                            }
                        }
                        "reject" => {
                            let message = if result.invalidated.is_empty() {
                                "已放弃本段".to_string()
                            } else {
                                format!("已放弃本段，作废 {} 段产出", result.invalidated.len())
                            };
                            push_toast(ToastKind::Info, message);
                        }
                        _ => {
                            push_toast(ToastKind::Info, "已打回，本段会带着你的批注重跑");
                            if result.hit_revision_limit {
                                push_toast(
                                    ToastKind::Error,
                                    format!(
                                        "这一段已经打回 {} 次了 —— 要么按现在这版批准，要么从更早的阶段重开",
                                        result.revision_limit
                                    ),
                                );
                            }
                        }
                    }
                }
                Err(err) => {
                    let text = format!("{}：{}", err.code, err.message);
                    inline_error.set(Some(text.clone()));
                    push_toast(ToastKind::Error, format!("决策失败 — {text}"));
                }
            }
            busy.set(false);
            tick.update(|n| *n += 1);
        });
    });

    // ---- 跑一个阶段（SSE）----
    let on_run = Callback::new(move |stage: String| {
        if busy.get_untracked() || running.get_untracked().is_some() {
            return;
        }
        let pid = pid.get_value();
        let generation = run_gen.get_untracked().wrapping_add(1);
        run_gen.set(generation);
        stopped.set(false);
        had_error.set(false);
        awaiting.set(false);
        inline_error.set(None);
        log.set(Vec::new());
        running.set(Some(stage.clone()));

        let handle = advance_pipeline(
            &pid,
            &stage,
            None,
            move |line| {
                if line.kind == "error" || line.kind == "stage_failed" {
                    had_error.set(true);
                    inline_error.set(Some(format!("{}：{}", line.kind, line.text)));
                    push_toast(ToastKind::Error, line.text.clone());
                }
                if line.kind == "awaiting_user" {
                    awaiting.set(true);
                }
                log.update(|lines| {
                    // 长跑可能刷几百条；保留尾部，避免内存无界增长。
                    if lines.len() >= 300 {
                        lines.remove(0);
                    }
                    lines.push(line);
                });
            },
            move |error| {
                // 用户已停止并开了新一轮：旧流的收尾不得改写新状态。
                if run_gen.get_untracked() != generation {
                    return;
                }
                // 流已结束：把句柄从注册表摘掉（abort 对已结束的流无害）。
                if let Some(token) = active.get_value() {
                    abort_token(token);
                    active.set_value(None);
                }
                running.set(None);
                if let Some(err) = error {
                    if !stopped.get_untracked() {
                        let text = format!("{}：{}", err.code, err.message);
                        inline_error.set(Some(text.clone()));
                        push_toast(ToastKind::Error, format!("本段运行失败 — {text}"));
                    }
                } else if !stopped.get_untracked() && !had_error.get_untracked() {
                    if awaiting.get_untracked() {
                        push_toast(ToastKind::Success, "本段已跑完，等待你的确认");
                    } else {
                        push_toast(ToastKind::Success, "本段运行结束");
                    }
                }
                tick.update(|n| *n += 1);
            },
        );

        let token = insert_handle(handle);
        active.set_value(Some(token));
    });

    let on_stop = Callback::new(move |_: ()| {
        let Some(token) = active.get_value() else {
            return;
        };
        run_gen.update(|n| *n = n.wrapping_add(1));
        stopped.set(true);
        abort_token(token);
        active.set_value(None);
        running.set(None);
        push_toast(ToastKind::Info, "已停止本段运行");
        // 服务端可能已经写了一半，回读一次真实状态。
        tick.update(|n| *n += 1);
    });

    let actions = PipelineActions {
        busy,
        running,
        note,
        log,
        inline_error,
        start: on_start,
        run_stage: on_run,
        decide: on_decide,
        stop: on_stop,
    };

    view! {
        <div class="flex h-full min-h-0 flex-col bg-background text-foreground">
            <PanelHeader
                title="流水线"
                hint="立设定 → 偏离核查 → 试写 → 长跑：各阶段状态、运行与闸门决策"
                loading=loading
                tick=tick
            />
            <div class="min-h-0 flex-1 overflow-y-auto p-4">
                <Show when=move || inline_error.get().is_some()>
                    <div class="mx-auto mb-3 flex max-w-3xl items-start gap-2 rounded-lg border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive">
                        <span class="min-w-0 flex-1 whitespace-pre-wrap break-words">
                            {move || inline_error.get().unwrap_or_default()}
                        </span>
                        <button
                            type="button"
                            class="shrink-0 px-1 opacity-70 hover:opacity-100"
                            aria-label="关闭错误提示"
                            on:click=move |_| actions.inline_error.set(None)
                        >
                            "✕"
                        </button>
                    </div>
                </Show>

                <Show when=move || running.get().is_some() || !log.get().is_empty()>
                    <div class="mx-auto mb-4 max-w-3xl overflow-hidden rounded-xl border border-border/60 bg-muted/20">
                        <div class="flex items-center gap-2 border-b border-border/50 px-3 py-1.5">
                            <span class="text-xs font-medium text-foreground">
                                {move || match running.get() {
                                    Some(key) => format!("正在运行「{}」", stage_label(&key)),
                                    None => "本段运行日志".to_string(),
                                }}
                            </span>
                            <Show when=move || running.get().is_some()>
                                <button
                                    type="button"
                                    class="ml-auto rounded border border-border px-2 py-0.5 text-[11px] text-foreground hover:bg-muted"
                                    on:click=move |_| actions.stop.run(())
                                >
                                    "停止"
                                </button>
                            </Show>
                            <Show when=move || running.get().is_none()>
                                <button
                                    type="button"
                                    class="ml-auto rounded px-2 py-0.5 text-[11px] text-muted-foreground hover:bg-muted"
                                    on:click=move |_| actions.log.set(Vec::new())
                                >
                                    "清空"
                                </button>
                            </Show>
                        </div>
                        <div class="max-h-56 space-y-1 overflow-y-auto px-3 py-2 font-mono text-[11px] leading-relaxed">
                            {move || log.get().into_iter().map(render_event_line).collect_view()}
                        </div>
                    </div>
                </Show>

                {move || match status.get() {
                    None => view! { <Spinner/> }.into_any(),
                    Some(Err(err)) => error_view(err),
                    Some(Ok(PipelineStatus { started: false, has_brief, .. })) => {
                        render_not_started(has_brief, actions)
                    }
                    Some(Ok(PipelineStatus { view: Some(view), .. })) => render_view(view, actions),
                    Some(Ok(_)) => view! { <Spinner/> }.into_any(),
                }}
            </div>
        </div>
    }
}

/// 未启动：作者可补一句交代后启动流水线。
fn render_not_started(has_brief: bool, actions: PipelineActions) -> AnyView {
    view! {
        <div class="mx-auto max-w-3xl space-y-4">
            {if has_brief {
                view! {
                    <p class="text-sm leading-relaxed text-muted-foreground">
                        "从开书设定出发，依次立起：角色与节奏 → 世界观与势力 → 剧情总纲。每段都会停下等你确认，确认后才落库、才进下一段。"
                    </p>
                }
                .into_any()
            } else {
                view! {
                    <div class="rounded-lg border border-amber-300/60 bg-amber-500/10 px-3 py-2 text-xs leading-relaxed text-amber-700">
                        "这本书还没有开书设定（书名 / 开局 / 世界观 / 笔风 / 主角 / 女主 / 流派）。"
                        "请先在「编辑书籍」里补全 —— 流水线的起点就是它；现在启动会收到 NO_BRIEF。"
                    </div>
                }
                .into_any()
            }}
            <textarea
                class="h-16 w-full resize-none rounded-lg border border-input bg-background px-3 py-2 text-sm outline-none focus:ring-2 focus:ring-ring"
                placeholder="有什么要额外交代的？（可留空）例如：不要太慢热；女主别写成工具人"
                prop:value=move || actions.note.get()
                on:input=move |ev| actions.note.set(event_target_value(&ev))
            ></textarea>
            <button
                type="button"
                class="inline-flex items-center gap-1 rounded-full bg-primary px-4 py-1.5 text-sm text-primary-foreground disabled:opacity-40"
                disabled=move || actions.busy.get()
                on:click=move |_| actions.start.run(())
            >
                {move || if actions.busy.get() { "启动中…" } else { "启动流水线" }}
            </button>
        </div>
    }
    .into_any()
}

fn render_event_line(line: PipelineEventLine) -> AnyView {
    let PipelineEventLine { kind, text, tone } = line;
    let kind_attr = kind.clone();
    let (badge, tone_class) = match tone {
        PipelineEventTone::Info => ("bg-muted text-muted-foreground", "text-muted-foreground"),
        PipelineEventTone::Ok => ("bg-emerald-500/10 text-emerald-700", "text-foreground/90"),
        PipelineEventTone::Warn => ("bg-destructive/10 text-destructive", "text-destructive"),
    };
    view! {
        <div class="flex items-start gap-2">
            <span
                class=format!("w-32 shrink-0 truncate rounded px-1 py-0.5 text-[10px] {badge}")
                title=kind_attr
            >
                {kind}
            </span>
            <span class=format!("min-w-0 flex-1 whitespace-pre-wrap break-words {tone_class}")>
                {text}
            </span>
        </div>
    }
    .into_any()
}

fn render_view(view: PipelineView, actions: PipelineActions) -> AnyView {
    let PipelineView {
        stage: current_stage,
        stage_label: current_stage_label,
        stale_stages: stale,
        stages,
        decisions,
        tracks,
        last_delivered,
        ..
    } = view;

    let total = stages.len();
    let approved = stages.iter().filter(|s| s.status == "approved").count();
    let current_index = stages
        .iter()
        .position(|s| s.key == current_stage)
        .unwrap_or(0);
    let current_label = if current_stage_label.is_empty() {
        current_stage.clone()
    } else {
        current_stage_label
    };

    view! {
        <div class="mx-auto max-w-3xl space-y-5">
            <div class="flex flex-wrap items-baseline gap-3">
                <h2 class="text-lg font-semibold tracking-tight">"设定流水线"</h2>
                <span class="text-xs text-muted-foreground">
                    {format!("{approved} / {total} 段已定稿")}
                </span>
                <span class="text-xs text-muted-foreground">
                    {format!("当前停在「{current_label}」")}
                </span>
                <span class="text-xs text-muted-foreground">
                    {format!("已交付 {last_delivered} 章")}
                </span>
            </div>

            {if stale.is_empty() {
                view! {}.into_any()
            } else {
                view! {
                    <div class="rounded-lg border border-amber-300/60 bg-amber-500/10 px-3 py-2 text-xs text-amber-700">
                        {format!(
                            "开书设定改过：{} 段已定稿产出可能过期（建议从最早那段重跑）。",
                            stale.len()
                        )}
                    </div>
                }
                .into_any()
            }}

            <section class="space-y-2">
                {stages
                    .into_iter()
                    .enumerate()
                    .map(|(index, stage)| {
                        let is_current = stage.key == current_stage;
                        let is_stale = stale.iter().any(|key| key == &stage.key);
                        let status = stage.status.clone();
                        let key = stage.key.clone();
                        let label = if stage.label.is_empty() {
                            stage.key.clone()
                        } else {
                            stage.label.clone()
                        };
                        let badge_class = stage_status_class(&status);
                        let status_text = stage_status_label(&status);
                        let artifact = stage.artifact.clone();
                        let error = stage.error.clone();
                        let revision = stage.revision;
                        let gated = stage.gated;
                        let implemented = stage.implemented;
                        // 与后端 `canRun` 同口径：不能跳过当前段；running / awaiting_user 不可重跑。
                        let runnable = implemented
                            && index <= current_index
                            && status != "running"
                            && status != "awaiting_user";

                        let run_key = key.clone();
                        let run_label_key = key.clone();
                        let run_hint = label.clone();
                        let approve_key = key.clone();
                        let revise_key = key.clone();
                        let reject_key = key.clone();

                        view! {
                            <div class=move || {
                                if is_current {
                                    "rounded-xl border border-primary/40 bg-primary/[0.04] px-4 py-3"
                                } else {
                                    "rounded-xl border border-border/50 px-4 py-3"
                                }
                            }>
                                <div class="flex flex-wrap items-center gap-2">
                                    <span class="text-sm font-medium text-foreground">{label}</span>
                                    <span class=format!("rounded px-1.5 py-0.5 text-[10px] {badge_class}")>
                                        {status_text}
                                    </span>
                                    {if gated {
                                        view! { <span class="text-[10px] text-muted-foreground">"◈ 闸门"</span> }.into_any()
                                    } else {
                                        view! {}.into_any()
                                    }}
                                    {if !implemented {
                                        view! { <span class="text-[10px] text-muted-foreground">"未实现"</span> }.into_any()
                                    } else {
                                        view! {}.into_any()
                                    }}
                                    {if revision > 0 {
                                        view! {
                                            <span class="text-[10px] text-muted-foreground">
                                                {format!("已打回 {revision} 次")}
                                            </span>
                                        }.into_any()
                                    } else {
                                        view! {}.into_any()
                                    }}
                                    {if is_stale {
                                        view! { <span class="ml-auto text-[10px] text-amber-700">"过期"</span> }.into_any()
                                    } else {
                                        view! {}.into_any()
                                    }}
                                </div>
                                {match error {
                                    Some(text) => view! {
                                        <div class="mt-2 text-xs text-destructive">{text}</div>
                                    }.into_any(),
                                    None => view! {}.into_any(),
                                }}
                                {match artifact {
                                    Some(text) if !text.trim().is_empty() => view! {
                                        <details class="mt-2">
                                            <summary class="cursor-pointer text-[11px] text-muted-foreground">
                                                {format!("本段产出（{} 字）", text.chars().count())}
                                            </summary>
                                            <pre class="mt-1 max-h-64 overflow-y-auto whitespace-pre-wrap break-words rounded-lg bg-muted/40 px-3 py-2 text-xs leading-relaxed text-foreground/90">
                                                {text}
                                            </pre>
                                        </details>
                                    }.into_any(),
                                    _ => view! {}.into_any(),
                                }}

                                {if gated && is_current {
                                    // 闸门三态：批准 / 打回（必填批注）/ 放弃。
                                    view! {
                                        <div class="mt-3 space-y-2 rounded-lg border border-primary/25 bg-background/60 px-3 py-2">
                                            <div class="text-[11px] text-muted-foreground">
                                                "这一段写完了，等你确认。批注可填可不填；打回必须写清楚哪里不对。"
                                            </div>
                                            <textarea
                                                class="h-16 w-full resize-none rounded-md border border-input bg-background px-2 py-1.5 text-xs outline-none focus:ring-2 focus:ring-ring"
                                                placeholder="打回必填：告诉智能体哪里不对（批准 / 放弃可不填）"
                                                prop:value=move || actions.note.get()
                                                on:input=move |ev| actions.note.set(event_target_value(&ev))
                                            ></textarea>
                                            <div class="flex flex-wrap items-center gap-2">
                                                <button
                                                    type="button"
                                                    class="rounded-full bg-primary px-3 py-1 text-xs text-primary-foreground disabled:opacity-40"
                                                    disabled=move || actions.busy.get()
                                                    title="批准并落库，进入下一段"
                                                    on:click=move |_| actions.decide.run((approve_key.clone(), "approve".to_string()))
                                                >
                                                    "批准"
                                                </button>
                                                <button
                                                    type="button"
                                                    class="rounded-full border border-primary/40 px-3 py-1 text-xs text-primary disabled:opacity-40"
                                                    disabled=move || actions.busy.get() || actions.note.get().trim().is_empty()
                                                    title="带着批注重跑本段"
                                                    on:click=move |_| actions.decide.run((revise_key.clone(), "revise".to_string()))
                                                >
                                                    "打回"
                                                </button>
                                                <button
                                                    type="button"
                                                    class="rounded-full border border-destructive/40 px-3 py-1 text-xs text-destructive disabled:opacity-40"
                                                    disabled=move || actions.busy.get()
                                                    title="方向就错了：退回上一段重立（本段与更晚的产出作废）"
                                                    on:click=move |_| actions.decide.run((reject_key.clone(), "reject".to_string()))
                                                >
                                                    "放弃"
                                                </button>
                                                {if revision > 0 {
                                                    view! {
                                                        <span class="text-[11px] text-muted-foreground">
                                                            {format!("已打回 {revision} 次")}
                                                        </span>
                                                    }.into_any()
                                                } else {
                                                    view! {}.into_any()
                                                }}
                                            </div>
                                        </div>
                                    }.into_any()
                                } else if runnable {
                                    view! {
                                        <div class="mt-3 flex flex-wrap items-center gap-2">
                                            <button
                                                type="button"
                                                class="inline-flex items-center gap-1 rounded-full bg-primary px-3 py-1 text-xs text-primary-foreground disabled:opacity-40"
                                                disabled=move || actions.busy.get() || actions.running.get().is_some()
                                                on:click=move |_| actions.run_stage.run(run_key.clone())
                                            >
                                                {move || if actions.running.get().as_deref() == Some(run_label_key.as_str()) {
                                                    "运行中…"
                                                } else {
                                                    "运行本段"
                                                }}
                                            </button>
                                            <span class="text-[11px] text-muted-foreground">
                                                {format!("跑「{run_hint}」")}
                                            </span>
                                        </div>
                                    }.into_any()
                                } else {
                                    view! {}.into_any()
                                }}
                            </div>
                        }
                    })
                    .collect_view()}
            </section>

            {render_decisions(decisions)}
            {render_tracks(tracks)}
        </div>
    }
    .into_any()
}

fn render_decisions(decisions: Vec<DecisionEntry>) -> AnyView {
    if decisions.is_empty() {
        return view! {}.into_any();
    }
    view! {
        <section>
            <h3 class="mb-2 text-xs font-semibold uppercase tracking-wide text-muted-foreground">
                "最近决策"
            </h3>
            <div class="space-y-1">
                {decisions
                    .into_iter()
                    .take(12)
                    .map(|entry| {
                        let action = decision_action_label(&entry.action);
                        let stage = entry.stage.clone();
                        let time = fmt_time(entry.at);
                        let note = entry.note.clone().unwrap_or_default();
                        let note_for_attr = note.clone();
                        view! {
                            <div class="flex items-baseline gap-2 text-xs">
                                <span class="shrink-0 font-medium text-foreground">{action}</span>
                                <span class="shrink-0 text-muted-foreground">{stage}</span>
                                <span class="shrink-0 text-muted-foreground/70">{time}</span>
                                <span class="min-w-0 truncate text-muted-foreground" title=note_for_attr>
                                    {note}
                                </span>
                            </div>
                        }
                    })
                    .collect_view()}
            </div>
        </section>
    }
    .into_any()
}

fn render_tracks(tracks: Vec<TrackEntry>) -> AnyView {
    if tracks.is_empty() {
        return view! {}.into_any();
    }
    view! {
        <section>
            <h3 class="mb-2 text-xs font-semibold uppercase tracking-wide text-muted-foreground">
                "轨迹确认"
            </h3>
            <div class="space-y-1">
                {tracks
                    .into_iter()
                    .take(8)
                    .map(|track| {
                        let label = match track.verdict.as_str() {
                            "on_track" => "在轨",
                            "minor_drift" => "小幅偏离",
                            "major_drift" => "明显跑偏",
                            _ => "确认",
                        };
                        let range = format!("第 {}–{} 章", track.from, track.to);
                        let time = fmt_time(track.at);
                        let note = track.note.clone();
                        let note_for_attr = note.clone();
                        view! {
                            <div class="flex items-baseline gap-2 text-xs">
                                <span class="shrink-0 font-medium text-foreground">{label}</span>
                                <span class="shrink-0 text-muted-foreground">{range}</span>
                                <span class="shrink-0 text-muted-foreground/70">{time}</span>
                                <span class="min-w-0 truncate text-muted-foreground" title=note_for_attr>
                                    {note}
                                </span>
                            </div>
                        }
                    })
                    .collect_view()}
            </div>
        </section>
    }
    .into_any()
}
