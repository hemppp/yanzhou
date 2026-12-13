//! 记忆审计面板（对应 React `memory/MemoryGraphPanel.tsx` 的文本版）。
//!
//! 数据源：`GET /plugins/autowrite/memory`（审计流水 / 事实冲突 / 各角色私记）。
//! 设计见 `docs/architecture/multi-agent-memory-architecture.md`：
//! **可信的隔离需要看得见** —— 谁在什么用途下读了全局记忆、被拒了什么、
//! 哪条事实冲突还没裁，都要能直接读出来。
//!
//! 冲突条目可现场裁决：采用新值 / 保留旧值 / 丢弃（可带备注）。
//! 裁决走 `POST /plugins/autowrite/memory/conflicts/resolve`；成功或失败都会
//! 弹 toast，成功后回读列表（`tick` 递增触发资源重取）。

use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::components::{push_toast, EmptyState, Spinner, ToastKind};

use super::api::{fetch_memory, resolve_conflict, MemoryAuditRow, MemoryConflict, MemoryView};
use super::ui::{
    agent_label, audit_action_label, audit_reason_label, error_view, fmt_time, PanelHeader,
};

#[component]
pub fn MemoryPanel(project_id: String) -> impl IntoView {
    let pid = StoredValue::new(project_id);
    let tick = RwSignal::new(0u32);

    let memory = LocalResource::new(move || {
        let _ = tick.get();
        let pid = pid.get_value();
        async move { fetch_memory(&pid).await }
    });

    let loading = Signal::derive(move || memory.get().is_none());
    // 裁决成功 → 递增 tick，回读服务端真相（列表里的冲突会消失）。
    let on_resolved = Callback::new(move |_: ()| tick.update(|n| *n += 1));

    view! {
        <div class="flex h-full min-h-0 flex-col bg-background text-foreground">
            <PanelHeader
                title="记忆审计"
                hint="谁在什么用途下读了全局记忆 · 谁的私记最多 · 哪条事实冲突还没裁"
                loading=loading
                tick=tick
            />
            <div class="min-h-0 flex-1 overflow-y-auto p-4">
                {move || match memory.get() {
                    None => view! { <Spinner/> }.into_any(),
                    Some(Err(err)) => error_view(err),
                    Some(Ok(view)) if !view.available => view! {
                        <EmptyState
                            title="项目库还没建".to_string()
                            hint="先跑一次讨论或立设定，智能体的读写与私记就会出现在这里。".to_string()
                        />
                    }.into_any(),
                    Some(Ok(view)) => render_view(pid.get_value(), view, on_resolved),
                }}
            </div>
        </div>
    }
}

fn render_view(project_id: String, view: MemoryView, on_resolved: Callback<()>) -> AnyView {
    let denied = view.audit.iter().filter(|row| !row.allow).count();
    let audit_len = view.audit.len();
    let conflicts = view.conflicts;
    let agents = view.agents;
    let audit = view.audit;

    view! {
        <div class="mx-auto max-w-3xl space-y-5">
            <div class="flex flex-wrap items-baseline gap-3">
                <h2 class="text-lg font-semibold tracking-tight">"记忆审计"</h2>
                <span class="text-xs text-muted-foreground">
                    {format!("近 {audit_len} 条审计")}
                </span>
                {if denied > 0 {
                    view! {
                        <span class="text-xs text-destructive">{format!("其中被拒 {denied} 条")}</span>
                    }.into_any()
                } else {
                    view! {}.into_any()
                }}
                <span class="text-xs text-muted-foreground">
                    {format!("{} 个智能体有私记", agents.len())}
                </span>
            </div>

            {if conflicts.is_empty() {
                view! {}.into_any()
            } else {
                view! {
                    <section class="space-y-2">
                        <h3 class="text-xs font-semibold uppercase tracking-wide text-destructive">
                            {format!("事实冲突 {} 条（同批次同槽位两个值，等人裁）", conflicts.len())}
                        </h3>
                        {conflicts
                            .into_iter()
                            .map(|conflict| {
                                view! {
                                    <ConflictCard
                                        project_id=project_id.clone()
                                        conflict=conflict
                                        on_resolved=on_resolved
                                    />
                                }
                            })
                            .collect_view()}
                    </section>
                }.into_any()
            }}

            {if agents.is_empty() {
                view! {}.into_any()
            } else {
                view! {
                    <section>
                        <h3 class="mb-2 text-xs font-semibold uppercase tracking-wide text-muted-foreground">
                            "各智能体私记"
                        </h3>
                        <div class="grid gap-2 sm:grid-cols-2">
                            {agents
                                .into_iter()
                                .map(|agent| {
                                    let name = agent_label(&agent.agent_id);
                                    let detail = format!(
                                        "经历 {} · 引用 {}",
                                        agent.said, agent.fact_ref
                                    );
                                    let wheel = if agent.wheel.is_empty() {
                                        "暂无水车".to_string()
                                    } else {
                                        format!(
                                            "记得第 {} 章",
                                            agent
                                                .wheel
                                                .iter()
                                                .map(|n| n.to_string())
                                                .collect::<Vec<_>>()
                                                .join("、")
                                        )
                                    };
                                    view! {
                                        <div class="rounded-lg border border-border/50 px-3 py-2">
                                            <div class="text-xs font-medium text-foreground">{name}</div>
                                            <div class="mt-0.5 text-[11px] text-muted-foreground">{detail}</div>
                                            <div class="text-[11px] text-muted-foreground/80">{wheel}</div>
                                        </div>
                                    }
                                })
                                .collect_view()}
                        </div>
                    </section>
                }.into_any()
            }}

            <section>
                <h3 class="mb-2 text-xs font-semibold uppercase tracking-wide text-muted-foreground">
                    "审计流水"
                </h3>
                {if audit.is_empty() {
                    view! {
                        <div class="text-xs text-muted-foreground">"还没有审计记录 —— 跑一段讨论或流水线就会出现。"</div>
                    }.into_any()
                } else {
                    view! {
                        <div class="space-y-1">
                            {audit.into_iter().map(render_audit_row).collect_view()}
                        </div>
                    }.into_any()
                }}
            </section>
        </div>
    }
    .into_any()
}

/// 一条待裁的事实冲突：展示两个值 + 备注 + 三个裁决按钮。
#[component]
fn ConflictCard(
    project_id: String,
    conflict: MemoryConflict,
    on_resolved: Callback<()>,
) -> impl IntoView {
    let pid = StoredValue::new(project_id);
    let id = StoredValue::new(conflict.id.clone());
    let slot = conflict.slot.clone();
    let existing = conflict.existing.unwrap_or_else(|| "—".to_string());
    let incoming = conflict.incoming.unwrap_or_else(|| "—".to_string());
    let source = conflict.source.unwrap_or_default();
    let note = RwSignal::new(String::new());
    let busy = RwSignal::new(false);

    let submit = StoredValue::new(move |decision: &'static str| {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        let pid = pid.get_value();
        let id = id.get_value();
        let note_text = note.get_untracked();
        spawn_local(async move {
            match resolve_conflict(&pid, &id, decision, &note_text).await {
                Ok(result) => {
                    let message = match decision {
                        "accept" => "已采用新值",
                        "drop" => "已丢弃该冲突",
                        _ => "已保留旧值",
                    };
                    push_toast(ToastKind::Success, message);
                    if !result.hint.is_empty() {
                        push_toast(ToastKind::Info, result.hint);
                    }
                    note.set(String::new());
                }
                Err(err) => {
                    push_toast(
                        ToastKind::Error,
                        format!("裁决失败 — {}：{}", err.code, err.message),
                    );
                }
            }
            // 成功失败都回读一次：服务端可能已写入裁决（超时 / 断线时尤其需要）。
            on_resolved.run(());
            busy.set(false);
        });
    });

    view! {
        <div class="rounded-lg border border-destructive/40 bg-destructive/[0.04] px-3 py-2">
            <div class="text-xs font-medium text-foreground">{slot}</div>
            <div class="mt-1 text-xs text-muted-foreground">
                <span>"已在库："</span>
                <span class="text-foreground">{existing}</span>
                <span class="mx-1.5">"✗"</span>
                <span>"本批："</span>
                <span class="text-foreground">{incoming}</span>
                {if source.is_empty() {
                    view! {}.into_any()
                } else {
                    view! { <span class="ml-1.5 opacity-70">{format!("（{source}）")}</span> }.into_any()
                }}
            </div>
            <textarea
                class="mt-2 h-12 w-full resize-none rounded-md border border-input bg-background px-2 py-1 text-xs outline-none focus:ring-2 focus:ring-ring"
                placeholder="裁决备注（可留空）"
                prop:value=move || note.get()
                on:input=move |ev| note.set(event_target_value(&ev))
            ></textarea>
            <div class="mt-2 flex flex-wrap items-center gap-2">
                <button
                    type="button"
                    class="rounded-full bg-primary px-3 py-1 text-xs text-primary-foreground disabled:opacity-40"
                    disabled=move || busy.get()
                    title="以本批新值为准（需重跑该章沉淀才会真正入库）"
                    on:click=move |_| submit.with_value(|f| f("accept"))
                >
                    "采用新值"
                </button>
                <button
                    type="button"
                    class="rounded-full border border-border px-3 py-1 text-xs text-foreground disabled:opacity-40"
                    disabled=move || busy.get()
                    title="以库中既有值为准，无需重跑"
                    on:click=move |_| submit.with_value(|f| f("keep"))
                >
                    "保留旧值"
                </button>
                <button
                    type="button"
                    class="rounded-full border border-destructive/40 px-3 py-1 text-xs text-destructive disabled:opacity-40"
                    disabled=move || busy.get()
                    title="两边都不算：删掉这条事实（需重跑该章沉淀才会真正改库）"
                    on:click=move |_| submit.with_value(|f| f("drop"))
                >
                    "丢弃"
                </button>
                <Show when=move || busy.get()>
                    <span class="text-[11px] text-muted-foreground">"提交中…"</span>
                </Show>
            </div>
        </div>
    }
}

fn render_audit_row(row: MemoryAuditRow) -> AnyView {
    let action = audit_action_label(&row.action);
    let agent = agent_label(&row.agent_id);
    let reason = row
        .reason
        .as_deref()
        .map(audit_reason_label)
        .unwrap_or_default();
    let detail = row.detail.unwrap_or_default();
    let time = fmt_time(row.at);
    let time_for_attr = time.clone();
    let allow = row.allow;
    let tone = if allow {
        "text-muted-foreground"
    } else {
        "text-destructive"
    };
    view! {
        <div class="flex items-start gap-2 border-b border-dashed border-border/50 py-1 text-[11px]">
            <span class="w-28 shrink-0 truncate text-muted-foreground/80" title=time_for_attr>{time}</span>
            <span class=format!("w-12 shrink-0 {tone}")>{action}</span>
            <span class="w-20 shrink-0 truncate text-foreground" title=agent.to_string()>{agent}</span>
            <span class="min-w-0 flex-1 text-muted-foreground">
                {reason} {if detail.is_empty() {
                    view! {}.into_any()
                } else {
                    view! { <span>{format!(" · {detail}")}</span> }.into_any()
                }}
            </span>
        </div>
    }
    .into_any()
}
