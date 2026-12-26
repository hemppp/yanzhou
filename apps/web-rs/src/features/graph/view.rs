//! 图谱渲染与详情侧栏（SVG 手写，不引图谱库）。

use std::collections::HashSet;

use leptos::prelude::*;
use wasm_bindgen::JsCast;

use super::model::{
    display_label, edge_aria_label, edge_reading, item_type_label, node_aria_label,
    node_relation_rows, pair_edges, role_label, search_matches, truncate_chars, EdgeKind,
    GraphEdge, GraphNode, GraphView, HolderHistoryRow, NodeKey, NodeKind, RelationRow, Selection,
};
use super::{DragState, ViewStates};

// ---------------------------------------------------------------------------
// 颜色 / 形状工具
// ---------------------------------------------------------------------------

fn role_color(role: Option<&str>) -> &'static str {
    match role.map(str::trim).unwrap_or_default() {
        "protagonist" => "hsl(var(--yz-azurite))",
        "femaleLead" => "hsl(var(--yz-azurite-hover))",
        "supporting" => "hsl(var(--yz-ink-2))",
        "minor" => "hsl(var(--yz-ink-3))",
        _ => "hsl(var(--yz-line-strong))",
    }
}

fn node_fill(node: &GraphNode) -> &'static str {
    match node.key.kind {
        NodeKind::Character => role_color(node.role.as_deref()),
        NodeKind::Item => "hsl(var(--yz-ochre))",
        NodeKind::Location => "hsl(var(--yz-malachite))",
    }
}

fn edge_base_color(edge: &GraphEdge) -> &'static str {
    match edge.kind {
        EdgeKind::CharacterRelation => "hsl(var(--yz-line-strong))",
        EdgeKind::Hold => "hsl(var(--yz-ink-2))",
        EdgeKind::ItemRelation => "hsl(var(--yz-ochre))",
        EdgeKind::LocationRelation => "hsl(var(--yz-malachite))",
    }
}

fn edge_base_width(edge: &GraphEdge) -> &'static str {
    match edge.kind {
        EdgeKind::CharacterRelation => "1.2",
        EdgeKind::Hold | EdgeKind::ItemRelation | EdgeKind::LocationRelation => "1.4",
    }
}

fn shape_view(
    kind: NodeKind,
    cx: f64,
    cy: f64,
    radius: f64,
    fill: &'static str,
    stroke: &'static str,
    stroke_width: &'static str,
    dasharray: &'static str,
    part: &'static str,
) -> AnyView {
    match kind {
        NodeKind::Character => {
            let cx = cx.to_string();
            let cy = cy.to_string();
            let r = radius.to_string();
            view! {
                <circle
                    data-node-part=part
                    cx=cx
                    cy=cy
                    r=r
                    fill=fill
                    stroke=stroke
                    stroke-width=stroke_width
                    stroke-dasharray=dasharray
                ></circle>
            }
            .into_any()
        }
        NodeKind::Item => {
            let side = 1.8 * radius;
            let x = (cx - side / 2.0).to_string();
            let y = (cy - side / 2.0).to_string();
            let side = side.to_string();
            view! {
                <rect
                    data-node-part=part
                    x=x
                    y=y
                    width=side.clone()
                    height=side
                    rx="4"
                    ry="4"
                    fill=fill
                    stroke=stroke
                    stroke-width=stroke_width
                    stroke-dasharray=dasharray
                ></rect>
            }
            .into_any()
        }
        NodeKind::Location => {
            let extent = 1.15 * radius;
            let points = format!(
                "{},{} {},{} {},{} {},{}",
                cx,
                cy - extent,
                cx + extent,
                cy,
                cx,
                cy + extent,
                cx - extent,
                cy
            );
            view! {
                <polygon
                    data-node-part=part
                    points=points
                    fill=fill
                    stroke=stroke
                    stroke-width=stroke_width
                    stroke-dasharray=dasharray
                ></polygon>
            }
            .into_any()
        }
    }
}

// ---------------------------------------------------------------------------
// 边几何（渲染与拖拽 DOM 快更新共用）
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct EdgeGeom {
    pub start: (f64, f64),
    pub end: (f64, f64),
    /// 二次贝塞尔控制点（仅同一对节点多条边时存在）。
    pub curve: Option<(f64, f64)>,
    /// 边标签锚点：直线中点 / 弧线顶点。
    pub label: (f64, f64),
}

impl EdgeGeom {
    pub fn path_d(&self) -> String {
        match self.curve {
            Some((cx, cy)) => format!(
                "M {:.3} {:.3} Q {:.3} {:.3} {:.3} {:.3}",
                self.start.0, self.start.1, cx, cy, self.end.0, self.end.1
            ),
            None => format!(
                "M {:.3} {:.3} L {:.3} {:.3}",
                self.start.0, self.start.1, self.end.0, self.end.1
            ),
        }
    }
}

pub fn edge_geometry(edge: &GraphEdge, nodes: &[GraphNode]) -> Option<EdgeGeom> {
    edge_geometry_with(edge, nodes, None)
}

pub fn edge_geometry_with(
    edge: &GraphEdge,
    nodes: &[GraphNode],
    override_pos: Option<(usize, f64, f64)>,
) -> Option<EdgeGeom> {
    let source = nodes.get(edge.source)?;
    let target = nodes.get(edge.target)?;
    let (sx, sy) = match override_pos {
        Some((index, x, y)) if index == edge.source => (x, y),
        _ => (source.x, source.y),
    };
    let (tx, ty) = match override_pos {
        Some((index, x, y)) if index == edge.target => (x, y),
        _ => (target.x, target.y),
    };
    let dx = tx - sx;
    let dy = ty - sy;
    let dist = (dx * dx + dy * dy).sqrt();
    let (ux, uy) = if dist > 0.001 {
        (dx / dist, dy / dist)
    } else {
        (1.0, 0.0)
    };
    let start_clip = source.radius + 2.0;
    let end_clip = target.radius + if edge.directed { 6.0 } else { 2.0 };
    let start = (sx + ux * start_clip, sy + uy * start_clip);
    let end = (tx - ux * end_clip, ty - uy * end_clip);
    let mid = ((start.0 + end.0) / 2.0, (start.1 + end.1) / 2.0);
    if edge.parallel_count > 1 {
        let count = edge.parallel_count as f64;
        let order = edge.parallel_index as f64;
        let offset = (order - (count - 1.0) / 2.0) * 28.0;
        // 法向按无序节点对统一（低索引 → 高索引），再按 parallel_index 偏移；
        // 否则 A→B 与 B→A 两条弧线的法向相反，同序号弧线会叠在一起。
        let normal = if edge.source <= edge.target {
            (-uy, ux)
        } else {
            (uy, -ux)
        };
        let control = (
            mid.0 + normal.0 * offset * 2.0,
            mid.1 + normal.1 * offset * 2.0,
        );
        let label = (mid.0 + normal.0 * offset, mid.1 + normal.1 * offset);
        Some(EdgeGeom {
            start,
            end,
            curve: Some(control),
            label,
        })
    } else {
        Some(EdgeGeom {
            start,
            end,
            curve: None,
            label: mid,
        })
    }
}

// ---------------------------------------------------------------------------
// 拖拽 DOM 快更新（只动被拖节点与相连边/标签，不触发整图重渲染）
// ---------------------------------------------------------------------------

fn update_shape_element(el: &web_sys::Element, kind: NodeKind, cx: f64, cy: f64, radius: f64) {
    match kind {
        NodeKind::Character => {
            let _ = el.set_attribute("cx", &cx.to_string());
            let _ = el.set_attribute("cy", &cy.to_string());
            let _ = el.set_attribute("r", &radius.to_string());
        }
        NodeKind::Item => {
            let side = 1.8 * radius;
            let _ = el.set_attribute("x", &(cx - side / 2.0).to_string());
            let _ = el.set_attribute("y", &(cy - side / 2.0).to_string());
            let _ = el.set_attribute("width", &side.to_string());
            let _ = el.set_attribute("height", &side.to_string());
        }
        NodeKind::Location => {
            let extent = 1.15 * radius;
            let points = format!(
                "{},{} {},{} {},{} {},{}",
                cx,
                cy - extent,
                cx + extent,
                cy,
                cx,
                cy + extent,
                cx - extent,
                cy
            );
            let _ = el.set_attribute("points", &points);
        }
    }
}

pub fn update_drag_dom(
    svg: &web_sys::Element,
    dragged_index: usize,
    x: f64,
    y: f64,
    nodes: &[GraphNode],
    edges: &[GraphEdge],
    zoom: f64,
) {
    let inv_zoom = 1.0 / zoom.max(0.001);
    if let Some(node) = nodes.get(dragged_index) {
        let selector = format!("[data-node-index='{dragged_index}']");
        if let Ok(Some(group)) = svg.query_selector(&selector) {
            let parts = [
                ("shape", node.radius),
                ("ring", node.radius + 4.0),
                ("search-ring", node.radius + 5.0),
            ];
            for (part, radius) in parts {
                let sel = format!("[data-node-part='{part}']");
                if let Ok(Some(el)) = group.query_selector(&sel) {
                    update_shape_element(&el, node.key.kind, x, y, radius);
                }
            }
            if let Ok(Some(label)) = group.query_selector("[data-node-label]") {
                let baseline = y + node.radius + 8.0 + 13.0;
                let _ = label.set_attribute(
                    "transform",
                    &format!("translate({x} {baseline}) scale({inv_zoom})"),
                );
            }
        }
    }

    for (edge_index, edge) in edges.iter().enumerate() {
        if edge.source != dragged_index && edge.target != dragged_index {
            continue;
        }
        let selector = format!("[data-edge-index='{edge_index}']");
        let Ok(Some(group)) = svg.query_selector(&selector) else {
            continue;
        };
        let Some(geom) = edge_geometry_with(edge, nodes, Some((dragged_index, x, y))) else {
            continue;
        };
        if let Ok(Some(visible)) = group.query_selector("[data-edge-visible]") {
            if visible.tag_name().eq_ignore_ascii_case("line") {
                let _ = visible.set_attribute("x1", &geom.start.0.to_string());
                let _ = visible.set_attribute("y1", &geom.start.1.to_string());
                let _ = visible.set_attribute("x2", &geom.end.0.to_string());
                let _ = visible.set_attribute("y2", &geom.end.1.to_string());
            } else {
                let _ = visible.set_attribute("d", &geom.path_d());
            }
        }
        if let Ok(Some(hit)) = group.query_selector("[data-edge-hit]") {
            let _ = hit.set_attribute("d", &geom.path_d());
        }
        if let Ok(Some(label)) = group.query_selector("[data-edge-label]") {
            let _ = label.set_attribute(
                "transform",
                &format!(
                    "translate({} {}) scale({inv_zoom})",
                    geom.label.0, geom.label.1
                ),
            );
        }
    }
}

/// 指针坐标 → SVG viewBox 坐标。
/// 真实宿主是 dockview 停靠面板，viewBox 与 CSS 像素尺寸可能短暂不同步（亚像素/缩放/刚改完尺寸），
/// 因此按 `getBoundingClientRect()` 的实际宽高换算，不做 1:1 假设。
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

#[derive(Clone, Debug, PartialEq)]
enum Focus {
    None,
    Node(NodeKey),
    Edge(String),
}

// ---------------------------------------------------------------------------
// 画布
// ---------------------------------------------------------------------------

#[component]
pub fn GraphCanvas(
    view: RwSignal<GraphView>,
    views: RwSignal<ViewStates>,
    viewport: RwSignal<(f64, f64)>,
    selection: RwSignal<Selection>,
    hovered_node: RwSignal<Option<NodeKey>>,
    hovered_edge: RwSignal<Option<String>>,
    search: RwSignal<String>,
    /// 进行中的节点拖拽（与 mod.rs 共享：刷新应用前可先提交拖拽坐标）。
    drag: StoredValue<Option<DragState>>,
) -> impl IntoView {
    // (起始 SVG x, 起始 SVG y, 起始 pan_x, 起始 pan_y, 是否已超过 3px)
    let panning = StoredValue::new(None::<(f64, f64, f64, f64, bool)>);
    let suppress_click = StoredValue::new(false);

    let on_node_down = move |ev: web_sys::MouseEvent, index: usize| {
        ev.stop_propagation();
        let current = view.get_untracked();
        let key = views.with_untracked(|vs| {
            vs.get(current).nodes.get(index).map(|node| node.key.clone())
        });
        match key {
            Some(key) => {
                drag.set_value(Some(DragState { key, pos: None, moved: false }));
                panning.set_value(None);
                suppress_click.set_value(false);
            }
            None => drag.set_value(None),
        }
    };

    let on_move = move |ev: web_sys::MouseEvent| {
        let Some(target) = ev.current_target() else { return };
        let Some(svg) = target.dyn_ref::<web_sys::Element>() else { return };
        let Some((sx, sy)) = event_coords(&ev, svg, viewport.get_untracked()) else { return };
        let current = view.get_untracked();

        if let Some(mut drag_state) = drag.get_value() {
            let (zoom, pan_x, pan_y) = views.with_untracked(|vs| {
                let state = vs.get(current);
                (state.zoom, state.pan_x, state.pan_y)
            });
            let x = (sx - pan_x) / zoom;
            let y = (sy - pan_y) / zoom;
            drag_state.pos = Some((x, y));
            drag_state.moved = true;
            let key = drag_state.key.clone();
            drag.set_value(Some(drag_state));
            suppress_click.set_value(true);
            let (nodes, edges) = views.with_untracked(|vs| {
                let state = vs.get(current);
                (state.nodes.clone(), state.edges.clone())
            });
            // 按 NodeKey 查 index（节点集合可能已刷新/重排）。
            if let Some(index) = nodes.iter().position(|node| node.key == key) {
                update_drag_dom(svg, index, x, y, &nodes, &edges, zoom);
            }
            return;
        }

        if let Some((start_x, start_y, start_pan_x, start_pan_y, moved)) = panning.get_value() {
            let dx = sx - start_x;
            let dy = sy - start_y;
            if !moved && (dx * dx + dy * dy).sqrt() < 3.0 {
                return;
            }
            panning.set_value(Some((start_x, start_y, start_pan_x, start_pan_y, true)));
            views.update(|vs| {
                let state = vs.get_mut(current);
                state.pan_x = start_pan_x + dx;
                state.pan_y = start_pan_y + dy;
                state.user_moved = true;
            });
        }
    };

    let commit_drag = move || {
        if let Some(drag_state) = drag.get_value() {
            if drag_state.moved {
                if let Some((x, y)) = drag_state.pos {
                    let current = view.get_untracked();
                    views.update(|vs| {
                        let state = vs.get_mut(current);
                        if let Some(node) =
                            state.nodes.iter_mut().find(|node| node.key == drag_state.key)
                        {
                            node.x = x;
                            node.y = y;
                            node.vx = 0.0;
                            node.vy = 0.0;
                        }
                        state.user_moved = true;
                    });
                }
            }
            drag.set_value(None);
        }
    };

    let on_up = move |_ev: web_sys::MouseEvent| {
        commit_drag();
        if let Some((_, _, _, _, moved)) = panning.get_value() {
            if !moved {
                selection.set(Selection::None);
                hovered_node.set(None);
                hovered_edge.set(None);
            }
            panning.set_value(None);
        }
    };

    let on_leave = move |_ev: web_sys::MouseEvent| {
        commit_drag();
        panning.set_value(None);
    };

    let on_background_down = move |ev: web_sys::MouseEvent| {
        if drag.get_value().is_some() {
            return;
        }
        suppress_click.set_value(false);
        let Some(target) = ev.current_target() else { return };
        let Some(svg) = target.dyn_ref::<web_sys::Element>() else { return };
        let Some((sx, sy)) = event_coords(&ev, svg, viewport.get_untracked()) else { return };
        let current = view.get_untracked();
        let (pan_x, pan_y) = views.with_untracked(|vs| {
            let state = vs.get(current);
            (state.pan_x, state.pan_y)
        });
        panning.set_value(Some((sx, sy, pan_x, pan_y, false)));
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
        let current = view.get_untracked();
        views.update(|vs| {
            let state = vs.get_mut(current);
            let (zoom, pan_x, pan_y) =
                super::layout::zoom_by_factor(state.zoom, state.pan_x, state.pan_y, cursor_x, cursor_y, factor);
            state.zoom = zoom;
            state.pan_x = pan_x;
            state.pan_y = pan_y;
            state.user_moved = true;
        });
    };

    // 场景内容（边 + 节点）：响应式重绘，但 <svg> 本身只创建一次，
    // 事件监听始终绑在稳定的 <svg> 上，平移/缩放/悬停不会替换监听目标。
    let scene = move || -> AnyView {
        let current = view.get();
        let (nodes, edges, zoom) = views.with(|vs| {
            let state = vs.get(current);
            (state.nodes.clone(), state.edges.clone(), state.zoom)
        });
        let selection_now = selection.get();
        let hovered_node_now = hovered_node.get();
        let hovered_edge_now = hovered_edge.get();
        let search_query = search.get();
        let search_active = !search_query.trim().is_empty();
        let matches: HashSet<NodeKey> = if search_active {
            search_matches(&nodes, &search_query)
        } else {
            HashSet::new()
        };

        let focus = if let Some(key) = hovered_node_now.clone() {
            Focus::Node(key)
        } else if let Some(id) = hovered_edge_now.clone() {
            Focus::Edge(id)
        } else {
            match &selection_now {
                Selection::Node(key) => Focus::Node(key.clone()),
                Selection::Edge(id) => Focus::Edge(id.clone()),
                Selection::None => Focus::None,
            }
        };

        let mut highlight_nodes: HashSet<NodeKey> = HashSet::new();
        let mut highlight_edges: HashSet<String> = HashSet::new();
        match &focus {
            Focus::Node(key) => {
                if let Some(index) = nodes.iter().position(|node| &node.key == key) {
                    highlight_nodes.insert(key.clone());
                    for edge in &edges {
                        if edge.source == index {
                            if let Some(other) = nodes.get(edge.target) {
                                highlight_nodes.insert(other.key.clone());
                            }
                            highlight_edges.insert(edge.id.clone());
                        } else if edge.target == index {
                            if let Some(other) = nodes.get(edge.source) {
                                highlight_nodes.insert(other.key.clone());
                            }
                            highlight_edges.insert(edge.id.clone());
                        }
                    }
                }
            }
            Focus::Edge(id) => {
                if let Some(edge) = edges.iter().find(|edge| &edge.id == id) {
                    if let (Some(source), Some(target)) =
                        (nodes.get(edge.source), nodes.get(edge.target))
                    {
                        let a = source.key.dom_key();
                        let b = target.key.dom_key();
                        let pair = if a <= b { (a, b) } else { (b, a) };
                        for candidate in &edges {
                            let (Some(cs), Some(ct)) =
                                (nodes.get(candidate.source), nodes.get(candidate.target))
                            else {
                                continue;
                            };
                            let x = cs.key.dom_key();
                            let y = ct.key.dom_key();
                            let candidate_pair = if x <= y { (x, y) } else { (y, x) };
                            if candidate_pair == pair {
                                highlight_edges.insert(candidate.id.clone());
                            }
                        }
                        highlight_nodes.insert(source.key.clone());
                        highlight_nodes.insert(target.key.clone());
                    }
                }
            }
            Focus::None => {}
        }
        let focus_active = match &focus {
            Focus::Node(key) => highlight_nodes.contains(key),
            Focus::Edge(_) => !highlight_edges.is_empty(),
            Focus::None => false,
        };
        let inv_zoom = 1.0 / zoom.max(0.001);

        let edges_view = edges
            .iter()
            .enumerate()
            .filter_map(|(edge_index, edge)| {
                let geom = edge_geometry(edge, &nodes)?;
                let edge_selected = selection_now == Selection::Edge(edge.id.clone());
                let edge_hovered = hovered_edge_now.as_deref() == Some(edge.id.as_str());
                let highlighted = highlight_edges.contains(&edge.id);
                let dimmed = if focus_active {
                    !highlighted
                } else {
                    search_active
                };
                let opacity = if dimmed { "0.15" } else { "1" };
                let (stroke, width) = if edge_selected {
                    ("hsl(var(--yz-azurite))", "2.4")
                } else if focus_active && highlighted {
                    ("hsl(var(--yz-azurite))", "2.0")
                } else {
                    (edge_base_color(edge), edge_base_width(edge))
                };
                let incident_focus_node = match &focus {
                    Focus::Node(key) => {
                        nodes.get(edge.source).map(|n| &n.key == key).unwrap_or(false)
                            || nodes.get(edge.target).map(|n| &n.key == key).unwrap_or(false)
                    }
                    _ => false,
                };
                let show_label = edges.len() <= 6
                    || edge_selected
                    || edge_hovered
                    || incident_focus_node;
                let label_color = if edge_selected || (focus_active && highlighted) {
                    "hsl(var(--yz-azurite))"
                } else {
                    "hsl(var(--yz-ink-2))"
                };
                let dasharray = if edge.dashed { "5 3" } else { "none" };
                let marker_end = if edge.directed {
                    "url(#nm-graph-arrow)"
                } else {
                    "none"
                };
                let path_d = geom.path_d();
                let edge_id = edge.id.clone();
                let edge_id_click = edge.id.clone();
                let edge_id_key = edge.id.clone();
                let edge_id_enter = edge.id.clone();
                let edge_id_leave = edge.id.clone();
                let edge_id_focus = edge.id.clone();
                let edge_id_blur = edge.id.clone();
                let aria = edge_aria_label(edge, &nodes);
                let label_transform = format!(
                    "translate({} {}) scale({inv_zoom})",
                    geom.label.0, geom.label.1
                );
                let visible = match geom.curve {
                    Some(_) => view! {
                        <path
                            data-edge-visible="true"
                            d=path_d.clone()
                            fill="none"
                            stroke=stroke
                            stroke-width=width
                            stroke-dasharray=dasharray
                            marker-end=marker_end
                            pointer-events="none"
                        ></path>
                    }
                    .into_any(),
                    None => view! {
                        <line
                            data-edge-visible="true"
                            x1=geom.start.0.to_string()
                            y1=geom.start.1.to_string()
                            x2=geom.end.0.to_string()
                            y2=geom.end.1.to_string()
                            stroke=stroke
                            stroke-width=width
                            stroke-dasharray=dasharray
                            marker-end=marker_end
                            pointer-events="none"
                        ></line>
                    }
                    .into_any(),
                };
                let label = if show_label {
                    view! {
                        <g
                            data-edge-label="true"
                            transform=label_transform
                            pointer-events="none"
                        >
                            <text
                                class="yz-graph-edge-label"
                                x="0"
                                y="0"
                                font-size="12"
                                text-anchor="middle"
                                fill=label_color
                                paint-order="stroke"
                                stroke="hsl(var(--yz-surface))"
                                stroke-width="3"
                                stroke-linejoin="round"
                            >
                                {edge.label.clone()}
                            </text>
                        </g>
                    }
                    .into_any()
                } else {
                    view! {}.into_any()
                };
                Some(
                    view! {
                        <g
                            data-edge-group="true"
                            data-edge-index=edge_index.to_string()
                            data-edge-source=edge.source.to_string()
                            data-edge-target=edge.target.to_string()
                            data-edge-id=edge_id
                            class="yz-graph-edge"
                            opacity=opacity
                        >
                            <path
                                data-edge-hit="true"
                                d=path_d
                                fill="none"
                                stroke="transparent"
                                stroke-width="14"
                                pointer-events="stroke"
                                class="yz-graph-edge-hit"
                                role="button"
                                tabindex="0"
                                aria-label=aria
                                on:mousedown=move |ev: web_sys::MouseEvent| {
                                    // 拖拽松手后若没有触发节点 click，抑制标记会留到这里：
                                    // 下一次在边上的按下即复位，保证这次 click 正常选中。
                                    suppress_click.set_value(false);
                                    ev.stop_propagation();
                                }
                                on:click={
                                    let edge_id_click = edge_id_click.clone();
                                    move |ev: web_sys::MouseEvent| {
                                        ev.stop_propagation();
                                        if suppress_click.get_value() {
                                            suppress_click.set_value(false);
                                            return;
                                        }
                                        if selection.get_untracked() == Selection::Edge(edge_id_click.clone()) {
                                            selection.set(Selection::None);
                                        } else {
                                            selection.set(Selection::Edge(edge_id_click.clone()));
                                        }
                                    }
                                }
                                on:keydown={
                                    let edge_id_key = edge_id_key.clone();
                                    move |ev: web_sys::KeyboardEvent| {
                                        if ev.key() == "Enter" || ev.key() == " " {
                                            ev.prevent_default();
                                            ev.stop_propagation();
                                            selection.set(Selection::Edge(edge_id_key.clone()));
                                        }
                                    }
                                }
                                on:mouseenter={
                                    let edge_id_enter = edge_id_enter.clone();
                                    move |_| {
                                        if drag.get_value().is_none() {
                                            hovered_edge.set(Some(edge_id_enter.clone()));
                                        }
                                    }
                                }
                                on:mouseleave={
                                    let edge_id_leave = edge_id_leave.clone();
                                    move |_| {
                                        if drag.get_value().is_none()
                                            && hovered_edge.get_untracked().as_deref()
                                                == Some(edge_id_leave.as_str())
                                        {
                                            hovered_edge.set(None);
                                        }
                                    }
                                }
                                on:focus={
                                    let edge_id_focus = edge_id_focus.clone();
                                    move |_| {
                                        if drag.get_value().is_none() {
                                            hovered_edge.set(Some(edge_id_focus.clone()));
                                        }
                                    }
                                }
                                on:blur={
                                    let edge_id_blur = edge_id_blur.clone();
                                    move |_| {
                                        if drag.get_value().is_none()
                                            && hovered_edge.get_untracked().as_deref()
                                                == Some(edge_id_blur.as_str())
                                        {
                                            hovered_edge.set(None);
                                        }
                                    }
                                }
                            ></path>
                            {visible}
                            {label}
                        </g>
                    }
                    .into_any(),
                )
            })
            .collect_view();

        let nodes_view = nodes
            .iter()
            .enumerate()
            .map(|(index, node)| {
                let node_selected = selection_now == Selection::Node(node.key.clone());
                let node_hovered = hovered_node_now.as_ref() == Some(&node.key);
                let matched = matches.contains(&node.key);
                let opacity = if focus_active {
                    if highlight_nodes.contains(&node.key) {
                        "1"
                    } else {
                        "0.18"
                    }
                } else if search_active {
                    if matched {
                        "1"
                    } else {
                        "0.25"
                    }
                } else {
                    "1"
                };
                let (stroke, stroke_width) = if node_selected {
                    ("hsl(var(--yz-azurite))", "2.5")
                } else if node_hovered {
                    ("hsl(var(--yz-azurite))", "1.8")
                } else {
                    ("hsl(var(--yz-line-strong))", "1.2")
                };
                let fill = node_fill(node);
                let shape = shape_view(
                    node.key.kind,
                    node.x,
                    node.y,
                    node.radius,
                    fill,
                    stroke,
                    stroke_width,
                    "none",
                    "shape",
                );
                let selection_ring = if node_selected {
                    shape_view(
                        node.key.kind,
                        node.x,
                        node.y,
                        node.radius + 4.0,
                        "none",
                        "hsl(var(--yz-azurite) / 0.45)",
                        "1.5",
                        "none",
                        "ring",
                    )
                } else {
                    view! {}.into_any()
                };
                let search_ring = if matched {
                    shape_view(
                        node.key.kind,
                        node.x,
                        node.y,
                        node.radius + 5.0,
                        "none",
                        "hsl(var(--yz-azurite))",
                        "1.6",
                        "3 3",
                        "search-ring",
                    )
                } else {
                    view! {}.into_any()
                };
                let baseline = node.y + node.radius + 8.0 + 13.0;
                let label_transform =
                    format!("translate({} {baseline}) scale({inv_zoom})", node.x);
                let aria = node_aria_label(node);
                let dom_key = node.key.dom_key();
                let key_click = node.key.clone();
                let key_enter = node.key.clone();
                let key_enter_focus = node.key.clone();
                let key_leave = node.key.clone();
                let key_focus = node.key.clone();
                let key_blur = node.key.clone();
                view! {
                    <g
                        data-node-index=index.to_string()
                        data-node-key=dom_key
                        class="yz-graph-node"
                        opacity=opacity
                        tabindex="0"
                        role="button"
                        aria-label=aria.clone()
                        on:mousedown=move |ev: web_sys::MouseEvent| on_node_down(ev, index)
                        on:click={
                            let key_click = key_click.clone();
                            move |ev: web_sys::MouseEvent| {
                                ev.stop_propagation();
                                if suppress_click.get_value() {
                                    suppress_click.set_value(false);
                                    return;
                                }
                                if selection.get_untracked() == Selection::Node(key_click.clone()) {
                                    selection.set(Selection::None);
                                } else {
                                    selection.set(Selection::Node(key_click.clone()));
                                }
                            }
                        }
                        on:keydown={
                            let key_enter = key_enter.clone();
                            move |ev: web_sys::KeyboardEvent| {
                                if ev.key() == "Enter" || ev.key() == " " {
                                    ev.prevent_default();
                                    ev.stop_propagation();
                                    selection.set(Selection::Node(key_enter.clone()));
                                }
                            }
                        }
                        on:mouseenter={
                            let key_enter_focus = key_enter_focus.clone();
                            move |_| {
                                if drag.get_value().is_none() {
                                    hovered_node.set(Some(key_enter_focus.clone()));
                                }
                            }
                        }
                        on:mouseleave={
                            let key_leave = key_leave.clone();
                            move |_| {
                                if drag.get_value().is_none()
                                    && hovered_node.get_untracked().as_ref() == Some(&key_leave)
                                {
                                    hovered_node.set(None);
                                }
                            }
                        }
                        on:focus={
                            let key_focus = key_focus.clone();
                            move |_| {
                                if drag.get_value().is_none() {
                                    hovered_node.set(Some(key_focus.clone()));
                                }
                            }
                        }
                        on:blur={
                            let key_blur = key_blur.clone();
                            move |_| {
                                if drag.get_value().is_none()
                                    && hovered_node.get_untracked().as_ref() == Some(&key_blur)
                                {
                                    hovered_node.set(None);
                                }
                            }
                        }
                    >
                        <title>{aria.clone()}</title>
                        {selection_ring}
                        {search_ring}
                        {shape}
                        <g
                            data-node-label="true"
                            transform=label_transform
                        >
                            <text
                                class="yz-graph-node-label"
                                x="0"
                                y="0"
                                font-size="13"
                                text-anchor="middle"
                                fill="hsl(var(--yz-ink))"
                                paint-order="stroke"
                                stroke="hsl(var(--yz-surface))"
                                stroke-width="3"
                                stroke-linejoin="round"
                            >
                                {display_label(node)}
                            </text>
                        </g>
                    </g>
                }
            })
            .collect_view();

        view! {
            {edges_view}
            {nodes_view}
        }
        .into_any()
    };

    // <svg> 只创建一次：事件监听绑在稳定节点上，平移/缩放/悬停只更新内部属性与子节点。
    view! {
        <svg
            class="yz-graph-svg"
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
                <marker
                    id="nm-graph-arrow"
                    viewBox="0 0 10 10"
                    refX="9"
                    refY="5"
                    markerWidth="7"
                    markerHeight="7"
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
                fill="transparent"
                data-graph-bg="true"
            ></rect>
            <g transform=move || {
                let current = view.get();
                let (zoom, pan_x, pan_y) = views.with(|vs| {
                    let state = vs.get(current);
                    (state.zoom, state.pan_x, state.pan_y)
                });
                format!("translate({pan_x} {pan_y}) scale({zoom})")
            }>
                {scene}
            </g>
        </svg>
    }
}

// ---------------------------------------------------------------------------
// 图例
// ---------------------------------------------------------------------------

#[component]
pub fn GraphLegend(view: GraphView) -> impl IntoView {
    match view {
        GraphView::Characters => view! {
            <div class="yz-graph-legend" aria-label="图例">
                <span class="yz-graph-legend-item"><span class="yz-graph-dot yz-graph-dot-azurite"></span>"主角"</span>
                <span class="yz-graph-legend-item"><span class="yz-graph-dot yz-graph-dot-azurite-hover"></span>"女主"</span>
                <span class="yz-graph-legend-item"><span class="yz-graph-dot yz-graph-dot-ink-2"></span>"配角"</span>
                <span class="yz-graph-legend-item"><span class="yz-graph-dot yz-graph-dot-ink-3"></span>"路人甲"</span>
                <span class="yz-graph-legend-item"><span class="yz-graph-dot yz-graph-dot-line"></span>"未设定"</span>
                <span class="yz-graph-legend-text">"→ 有向关系；无箭头为互向/对称"</span>
                <span class="yz-graph-legend-text">"同一对多条关系以并行弧线显示"</span>
            </div>
        }
        .into_any(),
        GraphView::Items => view! {
            <div class="yz-graph-legend" aria-label="图例">
                <span class="yz-graph-legend-item"><span class="yz-graph-dot yz-graph-dot-azurite"></span>"角色"</span>
                <span class="yz-graph-legend-item"><span class="yz-graph-swatch-item"></span>"物品"</span>
                <span class="yz-graph-legend-item"><span class="yz-graph-line-swatch yz-graph-line-ink-2"></span>"持有"</span>
                <span class="yz-graph-legend-item"><span class="yz-graph-line-swatch yz-graph-line-ochre"></span>"配对"</span>
                <span class="yz-graph-legend-item"><span class="yz-graph-line-swatch yz-graph-line-ochre"></span>"包含"</span>
                <span class="yz-graph-legend-item"><span class="yz-graph-line-swatch yz-graph-line-ochre"></span>"部件"</span>
                <span class="yz-graph-legend-item"><span class="yz-graph-line-swatch yz-graph-line-ochre"></span>"对立"</span>
                <span class="yz-graph-legend-item"><span class="yz-graph-line-swatch yz-graph-line-ochre"></span>"变形"</span>
                <span class="yz-graph-legend-item"><span class="yz-graph-line-swatch yz-graph-line-ochre"></span>"关联"</span>
            </div>
        }
        .into_any(),
        GraphView::Locations => view! {
            <div class="yz-graph-legend" aria-label="图例">
                <span class="yz-graph-legend-item"><span class="yz-graph-swatch-location"></span>"地点"</span>
                <span class="yz-graph-legend-item"><span class="yz-graph-dot yz-graph-dot-azurite"></span>"角色"</span>
                <span class="yz-graph-legend-item"><span class="yz-graph-line-swatch yz-graph-line-malachite"></span>"位于"</span>
                <span class="yz-graph-legend-item"><span class="yz-graph-line-swatch yz-graph-line-malachite"></span>"邻近"</span>
                <span class="yz-graph-legend-item"><span class="yz-graph-line-swatch yz-graph-line-malachite"></span>"通往"</span>
                <span class="yz-graph-legend-item"><span class="yz-graph-line-swatch yz-graph-line-malachite"></span>"关联"</span>
                <span class="yz-graph-legend-text">"邻近无箭头"</span>
            </div>
        }
        .into_any(),
    }
}

// ---------------------------------------------------------------------------
// 详情侧栏
// ---------------------------------------------------------------------------

fn placeholder_detail() -> AnyView {
    view! {
        <aside class="yz-graph-detail" aria-label="关系详情侧栏">
            <div class="yz-graph-detail-placeholder">"点选节点或关系查看详情"</div>
        </aside>
    }
    .into_any()
}

fn detail_head(title: String, selection: RwSignal<Selection>) -> AnyView {
    view! {
        <div class="yz-graph-detail-head">
            <h3 class="yz-graph-detail-title">{title}</h3>
            <button
                type="button"
                class="yz-graph-link-btn"
                on:click=move |_| selection.set(Selection::None)
            >
                "清除选择"
            </button>
        </div>
    }
    .into_any()
}

fn detail_section(title: &'static str, body: AnyView) -> AnyView {
    view! {
        <section class="yz-graph-detail-section">
            <h4 class="yz-graph-detail-section-title">{title}</h4>
            {body}
        </section>
    }
    .into_any()
}

fn relation_rows_view(rows: Vec<RelationRow>, selection: RwSignal<Selection>) -> AnyView {
    if rows.is_empty() {
        return view! { <div class="yz-graph-empty-line">"暂无关系"</div> }.into_any();
    }
    view! {
        <div class="yz-graph-rel-list">
            {rows
                .into_iter()
                .map(|row| {
                    let edge_id = row.edge_id.clone();
                    let edge_id_key = row.edge_id.clone();
                    let other_key_click = row.other_key.clone();
                    let other_label = row.other_label.clone();
                    let row_aria = format!("{} {} {}", row.arrow, row.label, row.other_label);
                    let description = row
                        .description
                        .as_deref()
                        .map(|text| truncate_chars(text, 60));
                    let chapter = row.chapter.clone();
                    view! {
                        <div
                            class="yz-graph-rel-row"
                            role="button"
                            tabindex="0"
                            aria-label=row_aria
                            on:click={
                                let edge_id = edge_id.clone();
                                move |_| selection.set(Selection::Edge(edge_id.clone()))
                            }
                            on:keydown={
                                let edge_id = edge_id_key.clone();
                                move |ev: web_sys::KeyboardEvent| {
                                    if ev.key() == "Enter" || ev.key() == " " {
                                        ev.prevent_default();
                                        selection.set(Selection::Edge(edge_id.clone()));
                                    }
                                }
                            }
                        >
                            <div class="yz-graph-rel-line">
                                <span class="yz-graph-rel-arrow">{row.arrow}</span>
                                <span class="yz-graph-rel-type">{row.label}</span>
                                <button
                                    type="button"
                                    class="yz-graph-rel-other"
                                    on:click={
                                        let other_key_click = other_key_click.clone();
                                        move |ev: web_sys::MouseEvent| {
                                            ev.stop_propagation();
                                            selection.set(Selection::Node(other_key_click.clone()));
                                        }
                                    }
                                    on:keydown=move |ev: web_sys::KeyboardEvent| {
                                        // 只吞按钮自己的激活键；Esc 等继续冒泡到面板根部。
                                        let key = ev.key();
                                        if key == "Enter" || key == " " {
                                            ev.stop_propagation();
                                        }
                                    }
                                >
                                    {other_label}
                                </button>
                                {chapter.map(|badge| view! { <span class="yz-graph-badge">{badge}</span> })}
                            </div>
                            {description.map(|text| view! { <div class="yz-graph-rel-desc">{text}</div> })}
                        </div>
                    }
                })
                .collect_view()}
        </div>
    }
    .into_any()
}

fn history_view(rows: &[HolderHistoryRow]) -> AnyView {
    if rows.is_empty() {
        return view! { <div class="yz-graph-empty-line">"暂无流转记录"</div> }.into_any();
    }
    view! {
        <ul class="yz-graph-history">
            {rows
                .iter()
                .map(|row| {
                    let text = match &row.chapter {
                        Some(chapter) => {
                            format!("{} · {} — {}", chapter, row.character_name, row.action)
                        }
                        None => format!("{} — {}", row.character_name, row.action),
                    };
                    view! { <li class="yz-graph-history-row">{text}</li> }
                })
                .collect_view()}
        </ul>
    }
    .into_any()
}

fn holders_view(keys: &[NodeKey], nodes: &[GraphNode], selection: RwSignal<Selection>) -> AnyView {
    if keys.is_empty() {
        return view! { <div class="yz-graph-empty-line">"暂无持有者"</div> }.into_any();
    }
    view! {
        <div class="yz-graph-chips">
            {keys
                .iter()
                .map(|key| {
                    let label = nodes
                        .iter()
                        .find(|node| &node.key == key)
                        .map(|node| node.label.clone())
                        .unwrap_or_else(|| key.id.clone());
                    let key_click = key.clone();
                    view! {
                        <button
                            type="button"
                            class="yz-graph-chip"
                            on:click=move |_| selection.set(Selection::Node(key_click.clone()))
                        >
                            {label}
                        </button>
                    }
                })
                .collect_view()}
        </div>
    }
    .into_any()
}

fn node_detail_view(
    node: &GraphNode,
    nodes: &[GraphNode],
    edges: &[GraphEdge],
    selection: RwSignal<Selection>,
) -> AnyView {
    let mut sections: Vec<AnyView> = Vec::new();
    match node.key.kind {
        NodeKind::Character => {
            sections.push(view! {
                <div class="yz-graph-detail-meta">
                    <span class="yz-graph-meta-label">"定位"</span>
                    <span class="yz-graph-tag">{role_label(node.role.as_deref())}</span>
                </div>
            }.into_any());
            if !node.aliases.is_empty() {
                sections.push(detail_section(
                    "别名",
                    view! { <div class="yz-graph-detail-text">{node.aliases.join("、")}</div> }.into_any(),
                ));
            }
            if let Some(bio) = node.bio.as_deref() {
                let bio = truncate_chars(bio, 120);
                sections.push(detail_section(
                    "简介",
                    view! { <div class="yz-graph-detail-text">{bio}</div> }.into_any(),
                ));
            }
            let rows = node_relation_rows(&node.key, nodes, edges);
            sections.push(detail_section("关系", relation_rows_view(rows, selection)));
        }
        NodeKind::Item => {
            sections.push(view! {
                <div class="yz-graph-detail-meta">
                    <span class="yz-graph-meta-label">"类型"</span>
                    <span class="yz-graph-tag">{item_type_label(node.item_type.as_deref())}</span>
                </div>
            }.into_any());
            if let Some(description) = node.description.as_deref() {
                let description = truncate_chars(description, 120);
                sections.push(detail_section(
                    "描述",
                    view! { <div class="yz-graph-detail-text">{description}</div> }.into_any(),
                ));
            }
            sections.push(detail_section(
                "当前持有者",
                holders_view(&node.current_holders, nodes, selection),
            ));
            let rows = node_relation_rows(&node.key, nodes, edges);
            sections.push(detail_section("关系", relation_rows_view(rows, selection)));
            sections.push(detail_section("流转史", history_view(&node.holder_history)));
        }
        NodeKind::Location => {
            sections.push(view! {
                <div class="yz-graph-detail-meta">
                    <span class="yz-graph-tag">"地点"</span>
                </div>
            }.into_any());
            if let Some(world) = node.world.as_deref() {
                sections.push(detail_section(
                    "世界",
                    view! { <div class="yz-graph-detail-text">{world.to_string()}</div> }.into_any(),
                ));
            }
            if let Some(description) = node.description.as_deref() {
                let description = truncate_chars(description, 120);
                sections.push(detail_section(
                    "描述",
                    view! { <div class="yz-graph-detail-text">{description}</div> }.into_any(),
                ));
            }
            let rows = node_relation_rows(&node.key, nodes, edges);
            if rows.is_empty() {
                sections.push(detail_section(
                    "关系",
                    view! { <div class="yz-graph-empty-line">"暂无地点关系"</div> }.into_any(),
                ));
            } else {
                sections.push(detail_section("关系", relation_rows_view(rows, selection)));
            }
        }
    }
    view! {
        <aside class="yz-graph-detail" aria-label="关系详情侧栏">
            {detail_head(node.label.clone(), selection)}
            <div class="yz-graph-detail-body">{sections.into_iter().collect_view()}</div>
        </aside>
    }
    .into_any()
}

fn edge_detail_view(
    edge: &GraphEdge,
    nodes: &[GraphNode],
    edges: &[GraphEdge],
    selection: RwSignal<Selection>,
) -> AnyView {
    let mut sections: Vec<AnyView> = Vec::new();
    sections.push(detail_section(
        "关系",
        view! { <div class="yz-graph-detail-text">{edge_reading(edge, nodes)}</div> }.into_any(),
    ));
    sections.push(detail_section(
        "类型",
        view! { <div class="yz-graph-detail-text">{edge.label.clone()}</div> }.into_any(),
    ));
    if let Some(description) = edge.description.as_deref() {
        let description = truncate_chars(description, 60);
        sections.push(detail_section(
            "说明",
            view! { <div class="yz-graph-detail-text">{description}</div> }.into_any(),
        ));
    }
    if let Some(chapter) = edge.chapter_text() {
        sections.push(detail_section(
            "章节",
            view! { <div><span class="yz-graph-badge">{chapter}</span></div> }.into_any(),
        ));
    }
    let pair = pair_edges(&edge.id, nodes, edges);
    let pair_view = view! {
        <div class="yz-graph-pair-list">
            {pair
                .into_iter()
                .map(|candidate| {
                    let reading = edge_reading(candidate, nodes);
                    let label = candidate.label.clone();
                    let candidate_id = candidate.id.clone();
                    let active = candidate.id == edge.id;
                    let class = if active {
                        "yz-graph-pair-row is-active"
                    } else {
                        "yz-graph-pair-row"
                    };
                    view! {
                        <button
                            type="button"
                            class=class
                            on:click={
                                let candidate_id = candidate_id.clone();
                                move |_| selection.set(Selection::Edge(candidate_id.clone()))
                            }
                        >
                            {format!("{reading} · {label}")}
                        </button>
                    }
                })
                .collect_view()}
        </div>
    }
    .into_any();
    sections.push(detail_section("同一对节点的全部关系", pair_view));

    if edge.kind == EdgeKind::Hold {
        let item_node = [nodes.get(edge.source), nodes.get(edge.target)]
            .into_iter()
            .flatten()
            .find(|node| node.key.kind == NodeKind::Item);
        if let Some(item_node) = item_node {
            sections.push(detail_section(
                "流转史",
                history_view(&item_node.holder_history),
            ));
        }
    }

    view! {
        <aside class="yz-graph-detail" aria-label="关系详情侧栏">
            {detail_head("关系详情".to_string(), selection)}
            <div class="yz-graph-detail-body">{sections.into_iter().collect_view()}</div>
        </aside>
    }
    .into_any()
}

#[component]
pub fn GraphDetail(
    view: RwSignal<GraphView>,
    views: RwSignal<ViewStates>,
    selection: RwSignal<Selection>,
) -> impl IntoView {
    let content = move || {
        let current = view.get();
        let selection_now = selection.get();
        let (nodes, edges) = views.with(|vs| {
            let state = vs.get(current);
            (state.nodes.clone(), state.edges.clone())
        });
        match selection_now {
            Selection::None => placeholder_detail(),
            Selection::Node(key) => {
                let Some(node) = nodes.iter().find(|node| node.key == key) else {
                    return placeholder_detail();
                };
                node_detail_view(node, &nodes, &edges, selection)
            }
            Selection::Edge(id) => {
                let Some(edge) = edges.iter().find(|edge| edge.id == id) else {
                    return placeholder_detail();
                };
                edge_detail_view(edge, &nodes, &edges, selection)
            }
        }
    };
    view! { {content} }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::graph::model::{build_character_graph, Character, CharacterRelation};

    // P2-2：A→B 与 B→A 两条有向关系（同对多关系）法向必须按无序节点对统一，
    // 两条弧线的控制点/标签不能重合，且都不等于直线中点。
    #[test]
    fn reverse_direction_parallel_edges_do_not_overlap() {
        let mut a = Character { id: "a".into(), name: "甲".into(), ..Default::default() };
        a.relations.push(CharacterRelation {
            target_id: "b".into(),
            rel_type: "师徒".into(),
            direction: Some("from".into()),
            ..Default::default()
        });
        let mut b = Character { id: "b".into(), name: "乙".into(), ..Default::default() };
        b.relations.push(CharacterRelation {
            target_id: "a".into(),
            rel_type: "宿敌".into(),
            direction: Some("from".into()),
            ..Default::default()
        });
        let (mut nodes, edges) = build_character_graph(&[a, b]);
        assert_eq!(edges.len(), 2);
        assert_eq!(edges.iter().filter(|e| e.parallel_count == 2).count(), 2);
        // 一条 A→B，一条 B→A（方向相反）。
        assert!(edges.iter().any(|e| e.source == 0 && e.target == 1));
        assert!(edges.iter().any(|e| e.source == 1 && e.target == 0));
        nodes[0].x = 0.0;
        nodes[0].y = 0.0;
        nodes[1].x = 200.0;
        nodes[1].y = 0.0;

        let geoms: Vec<EdgeGeom> = edges
            .iter()
            .map(|edge| edge_geometry(edge, &nodes).expect("geometry"))
            .collect();
        let mid_y = 0.0;
        for geom in &geoms {
            assert!(geom.curve.is_some(), "parallel edges must curve");
            assert!(
                (geom.label.1 - mid_y).abs() > 1.0,
                "label must not sit on the straight midpoint"
            );
            assert!(
                (geom.label.0 - 100.0).abs() > 1.0,
                "label must not sit on the straight midpoint"
            );
        }
        let (c0, c1) = (geoms[0].curve.unwrap(), geoms[1].curve.unwrap());
        assert!(
            (c0.0 - c1.0).abs() + (c0.1 - c1.1).abs() > 1.0,
            "controls must differ: {c0:?} vs {c1:?}"
        );
        let (l0, l1) = (geoms[0].label, geoms[1].label);
        assert!(
            (l0.0 - l1.0).abs() + (l0.1 - l1.1).abs() > 1.0,
            "labels must differ: {l0:?} vs {l1:?}"
        );
        // 两条弧线分居直线两侧（法向统一后 offset 符号相反）。
        assert!(l0.1 * l1.1 < 0.0, "labels should be on opposite sides: {l0:?} vs {l1:?}");
    }
}
