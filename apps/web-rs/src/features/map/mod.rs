//! 世界地图（对应 React 版自绘 `knowledge/StoryMap.tsx`）。
//!
//! 数据：`GET /locations/projects/:id` 的 `latitude` / `longitude`
//! （后端 `assign-coords` 已按章节共现自动分配）。渲染用 SVG 等距投影 +
//! 标签，支持缩放与点击选中；不做底图瓦片（与旧版一致，是抽象地图）。

use leptos::prelude::*;
use serde::Deserialize;

use crate::components::{EmptyState, ErrorBanner, Spinner};
use crate::services::{api_get, set_current_project_id, ApiError};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Location {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    latitude: Option<f64>,
    #[serde(default)]
    longitude: Option<f64>,
    #[serde(default)]
    color: Option<String>,
}

const WIDTH: f64 = 900.0;
const HEIGHT: f64 = 560.0;
const PADDING: f64 = 60.0;

async fn load(project_id: &str) -> Result<Vec<Location>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_get(&format!("/locations/projects/{project_id}")).await
}

#[component]
pub fn StoryMapPanel(project_id: String) -> impl IntoView {
    let project_id = StoredValue::new(project_id);
    let locations = LocalResource::new(move || {
        let pid = project_id.get_value();
        async move { load(&pid).await }
    });
    let selected = RwSignal::new(None::<String>);
    let zoom = RwSignal::new(1.0f64);

    view! {
        <div class="space-y-3">
            <div class="flex items-center gap-3">
                <h2 class="text-base font-semibold">"世界地图"</h2>
                <span class="text-xs text-muted-foreground">
                    {move || match locations.get() {
                        Some(Ok(list)) => {
                            let mapped = list.iter().filter(|l| l.latitude.is_some() && l.longitude.is_some()).count();
                            format!("{} 个地点 · {mapped} 个有坐标", list.len())
                        }
                        _ => String::new(),
                    }}
                </span>
                <div class="ml-auto flex items-center gap-1">
                    <button
                        class="rounded border border-border px-2 py-1 text-xs"
                        on:click=move |_| zoom.update(|z| *z = (*z - 0.1).max(0.5))
                    >
                        "－"
                    </button>
                    <span class="w-10 text-center text-xs">{move || format!("{:.0}%", zoom.get() * 100.0)}</span>
                    <button
                        class="rounded border border-border px-2 py-1 text-xs"
                        on:click=move |_| zoom.update(|z| *z = (*z + 0.1).min(2.5))
                    >
                        "＋"
                    </button>
                </div>
            </div>

            {move || match locations.get() {
                None => view! { <Spinner/> }.into_any(),
                Some(Err(err)) => view! { <ErrorBanner error=err/> }.into_any(),
                Some(Ok(list)) => {
                    let mapped: Vec<Location> = list
                        .iter()
                        .filter(|l| l.latitude.is_some() && l.longitude.is_some())
                        .cloned()
                        .collect();
                    if list.is_empty() {
                        return view! {
                            <EmptyState title="还没有地点".to_string() hint="在「地点」页签创建地点后，可自动分配坐标".to_string()/>
                        }.into_any();
                    }
                    if mapped.is_empty() {
                        return view! {
                            <EmptyState
                                title="地点还没有坐标".to_string()
                                hint="到「地点」页签点「自动分配坐标」，再回来看地图".to_string()
                            />
                        }.into_any();
                    }

                    // 经纬度 → SVG 坐标（等距圆柱投影 + 归一化）。
                    let min_lat = mapped.iter().filter_map(|l| l.latitude).fold(f64::INFINITY, f64::min);
                    let max_lat = mapped.iter().filter_map(|l| l.latitude).fold(f64::NEG_INFINITY, f64::max);
                    let min_lng = mapped.iter().filter_map(|l| l.longitude).fold(f64::INFINITY, f64::min);
                    let max_lng = mapped.iter().filter_map(|l| l.longitude).fold(f64::NEG_INFINITY, f64::max);
                    let span_lat = (max_lat - min_lat).max(0.001);
                    let span_lng = (max_lng - min_lng).max(0.001);
                    let scale = zoom.get();
                    let selected_id = selected.get();

                    view! {
                        <div class="overflow-hidden rounded-xl border border-border bg-card">
                            <svg viewBox=format!("0 0 {WIDTH} {HEIGHT}") class="h-auto w-full select-none">
                                <rect x="0" y="0" width=WIDTH.to_string() height=HEIGHT.to_string() fill="hsl(var(--muted) / 0.25)"></rect>
                                <g transform=format!("translate({} {}) scale({scale})", WIDTH / 2.0 * (1.0 - scale), HEIGHT / 2.0 * (1.0 - scale))>
                                    {mapped.iter().map(|location| {
                                        let lat = location.latitude.unwrap_or(0.0);
                                        let lng = location.longitude.unwrap_or(0.0);
                                        let x = PADDING + (lng - min_lng) / span_lng * (WIDTH - PADDING * 2.0);
                                        let y = PADDING + (max_lat - lat) / span_lat * (HEIGHT - PADDING * 2.0);
                                        let active = selected_id.as_deref() == Some(location.id.as_str());
                                        let color = location.color.clone().unwrap_or_else(|| "hsl(var(--primary))".into());
                                        let id = location.id.clone();
                                        view! {
                                            <g class="cursor-pointer" on:click=move |_| selected.set(Some(id.clone()))>
                                                <circle
                                                    cx=x.to_string() cy=y.to_string()
                                                    r=if active { "9" } else { "6" }
                                                    fill=color
                                                    stroke="hsl(var(--background))" stroke-width="2"
                                                ></circle>
                                                <text
                                                    x=(x + 12.0).to_string() y=(y + 4.0).to_string()
                                                    font-size="11" fill="hsl(var(--foreground))"
                                                >
                                                    {location.name.clone()}
                                                </text>
                                            </g>
                                        }
                                    }).collect_view()}
                                </g>
                            </svg>
                        </div>
                        <Show when=move || selected.get().is_some()>
                            <div class="rounded-lg border border-border bg-card px-3 py-2 text-sm">
                                {move || {
                                    let id = selected.get().unwrap_or_default();
                                    match locations.get().and_then(|r| r.ok()).and_then(|list| list.into_iter().find(|l| l.id == id)) {
                                        Some(location) => format!(
                                            "{}：{}",
                                            location.name,
                                            location.description.unwrap_or_else(|| "暂无描述".into())
                                        ),
                                        None => String::new(),
                                    }
                                }}
                            </div>
                        </Show>
                    }.into_any()
                }
            }}
        </div>
    }
}
