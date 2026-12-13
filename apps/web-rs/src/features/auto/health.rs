//! 章节体检面板（对应 React `health/ChapterHealthPanel.tsx`）。
//!
//! 数据源：`GET /plugins/autowrite/chapters/health`（`X-Project-Id` 头）。
//! ★ 判据全部来自服务端（篇幅带 / 对话阈值 / 重复判定），本文件**不定义任何阈值** ——
//!   前端另写一套会造出「界面说合格、流水线却打回」的第二套真相。
//!
//! 无 sidecar（503）时明确提示「AI 写作服务未启动」。

use leptos::prelude::*;

use crate::components::{EmptyState, Spinner};

use super::api::{fetch_health, HealthReport, HealthRow};
use super::ui::{error_view, fmt_num, fmt_pct, fmt_pct_int, primary_issue, PanelHeader};

#[component]
pub fn ChapterHealthPanel(project_id: String) -> impl IntoView {
    let pid = StoredValue::new(project_id);
    let tick = RwSignal::new(0u32);

    let report = LocalResource::new(move || {
        let _ = tick.get();
        let pid = pid.get_value();
        async move { fetch_health(&pid).await }
    });

    let loading = Signal::derive(move || report.get().is_none());

    view! {
        <div class="flex h-full min-h-0 flex-col bg-background text-foreground">
            <PanelHeader
                title="章节体检"
                hint="篇幅 / 对话占比 / 重复：与流水线同一把尺子（判据在服务端）"
                loading=loading
                tick=tick
            />
            <div class="min-h-0 flex-1 overflow-y-auto p-4">
                {move || match report.get() {
                    None => view! { <Spinner/> }.into_any(),
                    Some(Err(err)) => error_view(err),
                    Some(Ok(report)) if report.chapters.is_empty() => view! {
                        <EmptyState
                            title="这本书还没有章节".to_string()
                            hint="去「流水线」跑到试写或长跑，写出来的章会自动出现在这里。".to_string()
                        />
                    }.into_any(),
                    Some(Ok(report)) => render_report(report),
                }}
            </div>
        </div>
    }
}

fn render_report(report: HealthReport) -> AnyView {
    let total = report.chapters.len();
    let flagged = report.chapters.iter().filter(|row| row.flagged).count();
    let ok = total - flagged;
    let headline = if total == 0 {
        "还没有章节".to_string()
    } else if flagged == 0 {
        "全书都能定稿了".to_string()
    } else if ok == 0 {
        "还没有一章能定稿".to_string()
    } else {
        format!("{flagged} 章还不能定稿")
    };

    let band = report.band;
    let floor_pct = fmt_pct_int(report.dialogue.floor);
    let summary = report.summary;
    let rows = report.chapters;

    view! {
        <div class="mx-auto max-w-4xl space-y-5">
            <header class="flex flex-wrap items-start gap-3">
                <div class="min-w-0 flex-1">
                    <div class="text-[11px] uppercase tracking-[0.14em] text-muted-foreground">
                        "章节体检"
                    </div>
                    <h1 class="mt-1 text-2xl font-semibold tracking-tight">{headline}</h1>
                    <p class="mt-2 text-sm leading-relaxed text-muted-foreground">
                        {format!(
                            "{ok} / {total} 章可定稿；篇幅带 {}–{} 字（目标 {}），对话占比下限 {}。",
                            fmt_num(band.min),
                            fmt_num(band.max),
                            fmt_num(band.target),
                            floor_pct,
                        )}
                    </p>
                </div>
            </header>

            <div class="grid grid-cols-2 gap-3 md:grid-cols-4">
                <Stat label="可定稿" value=format!("{ok}") suffix=format!("/ {total} 章") />
                <Stat label="平均篇幅" value=fmt_num(summary.avg_chars) suffix="字 / 章".to_string() />
                <Stat
                    label="篇幅要改"
                    value=format!("{}", summary.out_of_band)
                    suffix="章".to_string()
                />
                <Stat
                    label="对话要改"
                    value=format!(
                        "{}",
                        summary.dialogue_low + summary.dialogue_high + summary.dialogue_fragmented
                    )
                    suffix="章".to_string()
                />
            </div>

            <section class="overflow-hidden rounded-xl border border-border/50">
                <div class="grid grid-cols-[56px_1fr_88px_84px_84px_88px] gap-2 border-b border-border/60 bg-muted/40 px-3 py-2 text-[10.5px] font-medium uppercase tracking-wide text-muted-foreground">
                    <span>"章"</span>
                    <span>"标题"</span>
                    <span class="text-right">"字数"</span>
                    <span class="text-right">"对话占比"</span>
                    <span class="text-right">"重复"</span>
                    <span class="text-right">"结论"</span>
                </div>
                {rows.into_iter().map(render_row).collect_view()}
            </section>

            <p class="text-[11px] leading-relaxed text-muted-foreground/85">
                "判据与流水线同源：篇幅带、对话阈值、重复阈值全部取自服务端现役常量，前端不另写。"
                "所以「这里说合格」与「流水线放行」不会打架 —— 它们读的是同一个数。"
            </p>
        </div>
    }
    .into_any()
}

#[component]
fn Stat(#[prop(into)] label: String, #[prop(into)] value: String, #[prop(into)] suffix: String) -> impl IntoView {
    view! {
        <div class="flex min-w-0 flex-col gap-1 rounded-xl border border-border/50 bg-card px-3.5 py-3">
            <span class="text-[10.5px] uppercase tracking-[0.1em] text-muted-foreground">{label}</span>
            <span class="flex items-baseline gap-1.5">
                <b class="text-2xl font-semibold tabular-nums text-foreground">{value}</b>
                <span class="whitespace-nowrap text-[11px] text-muted-foreground">{suffix}</span>
            </span>
        </div>
    }
}

fn render_row(row: HealthRow) -> AnyView {
    let (issue, hard) = primary_issue(&row);
    let title = if row.title.is_empty() {
        "（无标题）".to_string()
    } else {
        row.title.clone()
    };
    let title_for_attr = title.clone();
    let dup = row.intra_dup + row.cross_dup;
    // 严重度走结构而非颜色（水墨灰阶里色相不可辨）：硬门实心、软门描边、合格纯文字。
    let conclusion_class = if hard {
        "justify-self-end rounded bg-foreground px-1.5 py-0.5 text-[10px] text-background"
    } else if row.flagged {
        "justify-self-end rounded border border-foreground/40 px-1.5 py-0.5 text-[10px] text-foreground"
    } else {
        "justify-self-end text-[10px] text-muted-foreground"
    };
    let row_class = if row.flagged {
        "grid grid-cols-[56px_1fr_88px_84px_84px_88px] items-center gap-2 border-b border-border/40 px-3 py-1.5 text-xs bg-destructive/[0.03]"
    } else {
        "grid grid-cols-[56px_1fr_88px_84px_84px_88px] items-center gap-2 border-b border-border/40 px-3 py-1.5 text-xs"
    };

    view! {
        <div class=row_class>
            <span class="tabular-nums text-muted-foreground">{format!("第 {}", row.order)}</span>
            <span class="truncate text-foreground" title=title_for_attr>{title}</span>
            <span class="text-right tabular-nums text-foreground/90">{fmt_num(row.chars)}</span>
            <span class="text-right tabular-nums text-foreground/90">{fmt_pct(row.dialogue_ratio)}</span>
            <span class="text-right tabular-nums text-muted-foreground">
                {if dup > 0 { dup.to_string() } else { "—".to_string() }}
            </span>
            <span class=conclusion_class>{issue}</span>
        </div>
    }
    .into_any()
}
