//! 关系图（对应 React 版 `knowledge/RelationGraph.tsx`）。
//!
//! 不引 xyflow / d3：节点用 SVG `<circle>`，边用 `<line>`，位置由极简
//! 力导向迭代（斥力 + 弹簧 + 向心）在浏览器里算。规模是单项目角色量级
//! （几十个），一次迭代 O(n²) 完全够用。
//!
//! 交互：拖拽节点、点击选中、邻接高亮、平移/滚轮缩放/适配、重置布局、图例。

use std::collections::HashMap;

use leptos::prelude::*;
use serde::Deserialize;
use wasm_bindgen::{JsCast, JsValue};

use crate::components::{EmptyState, ErrorBanner, Spinner};
use crate::services::{api_get, set_current_project_id, ApiError};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Character {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    relations: Vec<Relation>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Relation {
    #[serde(default)]
    target_id: String,
    #[serde(default, rename = "type")]
    kind: String,
    /// `mutual`（对称）/ `from`（owner → target）/ `to`（target → owner）。
    #[serde(default)]
    direction: String,
}

#[derive(Debug, Clone, PartialEq)]
struct Node {
    id: String,
    label: String,
    role: Option<String>,
    aliases: Vec<String>,
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
}

#[derive(Debug, Clone, PartialEq)]
struct Edge {
    source: usize,
    target: usize,
    label: String,
    arrow_source: bool,
    arrow_target: bool,
}

#[derive(Default)]
struct EdgeAccum {
    labels: Vec<String>,
    arrow_source: bool,
    arrow_target: bool,
}

const WIDTH: f64 = 900.0;
const HEIGHT: f64 = 560.0;

async fn load(project_id: &str) -> Result<Vec<Character>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_get(&format!("/characters/projects/{project_id}")).await
}

/// 内容签名：角色数量不变但改名、改定位或改关系时也要刷新关系图。
fn signature(characters: &[Character]) -> String {
    let mut out = String::new();
    for c in characters {
        out.push_str(&c.id);
        out.push('|');
        out.push_str(&c.name);
        out.push('|');
        out.push_str(c.role.as_deref().unwrap_or(""));
        out.push('|');
        for r in &c.relations {
            out.push_str(&r.target_id);
            out.push(':');
            out.push_str(&r.kind);
            out.push(':');
            out.push_str(&r.direction);
            out.push(',');
        }
        out.push('\n');
    }
    out
}

fn build_graph(
    characters: &[Character],
    prev_positions: &HashMap<String, (f64, f64)>,
) -> (Vec<Node>, Vec<Edge>) {
    let mut nodes: Vec<Node> = characters
        .iter()
        .enumerate()
        .map(|(index, c)| {
            let angle = (index as f64) / (characters.len().max(1) as f64) * std::f64::consts::TAU;
            let (x, y) = prev_positions
                .get(&c.id)
                .copied()
                .unwrap_or_else(|| (WIDTH / 2.0 + angle.cos() * 160.0, HEIGHT / 2.0 + angle.sin() * 160.0));
            Node {
                id: c.id.clone(),
                label: if c.name.trim().is_empty() { "未命名".into() } else { c.name.clone() },
                role: c.role.clone(),
                aliases: c.aliases.clone(),
                x,
                y,
                vx: 0.0,
                vy: 0.0,
            }
        })
        .collect();

    let index_of: HashMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();

    // 同一对角色可能有多条关系（如师徒 + 敌对），按无序 pair 聚合为一条边，
    // 标签合并展示；有向关系按方向在对应端加箭头，互向/对称关系不加箭头。
    let mut pairs: HashMap<(usize, usize), EdgeAccum> = HashMap::new();
    for (i, c) in characters.iter().enumerate() {
        for rel in &c.relations {
            let Some(&j) = index_of.get(rel.target_id.as_str()) else { continue };
            if i == j {
                continue;
            }
            let kind = if rel.kind.trim().is_empty() { "关系".to_string() } else { rel.kind.trim().to_string() };
            let key = if i < j { (i, j) } else { (j, i) };
            let acc = pairs.entry(key).or_default();
            if !acc.labels.iter().any(|label| label == &kind) {
                acc.labels.push(kind);
            }
            match rel.direction.as_str() {
                "from" => {
                    // owner(i) → target(j)
                    if i < j {
                        acc.arrow_target = true;
                    } else {
                        acc.arrow_source = true;
                    }
                }
                "to" => {
                    // target(j) → owner(i)
                    if i < j {
                        acc.arrow_source = true;
                    } else {
                        acc.arrow_target = true;
                    }
                }
                _ => {}
            }
        }
    }
    let mut edges: Vec<Edge> = pairs
        .into_iter()
        .map(|((source, target), acc)| Edge {
            source,
            target,
            label: acc.labels.join(" / "),
            arrow_source: acc.arrow_source,
            arrow_target: acc.arrow_target,
        })
        .collect();
    edges.sort_by_key(|edge| (edge.source, edge.target));

    nodes.shrink_to_fit();
    (nodes, edges)
}

/// 一次力导向迭代。
fn step(nodes: &mut [Node], edges: &[Edge]) {
    let n = nodes.len();
    if n == 0 {
        return;
    }
    const REPULSION: f64 = 9000.0;
    const SPRING: f64 = 0.012;
    const REST: f64 = 130.0;
    const CENTER: f64 = 0.004;
    const DAMPING: f64 = 0.86;

    // 斥力
    for i in 0..n {
        for j in (i + 1)..n {
            let dx = nodes[j].x - nodes[i].x;
            let dy = nodes[j].y - nodes[i].y;
            let dist2 = (dx * dx + dy * dy).max(1.0);
            let dist = dist2.sqrt();
            let force = REPULSION / dist2;
            let fx = dx / dist * force;
            let fy = dy / dist * force;
            nodes[i].vx -= fx;
            nodes[i].vy -= fy;
            nodes[j].vx += fx;
            nodes[j].vy += fy;
        }
    }
    // 弹簧
    for edge in edges {
        let dx = nodes[edge.target].x - nodes[edge.source].x;
        let dy = nodes[edge.target].y - nodes[edge.source].y;
        let dist = (dx * dx + dy * dy).sqrt().max(1.0);
        let force = (dist - REST) * SPRING;
        let fx = dx / dist * force;
        let fy = dy / dist * force;
        nodes[edge.source].vx += fx;
        nodes[edge.source].vy += fy;
        nodes[edge.target].vx -= fx;
        nodes[edge.target].vy -= fy;
    }
    // 向心 + 阻尼 + 边界
    for node in nodes.iter_mut() {
        node.vx += (WIDTH / 2.0 - node.x) * CENTER;
        node.vy += (HEIGHT / 2.0 - node.y) * CENTER;
        node.vx *= DAMPING;
        node.vy *= DAMPING;
        node.x = (node.x + node.vx).clamp(40.0, WIDTH - 40.0);
        node.y = (node.y + node.vy).clamp(40.0, HEIGHT - 40.0);
    }
}

/// 角色定位 → 展示名（与后端 / 角色面板枚举一致）。
fn role_label(role: Option<&str>) -> &'static str {
    match role {
        Some("protagonist") => "主角",
        Some("femaleLead") => "女主",
        Some("supporting") => "配角",
        Some("minor") => "路人甲",
        _ => "未设定",
    }
}

/// 角色定位 → 视觉 token 颜色（绢本设色：石青 + 墨阶，不用彩虹色）。
fn role_color(role: Option<&str>) -> &'static str {
    match role {
        Some("protagonist") => "hsl(var(--yz-azurite))",
        Some("femaleLead") => "hsl(var(--yz-azurite-500))",
        Some("supporting") => "hsl(var(--yz-ink-2))",
        Some("minor") => "hsl(var(--yz-ink-3))",
        _ => "hsl(var(--yz-line-strong))",
    }
}

/// 角色定位 → 节点半径（主角更大，配角/路人更小，辅助区分层级）。
fn role_radius(role: Option<&str>) -> f64 {
    match role {
        Some("protagonist") => 17.0,
        Some("femaleLead") => 15.0,
        Some("supporting") => 13.0,
        Some("minor") => 11.0,
        _ => 12.0,
    }
}

/// 屏幕坐标 → SVG viewBox 坐标（经 getScreenCTM 逆矩阵，兼容缩放/平移）。
fn client_to_svg(svg: &web_sys::Element, client_x: f64, client_y: f64) -> Option<(f64, f64)> {
    let ctm_fn = js_sys::Reflect::get(svg, &JsValue::from_str("getScreenCTM")).ok()?;
    let ctm_fn = ctm_fn.dyn_ref::<js_sys::Function>()?;
    let ctm = ctm_fn.call0(svg).ok()?;
    if ctm.is_null() || ctm.is_undefined() {
        return None;
    }
    let inv_fn = js_sys::Reflect::get(&ctm, &JsValue::from_str("inverse")).ok()?;
    let inv_fn = inv_fn.dyn_ref::<js_sys::Function>()?;
    let inv = inv_fn.call0(&ctm).ok()?;
    let num = |key: &str| {
        js_sys::Reflect::get(&inv, &JsValue::from_str(key))
            .ok()
            .and_then(|value| value.as_f64())
    };
    let (a, b, c, d, e, f) = (
        num("a")?,
        num("b")?,
        num("c")?,
        num("d")?,
        num("e")?,
        num("f")?,
    );
    Some((a * client_x + c * client_y + e, b * client_x + d * client_y + f))
}

/// 拖拽过程中直接改 DOM（只动被拖节点与相连边），不触发整张图的响应式重渲染。
fn update_drag_dom(svg: &web_sys::Element, index: usize, x: f64, y: f64, snapshot: &[Node]) {
    let node_sel = format!("[data-node-index='{index}']");
    if let Ok(Some(group)) = svg.query_selector(&node_sel) {
        if let Ok(Some(circle)) = group.query_selector("circle") {
            let _ = circle.set_attribute("cx", &x.to_string());
            let _ = circle.set_attribute("cy", &y.to_string());
        }
        if let Ok(Some(text)) = group.query_selector("text") {
            let _ = text.set_attribute("x", &x.to_string());
            let _ = text.set_attribute("y", &(y + 30.0).to_string());
        }
    }

    let edge_sel = format!(
        "[data-edge-group][data-edge-source='{index}'], [data-edge-group][data-edge-target='{index}']"
    );
    if let Ok(list) = svg.query_selector_all(&edge_sel) {
        for i in 0..list.length() {
            let Some(node) = list.item(i) else { continue };
            let Ok(group) = node.dyn_into::<web_sys::Element>() else { continue };
            let parse = |name: &str| {
                group
                    .get_attribute(name)
                    .and_then(|value| value.parse::<usize>().ok())
            };
            let (Some(source), Some(target)) = (parse("data-edge-source"), parse("data-edge-target")) else {
                continue;
            };
            let point = |idx: usize| -> Option<(f64, f64)> {
                if idx == index {
                    Some((x, y))
                } else {
                    snapshot.get(idx).map(|n| (n.x, n.y))
                }
            };
            let (Some((x1, y1)), Some((x2, y2))) = (point(source), point(target)) else {
                continue;
            };
            if let Ok(Some(line)) = group.query_selector("line") {
                let _ = line.set_attribute("x1", &x1.to_string());
                let _ = line.set_attribute("y1", &y1.to_string());
                let _ = line.set_attribute("x2", &x2.to_string());
                let _ = line.set_attribute("y2", &y2.to_string());
            }
            if let Ok(Some(text)) = group.query_selector("text") {
                let _ = text.set_attribute("x", &((x1 + x2) / 2.0).to_string());
                let _ = text.set_attribute("y", &((y1 + y2) / 2.0).to_string());
            }
        }
    }
}

#[component]
pub fn RelationGraphPanel(project_id: String) -> impl IntoView {
    let project_id = StoredValue::new(project_id);
    let refresh = RwSignal::new(0u32);

    // 角色在别处被新建/编辑/合并后，派发 nm:entities-changed 刷新关系图。
    {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "nm:entities-changed",
            move |ev| {
                let ev: web_sys::CustomEvent = ev.unchecked_into();
                let changed = js_sys::Reflect::get(
                    &ev.detail(),
                    &JsValue::from_str("kind"),
                )
                .ok()
                .and_then(|value| value.as_string());
                if changed.as_deref().map_or(true, |value| value == "characters") {
                    refresh.update(|n| *n += 1);
                }
            },
        );
        on_cleanup(move || listener.remove());
    }

    let characters = LocalResource::new(move || {
        let _ = refresh.get();
        let pid = project_id.get_value();
        async move { load(&pid).await }
    });

    let nodes = RwSignal::new(Vec::<Node>::new());
    let edges = RwSignal::new(Vec::<Edge>::new());
    let selected = RwSignal::new(None::<String>);
    let hovered = RwSignal::new(None::<String>);
    let zoom = RwSignal::new(1.0f64);
    let pan_x = RwSignal::new(0.0f64);
    let pan_y = RwSignal::new(0.0f64);
    let last_signature = StoredValue::new(String::new());
    // 拖拽 / 平移状态用 StoredValue（视图闭包要求 Send + Sync，不能放 Rc<RefCell>）。
    let dragging = StoredValue::new(None::<usize>);
    let drag_pos = StoredValue::new(None::<(f64, f64)>);
    // (起始 SVG 坐标, 起始 pan_x, 起始 pan_y)
    let panning = StoredValue::new(None::<(f64, f64, f64, f64)>);

    // 数据到达或内容变化后重建图；同 id 节点保留原位置，避免刷新时布局跳动。
    Effect::new(move |_| {
        if let Some(Ok(list)) = characters.get() {
            let sig = signature(&list);
            if last_signature.get_value() == sig {
                return;
            }
            last_signature.set_value(sig);
            let prev = nodes.get_untracked();
            let prev_positions: HashMap<String, (f64, f64)> = prev
                .iter()
                .map(|node| (node.id.clone(), (node.x, node.y)))
                .collect();
            let same_nodes = prev.len() == list.len()
                && list.iter().all(|c| prev_positions.contains_key(&c.id));
            let (mut next_nodes, next_edges) = build_graph(&list, &prev_positions);
            if !same_nodes {
                for _ in 0..220 {
                    step(&mut next_nodes, &next_edges);
                }
            }
            let alive: Vec<&str> = next_nodes.iter().map(|n| n.id.as_str()).collect();
            if let Some(id) = selected.get_untracked() {
                if !alive.contains(&id.as_str()) {
                    selected.set(None);
                }
            }
            if let Some(id) = hovered.get_untracked() {
                if !alive.contains(&id.as_str()) {
                    hovered.set(None);
                }
            }
            nodes.set(next_nodes);
            edges.set(next_edges);
        }
    });

    let on_node_down = move |ev: web_sys::MouseEvent, index: usize| {
        ev.stop_propagation();
        dragging.set_value(Some(index));
        drag_pos.set_value(None);
    };

    let on_move = move |ev: web_sys::MouseEvent| {
        let Some(target) = ev.current_target() else { return };
        let Some(svg) = target.dyn_ref::<web_sys::Element>() else { return };
        let Some((sx, sy)) = client_to_svg(svg, ev.client_x() as f64, ev.client_y() as f64) else {
            return;
        };

        if let Some(index) = dragging.get_value() {
            // 指针坐标是 SVG viewBox 坐标，需要先反算到 <g transform> 内的世界坐标，
            // 这样缩放/平移后拖拽仍能跟手（节点中心贴合指针）。
            let scale = zoom.get_untracked();
            let tx = pan_x.get_untracked() + WIDTH / 2.0 * (1.0 - scale);
            let ty = pan_y.get_untracked() + HEIGHT / 2.0 * (1.0 - scale);
            let x = ((sx - tx) / scale).clamp(40.0, WIDTH - 40.0);
            let y = ((sy - ty) / scale).clamp(40.0, HEIGHT - 40.0);
            drag_pos.set_value(Some((x, y)));
            let snapshot = nodes.get_untracked();
            update_drag_dom(svg, index, x, y, &snapshot);
            return;
        }
        if let Some((start_x, start_y, start_pan_x, start_pan_y)) = panning.get_value() {
            pan_x.set(start_pan_x + (sx - start_x));
            pan_y.set(start_pan_y + (sy - start_y));
        }
    };

    let on_up = move |_| {
        if let Some(index) = dragging.get_value() {
            if let Some((x, y)) = drag_pos.get_value() {
                nodes.update(|list| {
                    if let Some(node) = list.get_mut(index) {
                        node.x = x;
                        node.y = y;
                        node.vx = 0.0;
                        node.vy = 0.0;
                    }
                });
            }
        }
        dragging.set_value(None);
        drag_pos.set_value(None);
        panning.set_value(None);
    };

    let on_background_down = move |ev: web_sys::MouseEvent| {
        if dragging.get_value().is_some() {
            return;
        }
        let Some(target) = ev.current_target() else { return };
        let Some(svg) = target.dyn_ref::<web_sys::Element>() else { return };
        let Some((sx, sy)) = client_to_svg(svg, ev.client_x() as f64, ev.client_y() as f64) else {
            return;
        };
        panning.set_value(Some((sx, sy, pan_x.get_untracked(), pan_y.get_untracked())));
    };

    let on_wheel = move |ev: web_sys::WheelEvent| {
        ev.prevent_default();
        let Some(target) = ev.current_target() else { return };
        let Some(svg) = target.dyn_ref::<web_sys::Element>() else { return };
        let Some((sx, sy)) = client_to_svg(svg, ev.client_x() as f64, ev.client_y() as f64) else {
            return;
        };
        let old_scale = zoom.get_untracked();
        let factor = if ev.delta_y() < 0.0 { 1.1 } else { 0.9 };
        let new_scale = (old_scale * factor).clamp(0.5, 3.0);
        if (new_scale - old_scale).abs() < f64::EPSILON {
            return;
        }
        let old_pan_x = pan_x.get_untracked();
        let old_pan_y = pan_y.get_untracked();
        let old_tx = old_pan_x + WIDTH / 2.0 * (1.0 - old_scale);
        let old_ty = old_pan_y + HEIGHT / 2.0 * (1.0 - old_scale);
        let world_x = (sx - old_tx) / old_scale;
        let world_y = (sy - old_ty) / old_scale;
        let new_tx = sx - new_scale * world_x;
        let new_ty = sy - new_scale * world_y;
        zoom.set(new_scale);
        pan_x.set(new_tx - WIDTH / 2.0 * (1.0 - new_scale));
        pan_y.set(new_ty - HEIGHT / 2.0 * (1.0 - new_scale));
    };

    let fit_view = move |_| {
        let list = nodes.get_untracked();
        if list.is_empty() {
            zoom.set(1.0);
            pan_x.set(0.0);
            pan_y.set(0.0);
            return;
        }
        let (mut min_x, mut max_x, mut min_y, mut max_y) =
            (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for node in &list {
            min_x = min_x.min(node.x - 48.0);
            max_x = max_x.max(node.x + 48.0);
            min_y = min_y.min(node.y - 40.0);
            max_y = max_y.max(node.y + 44.0);
        }
        let width = (max_x - min_x).max(1.0);
        let height = (max_y - min_y).max(1.0);
        let scale = (WIDTH / width).min(HEIGHT / height).clamp(0.5, 3.0);
        let center_x = (min_x + max_x) / 2.0;
        let center_y = (min_y + max_y) / 2.0;
        let tx = WIDTH / 2.0 - scale * center_x;
        let ty = HEIGHT / 2.0 - scale * center_y;
        zoom.set(scale);
        pan_x.set(tx - WIDTH / 2.0 * (1.0 - scale));
        pan_y.set(ty - HEIGHT / 2.0 * (1.0 - scale));
    };

    let reset_layout = move |_| {
        let Some(Ok(list)) = characters.get_untracked() else {
            return;
        };
        let (mut next_nodes, next_edges) = build_graph(&list, &HashMap::new());
        for _ in 0..220 {
            step(&mut next_nodes, &next_edges);
        }
        nodes.set(next_nodes);
        edges.set(next_edges);
        zoom.set(1.0);
        pan_x.set(0.0);
        pan_y.set(0.0);
    };

    view! {
        <div class="space-y-3">
            <div class="nm-display-head">
                <h2 class="nm-display-title">"关系图"</h2>
                <span class="nm-panel-count">
                    {move || format!("{} 个节点 · {} 条关系", nodes.get().len(), edges.get().len())}
                </span>
                <div class="ml-auto flex items-center gap-1">
                    <button
                        type="button"
                        class="rounded border border-border px-2 py-1 text-xs"
                        title="适配画布"
                        on:click=fit_view
                    >
                        "适配"
                    </button>
                    <button
                        type="button"
                        class="rounded border border-border px-2 py-1 text-xs"
                        title="重置布局与缩放"
                        on:click=reset_layout
                    >
                        "重置布局"
                    </button>
                    <button
                        type="button"
                        class="rounded border border-border px-2 py-1 text-xs"
                        aria-label="缩小"
                        on:click=move |_| zoom.update(|z| *z = (*z - 0.1).max(0.5))
                    >
                        "－"
                    </button>
                    <span class="w-10 text-center text-xs tabular-nums">
                        {move || format!("{:.0}%", zoom.get() * 100.0)}
                    </span>
                    <button
                        type="button"
                        class="rounded border border-border px-2 py-1 text-xs"
                        aria-label="放大"
                        on:click=move |_| zoom.update(|z| *z = (*z + 0.1).min(3.0))
                    >
                        "＋"
                    </button>
                </div>
            </div>

            {move || match characters.get() {
                None => view! { <Spinner/> }.into_any(),
                Some(Err(err)) => view! { <ErrorBanner error=err/> }.into_any(),
                Some(Ok(list)) if list.is_empty() => view! {
                    <EmptyState title="还没有角色".to_string() hint="先在「角色」页签创建角色与关系".to_string()/>
                }.into_any(),
                Some(Ok(_)) => {
                    let scale = zoom.get();
                    let tx = pan_x.get() + WIDTH / 2.0 * (1.0 - scale);
                    let ty = pan_y.get() + HEIGHT / 2.0 * (1.0 - scale);
                    let node_list = nodes.get();
                    let edge_list = edges.get();
                    let selected_id = selected.get();
                    let hovered_id = hovered.get();
                    let focus_id = hovered_id.clone().or_else(|| selected_id.clone());

                    // 选中/悬停节点的 1 跳邻居集合，用于邻接高亮。
                    let mut neighbors = std::collections::HashSet::<String>::new();
                    if let Some(focus) = focus_id.as_deref() {
                        neighbors.insert(focus.to_string());
                        for edge in &edge_list {
                            let a = &node_list[edge.source];
                            let b = &node_list[edge.target];
                            if a.id == focus {
                                neighbors.insert(b.id.clone());
                            } else if b.id == focus {
                                neighbors.insert(a.id.clone());
                            }
                        }
                    }
                    let has_focus = focus_id.is_some();

                    view! {
                        <div class="flex flex-wrap items-center gap-x-4 gap-y-1 px-1 text-xs text-muted-foreground">
                            {[
                                ("protagonist", "主角"),
                                ("femaleLead", "女主"),
                                ("supporting", "配角"),
                                ("minor", "路人甲"),
                            ]
                            .into_iter()
                            .map(|(role, label)| {
                                view! {
                                    <span class="inline-flex items-center gap-1.5">
                                        <span
                                            class="inline-block h-2.5 w-2.5 rounded-full"
                                            style=format!("background:{}", role_color(Some(role)))
                                        ></span>
                                        {label}
                                    </span>
                                }
                            })
                            .collect_view()}
                            <span class="inline-flex items-center gap-1.5">
                                <span>"→ 有向关系；无箭头为互向/对称"</span>
                            </span>
                        </div>

                        <div class="overflow-hidden rounded-xl border border-border bg-card">
                            <svg
                                viewBox=format!("0 0 {WIDTH} {HEIGHT}")
                                class="h-auto w-full select-none cursor-grab active:cursor-grabbing"
                                on:mousedown=on_background_down
                                on:mousemove=on_move
                                on:mouseup=on_up
                                on:mouseleave=on_up
                                on:wheel=on_wheel
                            >
                                <defs>
                                    <marker
                                        id="nm-graph-arrow"
                                        viewBox="0 0 10 10"
                                        refX="9"
                                        refY="5"
                                        markerWidth="6"
                                        markerHeight="6"
                                        orient="auto-start-reverse"
                                    >
                                        <path d="M0,0 L10,5 L0,10 z" fill="hsl(var(--yz-line-strong))"></path>
                                    </marker>
                                </defs>
                                <rect
                                    x="0"
                                    y="0"
                                    width=WIDTH.to_string()
                                    height=HEIGHT.to_string()
                                    fill="transparent"
                                    data-graph-bg="true"
                                    on:click=move |_| {
                                        selected.set(None);
                                        hovered.set(None);
                                    }
                                ></rect>
                                <g transform=format!("translate({tx} {ty}) scale({scale})")>
                                    {edge_list.iter().map(|edge| {
                                        let a = &node_list[edge.source];
                                        let b = &node_list[edge.target];
                                        let mx = (a.x + b.x) / 2.0;
                                        let my = (a.y + b.y) / 2.0;
                                        let active = match focus_id.as_deref() {
                                            Some(focus) => a.id == focus || b.id == focus,
                                            None => false,
                                        };
                                        let dimmed = has_focus && !active;
                                        let opacity = if dimmed { "0.16" } else { "1" };
                                        let stroke = if active {
                                            "hsl(var(--yz-azurite))"
                                        } else {
                                            "hsl(var(--yz-line-strong))"
                                        };
                                        view! {
                                            <g
                                                data-edge-group="true"
                                                data-edge-source=edge.source.to_string()
                                                data-edge-target=edge.target.to_string()
                                                opacity=opacity
                                            >
                                                <line
                                                    x1=a.x.to_string() y1=a.y.to_string()
                                                    x2=b.x.to_string() y2=b.y.to_string()
                                                    stroke=stroke
                                                    stroke-width=if active { "1.6" } else { "1" }
                                                    marker-start=if edge.arrow_source { "url(#nm-graph-arrow)" } else { "none" }
                                                    marker-end=if edge.arrow_target { "url(#nm-graph-arrow)" } else { "none" }
                                                ></line>
                                                <text
                                                    x=mx.to_string() y=my.to_string()
                                                    font-size="12" text-anchor="middle"
                                                    fill="hsl(var(--yz-ink-2))"
                                                    paint-order="stroke"
                                                    stroke="hsl(var(--yz-surface))"
                                                    stroke-width="3"
                                                    stroke-linejoin="round"
                                                >
                                                    {edge.label.clone()}
                                                </text>
                                            </g>
                                        }
                                    }).collect_view()}
                                    {node_list.iter().enumerate().map(|(index, node)| {
                                        let active = selected_id.as_deref() == Some(node.id.as_str());
                                        let is_hovered = hovered_id.as_deref() == Some(node.id.as_str());
                                        let focused = focus_id.as_deref() == Some(node.id.as_str());
                                        let in_neighborhood = !has_focus || neighbors.contains(&node.id);
                                        let dimmed = has_focus && !in_neighborhood;
                                        let opacity = if dimmed { "0.22" } else { "1" };
                                        let radius = role_radius(node.role.as_deref())
                                            + if active || is_hovered { 2.0 } else { 0.0 };
                                        let color = role_color(node.role.as_deref());
                                        let label = format!(
                                            "{}（{}）",
                                            node.label,
                                            role_label(node.role.as_deref())
                                        );
                                        let aria_label = label.clone();
                                        let node_id = node.id.clone();
                                        let node_label = node.label.clone();
                                        let node_x = node.x.to_string();
                                        let node_y = node.y.to_string();
                                        let label_y = (node.y + 30.0).to_string();
                                        let on_down = on_node_down;
                                        view! {
                                            <g
                                                data-node-index=index.to_string()
                                                class="cursor-pointer outline-none"
                                                opacity=opacity
                                                tabindex="0"
                                                role="button"
                                                aria-label=aria_label
                                                on:mousedown=move |ev| on_down(ev, index)
                                                on:mouseenter={
                                                    let node_id = node_id.clone();
                                                    move |_| {
                                                        // 拖拽中不触发响应式重渲染，否则会用未提交的旧坐标覆盖 DOM。
                                                        if dragging.get_value().is_none() {
                                                            hovered.set(Some(node_id.clone()));
                                                        }
                                                    }
                                                }
                                                on:mouseleave={
                                                    let node_id = node_id.clone();
                                                    move |_| {
                                                        if dragging.get_value().is_none()
                                                            && hovered.get_untracked().as_deref() == Some(node_id.as_str())
                                                        {
                                                            hovered.set(None);
                                                        }
                                                    }
                                                }
                                                on:focus={
                                                    let node_id = node_id.clone();
                                                    move |_| {
                                                        if dragging.get_value().is_none() {
                                                            hovered.set(Some(node_id.clone()));
                                                        }
                                                    }
                                                }
                                                on:blur={
                                                    let node_id = node_id.clone();
                                                    move |_| {
                                                        if dragging.get_value().is_none()
                                                            && hovered.get_untracked().as_deref() == Some(node_id.as_str())
                                                        {
                                                            hovered.set(None);
                                                        }
                                                    }
                                                }
                                                on:click={
                                                    let node_id = node_id.clone();
                                                    move |_| {
                                                        if selected.get_untracked().as_deref() == Some(node_id.as_str()) {
                                                            selected.set(None);
                                                        } else {
                                                            selected.set(Some(node_id.clone()));
                                                        }
                                                    }
                                                }
                                                on:keydown={
                                                    let node_id = node_id.clone();
                                                    move |ev: web_sys::KeyboardEvent| {
                                                        if ev.key() == "Enter" || ev.key() == " " {
                                                            ev.prevent_default();
                                                            selected.set(Some(node_id.clone()));
                                                        }
                                                    }
                                                }
                                            >
                                                <title>{label}</title>
                                                <circle
                                                    cx=node_x.clone() cy=node_y.clone()
                                                    r=radius.to_string()
                                                    fill=color
                                                    stroke=if active || focused {
                                                        "hsl(var(--yz-azurite))"
                                                    } else {
                                                        "hsl(var(--yz-line-strong))"
                                                    }
                                                    stroke-width=if active { "2.5" } else { "1" }
                                                ></circle>
                                                <text
                                                    x=node_x y=label_y
                                                    font-size="12" text-anchor="middle"
                                                    fill="hsl(var(--yz-ink))"
                                                    paint-order="stroke"
                                                    stroke="hsl(var(--yz-surface))"
                                                    stroke-width="3"
                                                    stroke-linejoin="round"
                                                >
                                                    {node_label}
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
                                    let node_list = nodes.get();
                                    let Some(node) = node_list.iter().find(|n| n.id == id) else {
                                        return String::new();
                                    };
                                    let mut lines = vec![format!(
                                        "{}（{}）",
                                        node.label,
                                        role_label(node.role.as_deref())
                                    )];
                                    if !node.aliases.is_empty() {
                                        lines.push(format!("别名：{}", node.aliases.join("、")));
                                    }
                                    let mut relations = Vec::new();
                                    for edge in edges.get() {
                                        let other = if node_list[edge.source].id == node.id {
                                            &node_list[edge.target]
                                        } else if node_list[edge.target].id == node.id {
                                            &node_list[edge.source]
                                        } else {
                                            continue;
                                        };
                                        let arrow = match (edge.arrow_source, edge.arrow_target) {
                                            (true, true) => "↔",
                                            (false, true) => "→",
                                            (true, false) => "←",
                                            _ => "—",
                                        };
                                        relations.push(format!("{} {} {}", arrow, other.label, edge.label));
                                    }
                                    if relations.is_empty() {
                                        lines.push("暂无关系".to_string());
                                    } else {
                                        lines.push(format!("关系：{}", relations.join("；")));
                                    }
                                    lines.join("\n")
                                }}
                            </div>
                        </Show>
                    }.into_any()
                }
            }}
        </div>
    }
}
