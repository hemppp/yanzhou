//! 写作统计面板（对应 React `stats/WritingDashboard.tsx`）。
//!
//! 数据源：
//! - `GET /api/stats/projects/:id/summary` —— 总字数 / 今日 / 近 7 天 / 最长连续；
//! - 章节、角色、大纲、伏笔列表 —— 用于章节排名与成就判定（失败时降级为空）。
//!
//! 图表为纯 CSS 条形图，不引入图表库。

use std::collections::HashSet;

use leptos::prelude::*;

use crate::components::{ErrorBanner, Icon, Spinner};
use crate::features::settings::storage;

use super::achievements::{
    self, AchievementDef, ALL_ACHIEVEMENTS,
};
use super::api::{
    fetch_chapters, fetch_characters, fetch_foreshadows, fetch_outline, fetch_summary,
};
use super::models::{Chapter, Character, Foreshadow, OutlineNode, StatsSummary};

/// 一次加载的全部数据；章节等辅助数据失败时降级为空，不阻塞汇总展示。
///
/// `LocalResource::get` 要求缓存值 `Clone`，因此这里整体派生。
#[derive(Clone)]
struct StatsBundle {
    summary: StatsSummary,
    chapters: Vec<Chapter>,
    characters: Vec<Character>,
    nodes: Vec<OutlineNode>,
    foreshadows: Vec<Foreshadow>,
    unlocked: HashSet<String>,
    newly_unlocked: Vec<&'static str>,
}

#[component]
pub fn StatsPanel(project_id: String) -> impl IntoView {
    let project_id = StoredValue::new(project_id);

    let data = LocalResource::new(move || {
        let pid = project_id.get_value();
        async move {
            let summary = fetch_summary(&pid).await?;
            let chapters = fetch_chapters(&pid).await.unwrap_or_default();
            let characters = fetch_characters(&pid).await.unwrap_or_default();
            let nodes = fetch_outline(&pid).await.unwrap_or_default();
            let foreshadows = fetch_foreshadows(&pid).await.unwrap_or_default();

            // 成就判定是纯本地计算；新解锁项写入 `novelmuse_achievements`。
            let newly_unlocked = achievements::check_and_unlock(
                &summary,
                &chapters,
                &characters,
                &nodes,
                &foreshadows,
            );
            let unlocked = achievements::read_unlocked()
                .into_iter()
                .map(|item| item.id)
                .collect::<HashSet<String>>();

            Ok::<_, crate::services::ApiError>(StatsBundle {
                summary,
                chapters,
                characters,
                nodes,
                foreshadows,
                unlocked,
                newly_unlocked,
            })
        }
    });

    view! {
        <div class="h-full overflow-y-auto">
            <div class="mx-auto max-w-4xl space-y-6 px-2 py-2">
                <div class="flex items-center gap-2.5">
                    <span
                        class="flex h-8 w-8 items-center justify-center rounded-lg"
                        style="background:hsl(var(--primary) / 0.1);color:hsl(var(--primary))"
                    >
                        <Icon name="bar-chart-3" size=17/>
                    </span>
                    <div>
                        <h2 class="text-xl font-semibold text-foreground" style="letter-spacing:-0.01em">
                            "写作统计"
                        </h2>
                        <p class="text-xs text-muted-foreground">"进度、趋势与成就"</p>
                    </div>
                </div>

                {move || match data.get() {
                    None => view! { <Spinner/> }.into_any(),
                    Some(Err(err)) => view! {
                        <div class="space-y-3">
                            <ErrorBanner error=err/>
                            <button
                                type="button"
                                class="nm-btn-apple nm-btn-apple-secondary px-3 py-1.5 text-sm"
                                on:click=move |_| data.refetch()
                            >
                                "重试"
                            </button>
                        </div>
                    }.into_any(),
                    Some(Ok(bundle)) => {
                        let daily_goal = storage::load_daily_goal();
                        let today = bundle.summary.today_words;
                        let progress = if daily_goal > 0 {
                            ((today as f64 / daily_goal as f64) * 100.0).min(100.0)
                        } else {
                            0.0
                        };
                        let total_words = bundle.summary.total_words;
                        let chapter_count = bundle.chapters.len() as i64;
                        let avg_per_chapter = if chapter_count > 0 {
                            (total_words as f64 / chapter_count as f64).round() as i64
                        } else {
                            0
                        };
                        let streak = achievements::consecutive_days(&bundle.chapters);
                        let writing_days = bundle
                            .chapters
                            .iter()
                            .filter(|chapter| chapter.word_count > 0)
                            .filter_map(|chapter| weekday_date(chapter.updated_at))
                            .collect::<HashSet<String>>()
                            .len() as i64;

                        let unlocked_count = bundle.unlocked.len();
                        let newly_text = if bundle.newly_unlocked.is_empty() {
                            String::new()
                        } else {
                            format!(
                                "🏆 新解锁成就：{}",
                                bundle
                                    .newly_unlocked
                                    .iter()
                                    .map(|id| title_of(id))
                                    .collect::<Vec<_>>()
                                    .join("、")
                            )
                        };

                        view! {
                            <div class="grid grid-cols-2 gap-3 md:grid-cols-4">
                                <MetricCard
                                    label="今日字数".to_string()
                                    value=format_number(today)
                                    sub=format!("目标 {} · {}%", format_number(daily_goal), progress.round() as i64)
                                    show_progress=true
                                    progress=progress
                                />
                                <MetricCard
                                    label="总字数".to_string()
                                    value=format_number(total_words)
                                    sub=format!("{} 章 · 平均 {} 字/章", chapter_count, format_number(avg_per_chapter))
                                    show_progress=false
                                    progress=0.0
                                />
                                <MetricCard
                                    label="写作天数".to_string()
                                    value=format_number(writing_days)
                                    sub="有正文的章节覆盖的日期数".to_string()
                                    show_progress=false
                                    progress=0.0
                                />
                                <MetricCard
                                    label="连续写作".to_string()
                                    value=format_number(streak)
                                    sub=format!("历史最长 {} 天", bundle.summary.max_streak)
                                    show_progress=false
                                    progress=0.0
                                />
                            </div>

                            <Show when={let text = newly_text.clone(); move || !text.is_empty()}>
                                <div class="rounded-xl border border-amber-300/50 bg-amber-500/10 px-4 py-3 text-sm text-amber-700">
                                    {newly_text.clone()}
                                </div>
                            </Show>

                            <section class="rounded-xl border border-border/50 p-6">
                                <h3 class="nm-section-title" style="margin-bottom:var(--space-4)">
                                    "本周写作趋势"
                                </h3>
                                <WeeklyChart days=bundle.summary.last7_days.clone()/>
                            </section>

                            <section class="rounded-xl border border-border/40 bg-foreground/[0.03] p-6">
                                <h3 class="nm-section-title" style="margin-bottom:var(--space-4)">
                                    "章节字数排名"
                                </h3>
                                <ChapterRanking chapters=bundle.chapters.clone()/>
                            </section>

                            <section class="rounded-xl border border-border/50 p-6">
                                <h3 class="nm-section-title flex items-center gap-2" style="margin-bottom:var(--space-4)">
                                    "成就徽章"
                                    <span class="ml-auto text-xs font-normal text-muted-foreground">
                                        {format!("{}/{}", unlocked_count, ALL_ACHIEVEMENTS.len())}
                                    </span>
                                </h3>
                                <div class="grid grid-cols-4 gap-1 sm:grid-cols-6">
                                    {ALL_ACHIEVEMENTS.iter().map(|def| {
                                        let unlocked = bundle.unlocked.contains(def.id);
                                        view! { <AchievementBadge def=*def unlocked=unlocked/> }
                                    }).collect_view()}
                                </div>
                            </section>
                        }.into_any()
                    }
                }}
            </div>
        </div>
    }
}

/// 指标卡。
#[component]
fn MetricCard(
    label: String,
    value: String,
    sub: String,
    show_progress: bool,
    progress: f64,
) -> impl IntoView {
    view! {
        <div class="dashboard-card rounded-xl p-4 transition-shadow hover:shadow-sm" style="background:hsl(var(--foreground)/0.03);border:1px solid hsl(var(--border)/0.4)">
            <div class="mb-2 text-xs text-muted-foreground" style="letter-spacing:0.03em">{label}</div>
            <div class="text-2xl font-semibold tabular-nums text-foreground" style="letter-spacing:-0.02em">
                {value}
            </div>
            {show_progress.then(|| view! {
                <div class="mt-2.5 h-1 w-full overflow-hidden rounded-full" style="background:rgba(15,15,15,0.06)">
                    <div class="h-full rounded-full" style=format!("width:{:.0}%;background:hsl(var(--primary))", progress)></div>
                </div>
            })}
            <div class="mt-1.5 text-xs text-muted-foreground">{sub}</div>
        </div>
    }
}

/// 近 7 天条形图。数据从旧到新，高度按当周最大值归一。
#[component]
fn WeeklyChart(days: Vec<super::models::DayWords>) -> impl IntoView {
    if days.iter().all(|day| day.words <= 0) {
        return view! {
            <div class="flex h-36 flex-col items-center justify-center gap-1.5 rounded-lg border border-dashed border-border/70 text-center">
                <p class="text-sm text-muted-foreground">"还没有写作记录"</p>
                <p class="text-xs text-muted-foreground/80">
                    "写下第一章后，这里会显示最近 7 天的每日字数趋势。"
                </p>
            </div>
        }
        .into_any();
    }
    let max = days.iter().map(|day| day.words).max().unwrap_or(0).max(1);
    view! {
        <div class="flex h-36 items-end gap-2">
            {days.into_iter().map(|day| {
                let ratio = day.words as f64 / max as f64;
                let height = if day.words > 0 { (ratio * 100.0).max(12.0) } else { 3.0 };
                let bar_style = format!(
                    "height:{:.0}%;min-height:3px;background:{};opacity:{:.1}",
                    height,
                    if day.words > 0 { "hsl(var(--primary))" } else { "rgba(15,15,15,0.06)" },
                    if day.words > 0 { 0.8 } else { 0.4 },
                );
                view! {
                    <div class="flex flex-1 flex-col items-center gap-1.5">
                        <div class="text-xs font-medium text-muted-foreground">
                            {if day.words > 0 { format_number(day.words) } else { String::new() }}
                        </div>
                        <div class="w-full rounded-t" style=bar_style></div>
                        <div class="text-xs text-muted-foreground">{weekday_label(&day.date)}</div>
                    </div>
                }
            }).collect_view()}
        </div>
    }
    .into_any()
}

/// 章节字数 Top5。
#[component]
fn ChapterRanking(chapters: Vec<Chapter>) -> impl IntoView {
    if chapters.is_empty() {
        return view! {
            <p class="py-4 text-center text-sm text-muted-foreground">"暂无章节数据"</p>
        }
        .into_any();
    }
    let mut sorted = chapters;
    sorted.sort_by(|a, b| b.word_count.cmp(&a.word_count));
    sorted.truncate(5);
    view! {
        <div class="space-y-2">
            {sorted.into_iter().enumerate().map(|(index, chapter)| {
                let badge_style = if index == 0 {
                    "background:hsl(var(--primary));color:hsl(var(--primary-foreground))"
                } else {
                    "background:rgba(15,15,15,0.06);color:hsl(var(--muted-foreground))"
                };
                let title = if chapter.title.is_empty() { "未命名章节".to_string() } else { chapter.title };
                view! {
                    <div class="flex items-center gap-3 rounded-2xl px-3 py-2" style="background:hsl(var(--card))">
                        <span class="flex h-5 w-5 items-center justify-center rounded-full text-xs font-semibold" style=badge_style>
                            {index + 1}
                        </span>
                        <span class="flex-1 truncate text-sm text-foreground">{title}</span>
                        <span class="font-mono text-sm text-muted-foreground">{format_number(chapter.word_count)}</span>
                    </div>
                }
            }).collect_view()}
        </div>
    }
    .into_any()
}

/// 单枚成就徽章：未解锁置灰。
#[component]
fn AchievementBadge(def: AchievementDef, unlocked: bool) -> impl IntoView {
    let class = if unlocked {
        "flex flex-col items-center gap-1 rounded-2xl p-2 transition-all opacity-100"
    } else {
        "flex flex-col items-center gap-1 rounded-2xl p-2 transition-all opacity-30 grayscale"
    };
    view! {
        <div class=class title=format!("{}：{}", def.title, def.description)>
            <div class=format!("flex h-10 w-10 items-center justify-center rounded-full text-lg {}", def.bg_class)>
                {def.icon}
            </div>
            <span class="text-center text-xs font-medium leading-tight">{def.title}</span>
        </div>
    }
}

fn title_of(id: &str) -> String {
    ALL_ACHIEVEMENTS
        .iter()
        .find(|def| def.id == id)
        .map(|def| def.title.to_string())
        .unwrap_or_else(|| id.to_string())
}

/// 毫秒时间戳 → `YYYY-MM-DD`（UTC，与 React 版 `toISOString().split('T')[0]` 一致）。
fn weekday_date(ms: i64) -> Option<String> {
    if ms <= 0 {
        return None;
    }
    let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(ms as f64));
    let iso: String = date.to_iso_string().into();
    Some(iso.split('T').next().unwrap_or_default().to_string())
}

/// `YYYY-MM-DD` → 中文星期（「日」「一」…）。
fn weekday_label(date: &str) -> String {
    let mut parts = date.split('-');
    let (Some(year), Some(month), Some(day)) = (parts.next(), parts.next(), parts.next()) else {
        return String::new();
    };
    let (Ok(year), Ok(month), Ok(day)) = (
        year.parse::<u32>(),
        month.parse::<i32>(),
        day.parse::<i32>(),
    ) else {
        return String::new();
    };
    let value = js_sys::Date::new_with_year_month_day(year, month - 1, day);
    let labels = ["日", "一", "二", "三", "四", "五", "六"];
    labels
        .get(value.get_day() as usize)
        .map(|label| label.to_string())
        .unwrap_or_default()
}

/// 千分位数字。
pub fn format_number(value: i64) -> String {
    let negative = value < 0;
    let digits = value.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if negative {
        format!("-{out}")
    } else {
        out
    }
}
