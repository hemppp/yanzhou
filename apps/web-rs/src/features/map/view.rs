//! 世界地图 2.0 画布与侧栏（手写 SVG，不引新依赖）。
//!
//! 画布：`<svg>` 只创建一次；平移只更新外层 `<g transform>`（场景闭包不读 pan），
//! 缩放/选中/悬停/搜索/本章变化才重算场景与标签布局（与 `features/graph/view.rs` 同款）。
//! 节点屏幕定尺寸（8–11.9px）+ ≥24px 不可见点击热区；画布一律墨绿（不用 `location.color`）；
//! 本章 = 标签下石青批注线 + 节点本体 2px 石青短标记（标签被避让隐藏时仍可见）；
//! 边不可选中（`pointer-events:none`，无热区）。

use std::collections::{HashMap, HashSet};

use leptos::prelude::*;
use wasm_bindgen::JsCast;

use crate::features::graph::model::{truncate_chars, Character, Location, RelationRow};
use crate::services::ApiError;

use super::model::{
    coords, drawer_relations, format_coord, layout_edge_labels, layout_labels,
    location_chapter_chips, location_name, map_edge_geometry, valid_hex_color, world_key,
    world_label, ChapterChip, ChapterMeta, MapModel, MapPlace, EDGE_LABEL_FONT, LABEL_FONT,
};

// ---------------------------------------------------------------------------
// 小工具
// ---------------------------------------------------------------------------

fn f1(value: f64) -> String {
    format!("{:.1}", value)
}

fn f2(value: f64) -> String {
    format!("{:.2}", value)
}

fn diamond_points(r: f64) -> String {
    format!("0,{} {},0 0,{} {},0", f1(-r), f1(r), f1(r), f1(-r))
}

fn points_attr(points: &[(f64, f64)]) -> String {
    points
        .iter()
        .map(|(x, y)| format!("{},{}", f1(*x), f1(*y)))
        .collect::<Vec<_>>()
        .join(" ")
}

fn event_coords(
    ev: &web_sys::MouseEvent,
    svg: &web_sys::Element,
    viewport: (f64, f64),
) -> Option<(f64, f64)> {
    let rect = svg.get_bounding_client_rect();
    Some(client_to_svg(
        ev.client_x() as f64,
        ev.client_y() as f64,
        &rect,
        viewport,
    ))
}

fn client_to_svg(
    client_x: f64,
    client_y: f64,
    rect: &web_sys::DomRect,
    viewport: (f64, f64),
) -> (f64, f64) {
    let (vw, vh) = viewport;
    let scale_x = if rect.width() > 0.0 { vw / rect.width() } else { 1.0 };
    let scale_y = if rect.height() > 0.0 { vh / rect.height() } else { 1.0 };
    (
        (client_x - rect.left()) * scale_x,
        (client_y - rect.top()) * scale_y,
    )
}

fn place_matches_query(place: &MapPlace, query_lower: &str) -> bool {
    place.full_name.to_lowercase().contains(query_lower)
        || place
            .tags
            .iter()
            .any(|tag| tag.to_lowercase().contains(query_lower))
}

/// 标签相对节点组的偏移（世界坐标单位），并夹取到画布 [2px, 视口−2px] 内。
/// 只夹取「节点中心仍在视口内」的标签：平移把节点移出画布后，标签必须跟着离开，
/// 不能钉在画布边缘。标签框按 `LABEL_HEIGHT + 4` 计（浏览器实际字形高约 19px），避免底部贴边被裁。
#[allow(clippy::too_many_arguments)]
fn label_rel_pos(
    label_x: f64,
    label_y: f64,
    label_w: f64,
    label_h: f64,
    place_x: f64,
    place_y: f64,
    zoom: f64,
    pan: (f64, f64),
    viewport: (f64, f64),
) -> (f64, f64) {
    let (pan_x, pan_y) = pan;
    let (vw, vh) = viewport;
    let node_sx = pan_x + place_x * zoom;
    let node_sy = pan_y + place_y * zoom;
    let node_visible = node_sx >= 0.0 && node_sx <= vw && node_sy >= 0.0 && node_sy <= vh;
    let (screen_x, screen_y) = if node_visible {
        (
            (pan_x + label_x).clamp(2.0, (vw - 2.0 - label_w).max(2.0)),
            (pan_y + label_y).clamp(2.0, (vh - 2.0 - label_h - 4.0).max(2.0)),
        )
    } else {
        (pan_x + label_x, pan_y + label_y)
    };
    (
        (screen_x - pan_x) - place_x * zoom,
        (screen_y - pan_y) - place_y * zoom,
    )
}

fn node_aria_label(place: &MapPlace, in_chapter: bool, matched: bool, search_active: bool) -> String {
    let mut label = format!("{}，{}", place.full_name, world_label(&place.world_key));
    if in_chapter {
        label.push_str("，本章出场");
    }
    if search_active && matched {
        label.push_str("，搜索命中");
    }
    label
}

// ---------------------------------------------------------------------------
// 画布
// ---------------------------------------------------------------------------

#[component]
#[allow(clippy::too_many_arguments)]
pub fn MapCanvas(
    model: RwSignal<MapModel>,
    zoom: RwSignal<f64>,
    pan: RwSignal<(f64, f64)>,
    viewport: RwSignal<(f64, f64)>,
    selected: RwSignal<Option<String>>,
    hovered: RwSignal<Option<String>>,
    search: RwSignal<String>,
    chapter_matches: RwSignal<HashMap<String, Vec<String>>>,
    user_moved: StoredValue<bool>,
    /// 立即持久化（平移结束 / 点击）。
    on_persist: Callback<()>,
    /// 防抖持久化（滚轮后 150ms）。
    on_persist_soon: Callback<()>,
) -> impl IntoView {
    // (起始 SVG x, 起始 SVG y, 起始 pan_x, 起始 pan_y, 是否已超过 4px)
    let panning = StoredValue::new(None::<(f64, f64, f64, f64, bool)>);

    let on_background_down = move |ev: web_sys::MouseEvent| {
        if panning.get_value().is_some() {
            return;
        }
        let Some(target) = ev.current_target() else { return };
        let Some(svg) = target.dyn_ref::<web_sys::Element>() else { return };
        let Some((sx, sy)) = event_coords(&ev, svg, viewport.get_untracked()) else { return };
        let (pan_x, pan_y) = pan.get_untracked();
        panning.set_value(Some((sx, sy, pan_x, pan_y, false)));
    };

    let on_move = move |ev: web_sys::MouseEvent| {
        let Some((start_x, start_y, start_pan_x, start_pan_y, moved)) = panning.get_value() else {
            return;
        };
        let Some(target) = ev.current_target() else { return };
        let Some(svg) = target.dyn_ref::<web_sys::Element>() else { return };
        let Some((sx, sy)) = event_coords(&ev, svg, viewport.get_untracked()) else { return };
        let dx = sx - start_x;
        let dy = sy - start_y;
        if !moved && (dx * dx + dy * dy).sqrt() < 4.0 {
            return;
        }
        panning.set_value(Some((start_x, start_y, start_pan_x, start_pan_y, true)));
        pan.set((start_pan_x + dx, start_pan_y + dy));
        user_moved.set_value(true);
    };

    let on_up = move |_ev: web_sys::MouseEvent| {
        if let Some((_, _, _, _, moved)) = panning.get_value() {
            panning.set_value(None);
            if moved {
                on_persist.run(());
            } else {
                selected.set(None);
                hovered.set(None);
            }
        }
    };

    let on_leave = move |_ev: web_sys::MouseEvent| {
        if let Some((_, _, _, _, moved)) = panning.get_value() {
            panning.set_value(None);
            if moved {
                on_persist.run(());
            }
        }
    };

    let on_wheel = move |ev: web_sys::WheelEvent| {
        ev.prevent_default();
        let Some(target) = ev.current_target() else { return };
        let Some(svg) = target.dyn_ref::<web_sys::Element>() else { return };
        let rect = svg.get_bounding_client_rect();
        let (cursor_x, cursor_y) = client_to_svg(
            ev.client_x() as f64,
            ev.client_y() as f64,
            &rect,
            viewport.get_untracked(),
        );
        let factor = if ev.delta_y() < 0.0 { 1.1 } else { 0.9 };
        let zoom_now = zoom.get_untracked();
        let (pan_x, pan_y) = pan.get_untracked();
        let (next_zoom, next_x, next_y) =
            super::model::zoom_by_factor(zoom_now, pan_x, pan_y, cursor_x, cursor_y, factor);
        zoom.set(next_zoom);
        pan.set((next_x, next_y));
        user_moved.set_value(true);
        on_persist_soon.run(());
    };

    // 场景：只读 zoom（不读 pan），平移时不会重算。
    let scene = move || -> AnyView {
        let zoom_now = zoom.get();
        let inv_zoom = 1.0 / zoom_now.max(0.001);
        let (world_key_now, places, edges, terrain, terrain_layers) = model.with(|m| {
            (
                m.world_key.clone(),
                m.places.clone(),
                m.edges.clone(),
                m.terrain.clone(),
                m.terrain_layers.clone(),
            )
        });
        let selected_now = selected.get();
        let hovered_now = hovered.get().filter(|id| places.iter().any(|p| &p.id == id));
        let query = search.get();
        let query_lower = query.trim().to_lowercase();
        let search_active = !query_lower.is_empty();
        let chapter_set: HashSet<String> = chapter_matches.with(|map| {
            map.get(&world_key_now)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .collect()
        });
        let matched: HashSet<String> = if search_active {
            places
                .iter()
                .filter(|place| place_matches_query(place, &query_lower))
                .map(|place| place.id.clone())
                .collect()
        } else {
            HashSet::new()
        };
        let focus: Option<String> = hovered_now.clone().or_else(|| selected_now.clone());
        let mut neighbors: HashSet<String> = HashSet::new();
        if let Some(focus_id) = &focus {
            neighbors.insert(focus_id.clone());
            for edge in &edges {
                let (Some(source), Some(target)) = (places.get(edge.source), places.get(edge.target))
                else {
                    continue;
                };
                if &source.id == focus_id {
                    neighbors.insert(target.id.clone());
                }
                if &target.id == focus_id {
                    neighbors.insert(source.id.clone());
                }
            }
        }
        let labels = layout_labels(
            &places,
            zoom_now,
            selected_now.as_deref(),
            hovered_now.as_deref(),
            &matched,
            &neighbors,
            &chapter_set,
        );
        let edge_labels = layout_edge_labels(
            &places,
            &edges,
            zoom_now,
            selected_now.as_deref(),
            hovered_now.as_deref(),
            &labels,
        );

        // ---- 盘面 / 网格 / 地形 ----
        let mut board_view: Vec<AnyView> = Vec::new();
        if let Some(terrain) = &terrain {
            let corners: Vec<(f64, f64)> = terrain.corners.to_vec();
            let board_points = points_attr(&corners);
            let (cx, cy) = terrain.center();
            let half_h = ((terrain.max_y - terrain.min_y) / 2.0).max(1.0);
            let inner_scale = (1.0 - 7.0 / half_h).clamp(0.5, 0.999);
            let inner: Vec<(f64, f64)> = corners
                .iter()
                .map(|(x, y)| (cx + (x - cx) * inner_scale, cy + (y - cy) * inner_scale))
                .collect();
            let inner_points = points_attr(&inner);
            // 网格：经纬参数空间 25/50/75% 的 3×2 条线（裁在盘内）
            let mut grid_lines: Vec<AnyView> = Vec::new();
            for f in [0.25f64, 0.5, 0.75] {
                let lerp = |a: (f64, f64), b: (f64, f64)| (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f);
                // 等纬线：NW→SW 与 NE→SE 同比例插值
                let lat_a = lerp(corners[0], corners[3]);
                let lat_b = lerp(corners[1], corners[2]);
                // 等经线：NW→NE 与 SW→SE
                let lng_a = lerp(corners[0], corners[1]);
                let lng_b = lerp(corners[3], corners[2]);
                grid_lines.push(
                    view! {
                        <line
                            x1=f1(lat_a.0)
                            y1=f1(lat_a.1)
                            x2=f1(lat_b.0)
                            y2=f1(lat_b.1)
                            stroke="hsl(var(--yz-line) / 0.85)"
                            stroke-width="1"
                            vector-effect="non-scaling-stroke"
                        ></line>
                    }
                    .into_any(),
                );
                grid_lines.push(
                    view! {
                        <line
                            x1=f1(lng_a.0)
                            y1=f1(lng_a.1)
                            x2=f1(lng_b.0)
                            y2=f1(lng_b.1)
                            stroke="hsl(var(--yz-line) / 0.85)"
                            stroke-width="1"
                            vector-effect="non-scaling-stroke"
                        ></line>
                    }
                    .into_any(),
                );
            }
            // 盘缘刻度：四边 25/50/75% 处向内 7 world 的短刻线
            let mut ticks: Vec<AnyView> = Vec::new();
            for i in 0..4 {
                let p = corners[i];
                let q = corners[(i + 1) % 4];
                for t in [0.25f64, 0.5, 0.75] {
                    let x = p.0 + (q.0 - p.0) * t;
                    let y = p.1 + (q.1 - p.1) * t;
                    let dx = cx - x;
                    let dy = cy - y;
                    let len = (dx * dx + dy * dy).sqrt().max(0.001);
                    let x2 = x + dx / len * 7.0;
                    let y2 = y + dy / len * 7.0;
                    ticks.push(
                        view! {
                            <line
                                x1=f1(x)
                                y1=f1(y)
                                x2=f1(x2)
                                y2=f1(y2)
                                stroke="hsl(var(--yz-line-strong))"
                                stroke-width="1"
                                vector-effect="non-scaling-stroke"
                                stroke-linecap="round"
                            ></line>
                        }
                        .into_any(),
                    );
                }
            }
            let terrain_layers_view: Vec<AnyView> = terrain_layers
                .iter()
                .enumerate()
                .map(|(index, d)| {
                    let fill_opacity = "0.045";
                    let stroke_opacity = format!("{:.2}", 0.20 + 0.06 * index as f64);
                    view! {
                        <path
                            d=d.clone()
                            fill="hsl(var(--yz-malachite))"
                            fill-opacity=fill_opacity
                            fill-rule="evenodd"
                            stroke="none"
                        ></path>
                        <path
                            d=d.clone()
                            fill="none"
                            stroke="hsl(var(--yz-malachite))"
                            stroke-opacity=stroke_opacity
                            stroke-width="1"
                            vector-effect="non-scaling-stroke"
                            stroke-linejoin="round"
                        ></path>
                    }
                    .into_any()
                })
                .collect();
            board_view.push(
                view! {
                    <defs>
                        <clipPath id="nm-map-board-clip">
                            <polygon points=board_points.clone()></polygon>
                        </clipPath>
                    </defs>
                    <polygon
                        points=board_points.clone()
                        transform="translate(0 10)"
                        fill="hsl(var(--yz-shadow-color) / 0.10)"
                    ></polygon>
                    <polygon points=board_points.clone() fill="hsl(var(--yz-surface) / 0.92)"></polygon>
                    <g clip-path="url(#nm-map-board-clip)">
                        {grid_lines.into_iter().collect_view()}
                        {terrain_layers_view.into_iter().collect_view()}
                    </g>
                    <polygon
                        points=board_points
                        fill="none"
                        stroke="hsl(var(--yz-line-strong))"
                        stroke-width="1.4"
                        vector-effect="non-scaling-stroke"
                    ></polygon>
                    <polygon
                        points=inner_points
                        fill="none"
                        stroke="hsl(var(--yz-line))"
                        stroke-width="1"
                        vector-effect="non-scaling-stroke"
                    ></polygon>
                    <g>{ticks.into_iter().collect_view()}</g>
                }
                .into_any(),
            );
        }

        // ---- 边（不可选中，无热区） ----
        let dense_edges = edges.len() > 24;
        let edges_view: Vec<AnyView> = edges
            .iter()
            .enumerate()
            .filter_map(|(index, edge)| {
                let geom = map_edge_geometry(edge, &places, zoom_now)?;
                let incident = focus.as_deref().map_or(false, |focus_id| {
                    places.get(edge.source).map(|p| p.id == focus_id).unwrap_or(false)
                        || places.get(edge.target).map(|p| p.id == focus_id).unwrap_or(false)
                });
                let opacity = if focus.is_some() {
                    if incident {
                        "1"
                    } else {
                        "0.16"
                    }
                } else if dense_edges {
                    "0.6"
                } else {
                    "1"
                };
                let stroke = if incident {
                    "hsl(var(--yz-azurite))"
                } else {
                    "hsl(var(--yz-malachite))"
                };
                let width = if incident {
                    "2.0"
                } else if dense_edges {
                    "1.1"
                } else {
                    "1.4"
                };
                let marker_end = if edge.directed { "url(#nm-map-arrow)" } else { "none" };
                Some(
                    view! {
                        <path
                            class="yz-map-edge"
                            data-edge-id=edge.id.clone()
                            data-edge-index=index.to_string()
                            d=geom.path_d()
                            fill="none"
                            stroke=stroke
                            stroke-width=width
                            vector-effect="non-scaling-stroke"
                            marker-end=marker_end
                            opacity=opacity
                            pointer-events="none"
                        ></path>
                    }
                    .into_any(),
                )
            })
            .collect();

        let edge_labels_view: Vec<AnyView> = edge_labels
            .iter()
            .filter_map(|placement| {
                let edge = edges.get(placement.edge_index)?;
                let incident = focus.as_deref().map_or(false, |focus_id| {
                    places.get(edge.source).map(|p| p.id == focus_id).unwrap_or(false)
                        || places.get(edge.target).map(|p| p.id == focus_id).unwrap_or(false)
                });
                let fill = if incident {
                    "hsl(var(--yz-azurite))"
                } else {
                    "hsl(var(--yz-ink-2))"
                };
                let transform = format!(
                    "translate({} {}) scale({:.4})",
                    f2(placement.anchor_x),
                    f2(placement.anchor_y),
                    inv_zoom
                );
                Some(
                    view! {
                        <g transform=transform pointer-events="none">
                            <text
                                class="yz-map-edge-label"
                                x="0"
                                y=f1(placement.dy)
                                text-anchor="middle"
                                font-size=EDGE_LABEL_FONT.to_string()
                                fill=fill
                                paint-order="stroke"
                                stroke="hsl(var(--yz-surface))"
                                stroke-width="3"
                                stroke-linejoin="round"
                            >
                                {edge.label.clone()}
                            </text>
                        </g>
                    }
                    .into_any(),
                )
            })
            .collect();

        // ---- 节点（屏幕定尺寸 + ≥24px 不可见热区） ----
        let nodes_view: Vec<AnyView> = places
            .iter()
            .enumerate()
            .map(|(index, place)| {
                let is_sel = selected_now.as_deref() == Some(place.id.as_str());
                let is_hov = hovered_now.as_deref() == Some(place.id.as_str());
                let is_nb = focus.is_some() && neighbors.contains(&place.id);
                let is_matched = matched.contains(&place.id);
                let in_chapter = chapter_set.contains(&place.id);
                let opacity = if focus.is_some() && !is_nb {
                    "0.32"
                } else if search_active && !is_matched && !is_sel {
                    "0.25"
                } else {
                    "1"
                };
                let r = place.radius;
                let marker_stroke_width = if is_hov { "2.6" } else { "2" };
                let aria = node_aria_label(place, in_chapter, is_matched, search_active);
                let transform = format!(
                    "translate({} {}) scale({:.4})",
                    f2(place.x),
                    f2(place.y),
                    inv_zoom
                );
                let id_click = place.id.clone();
                let id_key = place.id.clone();
                let hover_id_enter = place.id.clone();
                let hover_id_leave = place.id.clone();
                let hover_id_focus = place.id.clone();
                let hover_id_blur = place.id.clone();

                let mut children: Vec<AnyView> = Vec::new();
                children.push(
                    view! {
                        <rect
                            data-node-hit="true"
                            x="-12"
                            y="-12"
                            width="24"
                            height="24"
                            fill="transparent"
                            pointer-events="all"
                        ></rect>
                    }
                    .into_any(),
                );
                if is_sel {
                    children.push(
                        view! {
                            <polygon
                                points=diamond_points(r + 7.0)
                                fill="hsl(var(--yz-azurite) / 0.12)"
                            ></polygon>
                            <polygon
                                points=diamond_points(r + 4.5)
                                fill="none"
                                stroke="hsl(var(--yz-azurite))"
                                stroke-width="2.2"
                                stroke-linejoin="round"
                            ></polygon>
                        }
                        .into_any(),
                    );
                }
                if search_active && is_matched {
                    children.push(
                        view! {
                            <polygon
                                points=diamond_points(r + 5.0)
                                fill="none"
                                stroke="hsl(var(--yz-azurite))"
                                stroke-width="1.6"
                                stroke-dasharray="3 3"
                                stroke-linejoin="round"
                            ></polygon>
                        }
                        .into_any(),
                    );
                }
                children.push(
                    view! {
                        <polygon
                            class="yz-map-marker"
                            points=diamond_points(r)
                            fill="hsl(var(--yz-malachite))"
                            stroke="hsl(var(--yz-surface))"
                            stroke-width=marker_stroke_width
                            stroke-linejoin="round"
                        ></polygon>
                    }
                    .into_any(),
                );
                if in_chapter {
                    // 本章：节点本体 2px 石青短标记（标签被避让隐藏时仍可见）
                    children.push(
                        view! {
                            <line
                                data-node-chapter="true"
                                x1="-4"
                                y1=f1(r + 4.0)
                                x2="4"
                                y2=f1(r + 4.0)
                                stroke="hsl(var(--yz-azurite))"
                                stroke-width="2"
                                stroke-linecap="round"
                            ></line>
                        }
                        .into_any(),
                    );
                }
                if let Some(label) = labels.get(&place.id) {
                    let (label_x, label_y, label_w, label_h) =
                        (label.x, label.y, label.w, label.h);
                    let (place_x, place_y) = (place.x, place.y);
                    // 标签夹取到画布内：fit 已按本章/可见标签留白，但悬停/选中/邻接会临时改变
                    // 标签优先级与候选方位（或视口小到 zoom 触底），不夹取时边缘标签会被裁切。
                    // 只让标签自身的 x/y 读取 pan（不重建场景），平移时仅更新这些属性。
                    let rel_pos = move || {
                        label_rel_pos(
                            label_x,
                            label_y,
                            label_w,
                            label_h,
                            place_x,
                            place_y,
                            zoom_now,
                            pan.get(),
                            viewport.get(),
                        )
                    };
                    let weight = if is_sel || is_hov { "600" } else { "400" };
                    children.push(
                        view! {
                            <text
                                class="yz-map-node-label"
                                x=move || f1(rel_pos().0 + 4.0)
                                y=move || f1(rel_pos().1 + 12.5)
                                text-anchor="start"
                                font-size=LABEL_FONT.to_string()
                                font-weight=weight
                                fill="hsl(var(--yz-ink))"
                                paint-order="stroke"
                                stroke="hsl(var(--yz-surface))"
                                stroke-width="3"
                                stroke-linejoin="round"
                            >
                                {place.name.clone()}
                            </text>
                        }
                        .into_any(),
                    );
                    if in_chapter {
                        children.push(
                            view! {
                                <line
                                    data-label-chapter="true"
                                    x1=move || f1(rel_pos().0 + 2.0)
                                    y1=move || f1(rel_pos().1 + 15.5)
                                    x2=move || f1(rel_pos().0 + label_w - 2.0)
                                    y2=move || f1(rel_pos().1 + 15.5)
                                    stroke="hsl(var(--yz-azurite))"
                                    stroke-width="2"
                                    stroke-linecap="round"
                                ></line>
                            }
                            .into_any(),
                        );
                    }
                }

                view! {
                    <g
                        class=if is_sel { "yz-map-node is-selected" } else if is_hov { "yz-map-node is-hovered" } else { "yz-map-node" }
                        data-node-index=index.to_string()
                        data-node-id=place.id.clone()
                        tabindex="0"
                        role="button"
                        aria-label=aria.clone()
                        aria-pressed=if is_sel { "true" } else { "false" }
                        opacity=opacity
                        transform=transform
                        on:mousedown=move |ev: web_sys::MouseEvent| {
                            // 节点上按下不启动背景平移；拖拽手势只从画布空白处开始。
                            ev.stop_propagation();
                        }
                        on:click={
                            let id_click = id_click.clone();
                            move |ev: web_sys::MouseEvent| {
                                ev.stop_propagation();
                                if panning.get_value().is_some() {
                                    return;
                                }
                                selected.set(Some(id_click.clone()));
                                hovered.set(None);
                            }
                        }
                        on:keydown={
                            let id_key = id_key.clone();
                            move |ev: web_sys::KeyboardEvent| {
                                if ev.key() == "Enter" || ev.key() == " " {
                                    ev.prevent_default();
                                    ev.stop_propagation();
                                    selected.set(Some(id_key.clone()));
                                    hovered.set(None);
                                }
                            }
                        }
                        on:mouseenter={
                            let hover_id_enter = hover_id_enter.clone();
                            move |_| {
                                if panning.get_value().is_none() {
                                    hovered.set(Some(hover_id_enter.clone()));
                                }
                            }
                        }
                        on:mouseleave={
                            let hover_id_leave = hover_id_leave.clone();
                            move |_| {
                                if panning.get_value().is_none()
                                    && hovered.get_untracked().as_deref() == Some(hover_id_leave.as_str())
                                {
                                    hovered.set(None);
                                }
                            }
                        }
                        on:focus={
                            let hover_id_focus = hover_id_focus.clone();
                            move |_| {
                                if panning.get_value().is_none() {
                                    hovered.set(Some(hover_id_focus.clone()));
                                }
                            }
                        }
                        on:blur={
                            let hover_id_blur = hover_id_blur.clone();
                            move |_| {
                                if panning.get_value().is_none()
                                    && hovered.get_untracked().as_deref() == Some(hover_id_blur.as_str())
                                {
                                    hovered.set(None);
                                }
                            }
                        }
                    >
                        <title>{aria.clone()}</title>
                        {children.into_iter().collect_view()}
                    </g>
                }
                .into_any()
            })
            .collect::<Vec<AnyView>>();

        view! {
            {board_view.into_iter().collect_view()}
            {edges_view.into_iter().collect_view()}
            {edge_labels_view.into_iter().collect_view()}
            {nodes_view.into_iter().collect_view()}
        }
        .into_any()
    };

    // <svg> 只创建一次：平移只更新外层 <g transform>（场景闭包不读 pan）。
    view! {
        <svg
            class="yz-map-svg"
            role="group"
            aria-label="世界地图画布"
            viewBox=move || {
                let (width, height) = viewport.get();
                format!("0 0 {width} {height}")
            }
            on:mousedown=on_background_down
            on:mousemove=on_move
            on:mouseup=on_up
            on:mouseleave=on_leave
            on:wheel=on_wheel
        >
            <defs>
                <pattern id="nm-map-weave" width="8" height="8" patternUnits="userSpaceOnUse">
                    <path
                        d="M0 4 H8 M4 0 V8"
                        fill="none"
                        stroke="hsl(var(--yz-ink) / 0.035)"
                        stroke-width="0.6"
                    ></path>
                    <path
                        d="M0 8 L8 0"
                        fill="none"
                        stroke="hsl(var(--yz-ink) / 0.018)"
                        stroke-width="0.6"
                    ></path>
                </pattern>
                <marker
                    id="nm-map-arrow"
                    viewBox="0 0 10 10"
                    refX="9"
                    refY="5"
                    markerUnits="userSpaceOnUse"
                    markerWidth=move || format!("{:.4}", 7.0 / zoom.get().max(0.001))
                    markerHeight=move || format!("{:.4}", 7.0 / zoom.get().max(0.001))
                    orient="auto-start-reverse"
                >
                    <path d="M0,0 L10,5 L0,10 z" fill="context-stroke"></path>
                </marker>
            </defs>
            <rect
                x="0"
                y="0"
                width=move || viewport.get().0.to_string()
                height=move || viewport.get().1.to_string()
                fill="hsl(var(--yz-ground))"
                data-map-bg="true"
            ></rect>
            <g transform=move || {
                let (pan_x, pan_y) = pan.get();
                let zoom_now = zoom.get();
                format!("translate({pan_x:.3} {pan_y:.3}) scale({zoom_now:.4})")
            }>
                {scene}
            </g>
            <rect
                x="0"
                y="0"
                width=move || viewport.get().0.to_string()
                height=move || viewport.get().1.to_string()
                fill="url(#nm-map-weave)"
                pointer-events="none"
            ></rect>
        </svg>
    }
}

// ---------------------------------------------------------------------------
// 图例
// ---------------------------------------------------------------------------

#[component]
pub fn MapLegend() -> impl IntoView {
    view! {
        <div class="yz-map-legend" aria-label="图例">
            <span class="yz-map-legend-item">
                <span class="yz-map-glyph" aria-hidden="true"></span>
                "地点"
            </span>
            <span class="yz-map-legend-item">
                <svg width="24" height="10" viewBox="0 0 24 10" aria-hidden="true">
                    <line x1="1" y1="5" x2="17" y2="5" stroke="hsl(var(--yz-malachite))" stroke-width="1.6"></line>
                    <path d="M16 1.5 L22 5 L16 8.5 Z" fill="hsl(var(--yz-malachite))"></path>
                </svg>
                "位于 / 通往"
            </span>
            <span class="yz-map-legend-item">
                <svg width="24" height="10" viewBox="0 0 24 10" aria-hidden="true">
                    <line x1="1" y1="5" x2="23" y2="5" stroke="hsl(var(--yz-malachite))" stroke-width="1.6"></line>
                </svg>
                "邻近"
            </span>
            <span class="yz-map-legend-item">
                <svg width="22" height="10" viewBox="0 0 22 10" aria-hidden="true">
                    <line
                        x1="2"
                        y1="6"
                        x2="20"
                        y2="6"
                        stroke="hsl(var(--yz-azurite))"
                        stroke-width="2.4"
                        stroke-linecap="round"
                    ></line>
                </svg>
                "本章"
            </span>
        </div>
    }
}

// ---------------------------------------------------------------------------
// 侧栏：地点一览 / 地点详情
// ---------------------------------------------------------------------------

fn color_dot(location: &Location) -> Option<AnyView> {
    let color = valid_hex_color(location.color.as_deref())?;
    Some(
        view! {
            <span
                class="yz-map-color-dot"
                style=format!("background-color: {color}")
                aria-hidden="true"
                title=format!("地点颜色 {color}")
            ></span>
        }
        .into_any(),
    )
}

fn section(title: &'static str, body: AnyView) -> AnyView {
    view! {
        <section class="yz-graph-detail-section">
            <h4 class="yz-graph-detail-section-title">{title}</h4>
            {body}
        </section>
    }
    .into_any()
}

fn list_view(
    model: &MapModel,
    locations: &[Location],
    chapter_set: &HashSet<String>,
    on_select: Callback<(String, bool)>,
) -> AnyView {
    let world = model.world_key.as_str();
    let mut located: Vec<&Location> = locations
        .iter()
        .filter(|location| world_key(location) == world)
        .filter(|location| model.places.iter().any(|place| place.id == location.id))
        .collect();
    located.sort_by(|a, b| {
        location_name(a)
            .to_lowercase()
            .cmp(&location_name(b).to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    let unplaced: Vec<&Location> = model
        .unplaced
        .iter()
        .filter_map(|id| locations.iter().find(|location| &location.id == id))
        .collect();

    let located_rows: Vec<AnyView> = located
        .iter()
        .map(|location| {
            let id = location.id.clone();
            let name = location_name(location);
            let in_chapter = chapter_set.contains(&location.id);
            let aria = if in_chapter {
                format!("{name}，本章出场")
            } else {
                name.clone()
            };
            let class = if in_chapter {
                "yz-map-list-row is-chapter"
            } else {
                "yz-map-list-row"
            };
            let dot = color_dot(location);
            view! {
                <button
                    type="button"
                    class=class
                    data-loc=location.id.clone()
                    aria-label=aria
                    on:click={
                        let id = id.clone();
                        move |_| on_select.run((id.clone(), true))
                    }
                >
                    <span class="yz-map-glyph" aria-hidden="true"></span>
                    <span class="yz-map-list-name">{name}</span>
                    {dot}
                </button>
            }
            .into_any()
        })
        .collect();

    let unplaced_rows: Vec<AnyView> = unplaced
        .iter()
        .map(|location| {
            let id = location.id.clone();
            let name = location_name(location);
            let dot = color_dot(location);
            view! {
                <button
                    type="button"
                    class="yz-map-list-row is-unlocated"
                    data-loc=location.id.clone()
                    on:click={
                        let id = id.clone();
                        move |_| on_select.run((id.clone(), false))
                    }
                >
                    <span class="yz-map-glyph is-unlocated" aria-hidden="true"></span>
                    <span class="yz-map-list-name">{name}</span>
                    {dot}
                    <span class="yz-map-list-tag">"无坐标"</span>
                </button>
            }
            .into_any()
        })
        .collect();

    let total = located.len() + unplaced.len();
    view! {
        <aside class="yz-graph-detail yz-map-side" aria-label="地点一览">
            <div class="yz-map-side-head">
                <h3 class="yz-map-side-title">"地点一览"</h3>
                <span class="yz-map-side-meta">{format!("{total} 处")}</span>
            </div>
            <div class="yz-map-list">{located_rows.into_iter().collect_view()}</div>
            {(!unplaced_rows.is_empty()).then(|| {
                let count = unplaced_rows.len();
                view! {
                    <div class="yz-map-side-head yz-map-side-subhead">
                        <h3 class="yz-map-side-title">{format!("未定位地点（{count}）")}</h3>
                    </div>
                    <div class="yz-map-list">{unplaced_rows.into_iter().collect_view()}</div>
                }
            })}
        </aside>
    }
    .into_any()
}

#[allow(clippy::too_many_arguments)]
fn detail_view(
    location: &Location,
    model: &MapModel,
    chapters_meta: &[ChapterMeta],
    chapters_failed: bool,
    characters_failed: bool,
    chapter_set: &HashSet<String>,
    selected: RwSignal<Option<String>>,
    on_select: Callback<(String, bool)>,
    on_retry_characters: Callback<()>,
    on_retry_chapters: Callback<()>,
    on_open_chapter: Callback<String>,
) -> AnyView {
    let name = location_name(location);
    let located = coords(location).is_some() && model.places.iter().any(|p| p.id == location.id);
    let in_chapter = chapter_set.contains(&location.id);
    let world = world_key(location);
    let world_text = world_label(&world).to_string();
    let dot = color_dot(location);

    let mut sections: Vec<AnyView> = Vec::new();

    // 世界 / 坐标
    let mut meta: Vec<AnyView> = Vec::new();
    meta.push(
        view! {
            <div class="yz-graph-detail-meta">
                <span class="yz-graph-meta-label">"世界"</span>
                <span class="yz-graph-tag">{world_text}</span>
            </div>
        }
        .into_any(),
    );
    if let Some((lat, lng)) = coords(location) {
        meta.push(
            view! {
                <div class="yz-graph-detail-meta">
                    <span class="yz-graph-meta-label">"坐标"</span>
                    <span class="yz-map-coord">{format_coord(lat, lng)}</span>
                </div>
            }
            .into_any(),
        );
    } else {
        meta.push(
            view! {
                <div class="yz-graph-detail-meta">
                    <span class="yz-graph-meta-label">"坐标"</span>
                    <span class="yz-map-coord is-missing">"未定位"</span>
                </div>
                <p class="yz-graph-empty-line">
                    "到「地点」页签点「自动分配坐标」后显示在地图上"
                </p>
            }
            .into_any(),
        );
    }
    sections.push(meta.into_iter().collect_view().into_any());

    // 描述（空 → 暂无描述；超 240 截断）
    let description = location
        .description
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| truncate_chars(text, 240));
    sections.push(match description {
        Some(text) => view! { <p class="yz-graph-detail-text">{text}</p> }.into_any(),
        None => view! { <p class="yz-graph-empty-line">"暂无描述"</p> }.into_any(),
    });

    // 标签
    let tags: Vec<String> = location
        .tags
        .iter()
        .map(|tag| tag.trim().to_string())
        .filter(|tag| !tag.is_empty())
        .collect();
    sections.push(section(
        "标签",
        if tags.is_empty() {
            view! { <p class="yz-graph-empty-line">"暂无标签"</p> }.into_any()
        } else {
            view! {
                <div class="yz-map-chips">
                    {tags
                        .into_iter()
                        .map(|tag| view! { <span class="yz-graph-tag">{tag}</span> })
                        .collect_view()}
                </div>
            }
            .into_any()
        },
    ));

    // 出场章节（只按 id；未知 → 已删除章节；chapters 失败 → 重试）
    sections.push(section(
        "出场章节",
        if chapters_failed {
            view! {
                <div class="yz-map-inline-error">
                    <span class="yz-graph-empty-line">"章节列表加载失败"</span>
                    <button
                        type="button"
                        class="yz-graph-link-btn"
                        on:click=move |_| on_retry_chapters.run(())
                    >
                        "重试"
                    </button>
                </div>
            }
            .into_any()
        } else {
            let chips = location_chapter_chips(location, chapters_meta);
            if chips.is_empty() {
                view! { <p class="yz-graph-empty-line">"暂无出场章节"</p> }.into_any()
            } else {
                view! {
                    <div class="yz-map-chips">
                        {chips
                            .into_iter()
                            .map(|chip| {
                                let label = chip.label();
                                match chip {
                                ChapterChip::Active { id, .. } => {
                                    view! {
                                        <button
                                            type="button"
                                            class="yz-map-chip"
                                            data-chapter=id.clone()
                                            title="在编辑器中打开"
                                            on:click=move |_| on_open_chapter.run(id.clone())
                                        >
                                            {label}
                                        </button>
                                    }
                                    .into_any()
                                }
                                ChapterChip::Deleted { .. } => view! {
                                    <span class="yz-map-chip is-deleted">{label}</span>
                                }
                                .into_any(),
                                }
                            })
                            .collect_view()}
                    </div>
                }
                .into_any()
            }
        },
    ));

    // 关联角色（只读；characters 失败 → 重试；地点关系仍显示）
    let split = drawer_relations(&location.id, &model.full_nodes, &model.full_edges);
    sections.push(section(
        "关联角色",
        if characters_failed {
            view! {
                <div class="yz-map-inline-error">
                    <span class="yz-graph-empty-line">"角色信息加载失败"</span>
                    <button
                        type="button"
                        class="yz-graph-link-btn"
                        on:click=move |_| on_retry_characters.run(())
                    >
                        "重试"
                    </button>
                </div>
            }
            .into_any()
        } else if split.characters.is_empty() {
            view! { <p class="yz-graph-empty-line">"暂无关联角色"</p> }.into_any()
        } else {
            let rows: Vec<AnyView> = split
                .characters
                .iter()
                .map(|row| character_row(row))
                .collect();
            view! { <div class="yz-graph-rel-list">{rows.into_iter().collect_view()}</div> }.into_any()
        },
    ));

    // 地点关系（对方地点名可点：同世界选中居中、跨世界切 Tab+选中+居中、无坐标不居中）
    sections.push(section(
        "地点关系",
        if split.locations.is_empty() {
            view! { <p class="yz-graph-empty-line">"暂无地点关系"</p> }.into_any()
        } else {
            let rows: Vec<AnyView> = split
                .locations
                .iter()
                .map(|row| {
                    let other_id = row.other_key.id.clone();
                    let other_label = row.other_label.clone();
                    let other_id_click = other_id.clone();
                    let description = row
                        .description
                        .as_deref()
                        .map(|text| truncate_chars(text, 60));
                    let row_aria = format!("{} {} {}", row.arrow, row.label, row.other_label);
                    view! {
                        <div class="yz-graph-rel-row">
                            <div class="yz-graph-rel-line">
                                <span class="yz-graph-rel-arrow" aria-hidden="true">{row.arrow}</span>
                                <span class="yz-graph-rel-type">{row.label.clone()}</span>
                                <button
                                    type="button"
                                    class="yz-graph-rel-other"
                                    data-goto=other_id
                                    aria-label=row_aria
                                    on:click=move |_| on_select.run((other_id_click.clone(), true))
                                >
                                    {other_label}
                                </button>
                            </div>
                            {description.map(|text| view! { <div class="yz-graph-rel-desc">{text}</div> })}
                        </div>
                    }
                    .into_any()
                })
                .collect();
            view! { <div class="yz-graph-rel-list">{rows.into_iter().collect_view()}</div> }.into_any()
        },
    ));

    view! {
        <aside class="yz-graph-detail yz-map-side" aria-label="地点详情">
            <div class="yz-map-detail-top">
                <button
                    type="button"
                    class="yz-graph-link-btn"
                    data-action="back"
                    on:click=move |_| selected.set(None)
                >
                    "← 地点一览"
                </button>
                <button
                    type="button"
                    class="yz-graph-link-btn"
                    aria-label="关闭详情"
                    title="关闭详情"
                    on:click=move |_| selected.set(None)
                >
                    "✕"
                </button>
            </div>
            <div class="yz-graph-detail-head">
                <h3 class="yz-graph-detail-title">
                    <span
                        class=if located { "yz-map-glyph" } else { "yz-map-glyph is-unlocated" }
                        aria-hidden="true"
                    ></span>
                    {name}
                    {dot}
                    {in_chapter.then(|| view! { <span class="yz-graph-badge">"本章出场"</span> })}
                </h3>
            </div>
            <div class="yz-graph-detail-body">
                {sections.into_iter().collect_view()}
            </div>
        </aside>
    }
    .into_any()
}

fn character_row(row: &RelationRow) -> AnyView {
    let description = row
        .description
        .as_deref()
        .map(|text| truncate_chars(text, 60));
    view! {
        <div class="yz-graph-rel-row yz-map-char-row">
            <div class="yz-graph-rel-line">
                <span class="yz-graph-rel-arrow" aria-hidden="true">{row.arrow}</span>
                <span class="yz-graph-rel-type">{row.label.clone()}</span>
                <span class="yz-map-char-name">{row.other_label.clone()}</span>
            </div>
            {description.map(|text| view! { <div class="yz-graph-rel-desc">{text}</div> })}
        </div>
    }
    .into_any()
}

#[component]
#[allow(clippy::too_many_arguments)]
pub fn MapSide(
    model: RwSignal<MapModel>,
    locations: LocalResource<Result<Vec<Location>, ApiError>>,
    characters: LocalResource<Result<Vec<Character>, ApiError>>,
    chapters: LocalResource<Result<Vec<ChapterMeta>, ApiError>>,
    chapters_meta: RwSignal<Vec<ChapterMeta>>,
    chapter_matches: RwSignal<HashMap<String, Vec<String>>>,
    selected: RwSignal<Option<String>>,
    on_select: Callback<(String, bool)>,
    on_retry_characters: Callback<()>,
    on_retry_chapters: Callback<()>,
    on_open_chapter: Callback<String>,
) -> impl IntoView {
    let content = move || -> AnyView {
        let m = model.get();
        let world = m.world_key.clone();
        let locs = locations.get().and_then(|result| result.ok()).unwrap_or_default();
        let selected_now = selected.get();
        let chapter_set: HashSet<String> = chapter_matches
            .with(|map| map.get(&world).cloned().unwrap_or_default())
            .into_iter()
            .collect();
        let chapters_now = chapters_meta.get();
        let chapters_failed = matches!(chapters.get(), Some(Err(_)));
        let characters_failed = matches!(characters.get(), Some(Err(_)));

        match selected_now.and_then(|id| locs.iter().find(|l| l.id == id).cloned()) {
            Some(location) if world_key(&location) == world => detail_view(
                &location,
                &m,
                &chapters_now,
                chapters_failed,
                characters_failed,
                &chapter_set,
                selected,
                on_select,
                on_retry_characters,
                on_retry_chapters,
                on_open_chapter,
            ),
            _ => list_view(&m, &locs, &chapter_set, on_select),
        }
    };

    view! { <div class="yz-map-side-host">{content}</div> }
}

#[cfg(test)]
mod tests {
    use super::label_rel_pos;

    #[test]
    fn label_rel_pos_clamps_visible_node_labels_into_viewport() {
        let (rx, ry) = label_rel_pos(-20.0, -10.0, 39.0, 16.0, 0.0, 0.0, 1.0, (0.0, 0.0), (380.0, 414.0));
        assert_eq!((rx, ry), (2.0, 2.0));
        let (rx2, ry2) = label_rel_pos(360.0, 410.0, 39.0, 16.0, 0.0, 0.0, 1.0, (0.0, 0.0), (380.0, 414.0));
        assert!((rx2 + 39.0 - (380.0 - 2.0)).abs() < 1e-9, "rx2={rx2}");
        assert!((ry2 + 16.0 + 4.0 - (414.0 - 2.0)).abs() < 1e-9, "ry2={ry2}");
    }

    #[test]
    fn label_rel_pos_leaves_offscreen_node_labels_unclamped() {
        // 节点中心被平移到画布外：标签跟随节点离开，不钉在画布边缘。
        let (rx, ry) = label_rel_pos(-20.0, 30.0, 39.0, 16.0, 0.0, 0.0, 1.0, (-200.0, 0.0), (380.0, 414.0));
        assert_eq!((rx, ry), (-20.0, 30.0));
        // 最终屏幕坐标 = pan + place*zoom + rel = -220（在画布外）
        assert_eq!(-200.0 + 0.0 + rx, -220.0);
    }
}
