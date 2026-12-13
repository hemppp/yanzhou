//! 关系图（对应 React 版 `knowledge/RelationGraph.tsx`）。
//!
//! 不引 xyflow / d3：节点用 SVG `<circle>`，边用 `<line>`，位置由极简
//! 力导向迭代（斥力 + 弹簧 + 向心）在浏览器里算。规模是单项目角色量级
//! （几十个），一次迭代 O(n²) 完全够用。
//!
//! 交互：拖拽节点、点击选中、缩放按钮、图例。

use std::collections::HashSet;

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
}

#[derive(Debug, Clone, PartialEq)]
struct Node {
    id: String,
    label: String,
    role: Option<String>,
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
}

const WIDTH: f64 = 900.0;
const HEIGHT: f64 = 560.0;

async fn load(project_id: &str) -> Result<Vec<Character>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_get(&format!("/characters/projects/{project_id}")).await
}

fn build_graph(characters: &[Character]) -> (Vec<Node>, Vec<Edge>) {
    let mut nodes: Vec<Node> = characters
        .iter()
        .enumerate()
        .map(|(index, c)| {
            let angle = (index as f64) / (characters.len().max(1) as f64) * std::f64::consts::TAU;
            Node {
                id: c.id.clone(),
                label: if c.name.is_empty() { "未命名".into() } else { c.name.clone() },
                role: c.role.clone(),
                x: WIDTH / 2.0 + angle.cos() * 160.0,
                y: HEIGHT / 2.0 + angle.sin() * 160.0,
                vx: 0.0,
                vy: 0.0,
            }
        })
        .collect();

    let index_of: std::collections::HashMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();

    let mut seen = HashSet::new();
    let mut edges = Vec::new();
    for (i, c) in characters.iter().enumerate() {
        for rel in &c.relations {
            let Some(&j) = index_of.get(rel.target_id.as_str()) else { continue };
            if i == j {
                continue;
            }
            let key = if i < j {
                format!("{i}-{j}-{}", rel.kind)
            } else {
                format!("{j}-{i}-{}", rel.kind)
            };
            if !seen.insert(key) {
                continue;
            }
            edges.push(Edge { source: i, target: j, label: rel.kind.clone() });
        }
    }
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

#[component]
pub fn RelationGraphPanel(project_id: String) -> impl IntoView {
    let project_id = StoredValue::new(project_id);
    let characters = LocalResource::new(move || {
        let pid = project_id.get_value();
        async move { load(&pid).await }
    });

    let nodes = RwSignal::new(Vec::<Node>::new());
    let edges = RwSignal::new(Vec::<Edge>::new());
    let selected = RwSignal::new(None::<String>);
    let zoom = RwSignal::new(1.0f64);
    // 拖拽状态用 StoredValue（视图闭包要求 Send + Sync，不能放 Rc<RefCell>）。
    let dragging = StoredValue::new(None::<usize>);

    // 数据到达后初始化并跑若干次迭代。
    Effect::new(move |_| {
        if let Some(Ok(list)) = characters.get() {
            if nodes.get_untracked().len() == list.len() {
                return;
            }
            let (mut ns, es) = build_graph(&list);
            for _ in 0..220 {
                step(&mut ns, &es);
            }
            nodes.set(ns);
            edges.set(es);
        }
    });

    let on_down = move |index: usize| {
        dragging.set_value(Some(index));
    };
    let on_move = move |ev: web_sys::MouseEvent| {
            let Some(index) = dragging.get_value() else { return };
            let Some(target) = ev.current_target() else { return };
            // 直接调用 DOM 的 getBoundingClientRect（web-sys 未开 Element::getBoundingClientRect
            // 之外还依赖 DomRect feature；用 Reflect 调用最省特性）。
            let Ok(rect_fn) =
                js_sys::Reflect::get(&target, &JsValue::from_str("getBoundingClientRect"))
            else {
                return;
            };
            let Some(rect_fn) = rect_fn.dyn_ref::<js_sys::Function>() else { return };
            let Ok(rect) = rect_fn.call0(&target) else { return };
            let (left, top, width) = read_rect(&rect);
            let scale = WIDTH / width.max(1.0);
            let x = (ev.client_x() as f64 - left) * scale;
            let y = (ev.client_y() as f64 - top) * scale;
            nodes.update(|list| {
                if let Some(node) = list.get_mut(index) {
                    node.x = x.clamp(40.0, WIDTH - 40.0);
                    node.y = y.clamp(40.0, HEIGHT - 40.0);
                    node.vx = 0.0;
                    node.vy = 0.0;
                }
            });
    };
    let on_up = move |_| {
        dragging.set_value(None);
    };

    view! {
        <div class="space-y-3">
            <div class="flex items-center gap-3">
                <h2 class="text-base font-semibold">"关系图"</h2>
                <span class="text-xs text-muted-foreground">
                    {move || format!("{} 个节点 · {} 条关系", nodes.get().len(), edges.get().len())}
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
                        on:click=move |_| zoom.update(|z| *z = (*z + 0.1).min(2.0))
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
                    let node_list = nodes.get();
                    let edge_list = edges.get();
                    let selected_id = selected.get();
                    view! {
                        <div class="overflow-hidden rounded-xl border border-border bg-card">
                            <svg
                                viewBox=format!("0 0 {WIDTH} {HEIGHT}")
                                class="h-auto w-full select-none"
                                on:mousemove=on_move
                                on:mouseup=on_up
                                on:mouseleave=on_up
                            >
                                <g transform=format!("translate({} {}) scale({scale})", WIDTH / 2.0 * (1.0 - scale), HEIGHT / 2.0 * (1.0 - scale))>
                                    {edge_list.iter().map(|edge| {
                                        let a = &node_list[edge.source];
                                        let b = &node_list[edge.target];
                                        let mx = (a.x + b.x) / 2.0;
                                        let my = (a.y + b.y) / 2.0;
                                        view! {
                                            <g>
                                                <line
                                                    x1=a.x.to_string() y1=a.y.to_string()
                                                    x2=b.x.to_string() y2=b.y.to_string()
                                                    stroke="hsl(var(--border))" stroke-width="1"
                                                ></line>
                                                <text
                                                    x=mx.to_string() y=my.to_string()
                                                    font-size="9" text-anchor="middle"
                                                    fill="hsl(var(--muted-foreground))"
                                                >
                                                    {edge.label.clone()}
                                                </text>
                                            </g>
                                        }
                                    }).collect_view()}
                                    {node_list.iter().enumerate().map(|(index, node)| {
                                        let active = selected_id.as_deref() == Some(node.id.as_str());
                                        let color = role_color(node.role.as_deref());
                                        let on_down = on_down;
                                        view! {
                                            <g
                                                class="cursor-pointer"
                                                on:mousedown=move |_| on_down(index)
                                                on:click={
                                                    let id = node.id.clone();
                                                    move |_| selected.set(Some(id.clone()))
                                                }
                                            >
                                                <circle
                                                    cx=node.x.to_string() cy=node.y.to_string()
                                                    r=if active { "18" } else { "14" }
                                                    fill=color
                                                    stroke=if active { "hsl(var(--primary))" } else { "hsl(var(--border))" }
                                                    stroke-width=if active { "2.5" } else { "1" }
                                                ></circle>
                                                <text
                                                    x=node.x.to_string() y=(node.y + 30.0).to_string()
                                                    font-size="11" text-anchor="middle"
                                                    fill="hsl(var(--foreground))"
                                                >
                                                    {node.label.clone()}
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
                                    let node = nodes.get().into_iter().find(|n| n.id == id);
                                    match node {
                                        Some(n) => format!("选中：{}（{}）", n.label, n.role.clone().unwrap_or_else(|| "未设定角色".into())),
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

/// 读 `{left, top, width}`；缺失时返回 0。
fn read_rect(rect: &wasm_bindgen::JsValue) -> (f64, f64, f64) {
    let get = |key: &str| {
        js_sys::Reflect::get(rect, &wasm_bindgen::JsValue::from_str(key))
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
    };
    (get("left"), get("top"), get("width"))
}

fn role_color(role: Option<&str>) -> &'static str {
    match role {
        Some("protagonist") => "#5B7CFA",
        Some("antagonist") => "#E05561",
        Some("supporting") => "#3BA55D",
        Some("mentor") => "#C9A227",
        _ => "#8A94A6",
    }
}
