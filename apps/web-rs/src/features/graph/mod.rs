//! 关系图谱面板（三视图：角色关系 / 物品流转 / 地点关联）。
//!
//! 契约：`docs/design/relation-graph-optimization-contract.md`。
//! 只读：只调用三个实体列表接口；不引新依赖（手写 SVG）。
//! 模块：`model`（DTO/构图/纯函数）、`layout`（力导向/碰撞/适配）、`view`（SVG/详情）。

pub(crate) mod layout;
pub(crate) mod model;
mod view;

use std::collections::{HashMap, HashSet};

use leptos::prelude::*;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};

use crate::components::{EmptyState, ErrorBanner, Spinner};
use crate::services::{api_get, api_get_fresh, set_current_project_id, ApiError};

use layout::{fit_view, simulate_full, zoom_button};
use model::{
    build_character_graph, build_item_graph, build_location_graph, search_nodes, signature,
    signature_pair, Character, GraphEdge, GraphNode, GraphView, Item, Location, NodeKey, Selection,
};
use view::{GraphCanvas, GraphDetail, GraphLegend};

/// 进行中的节点拖拽（按 NodeKey 定位，不依赖节点索引；刷新/重排后仍能对上）。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DragState {
    pub key: NodeKey,
    /// 当前拖拽世界坐标（None = 还没产生移动）。
    pub pos: Option<(f64, f64)>,
    /// 是否已产生移动（拖拽结束时用于抑制随后的一次 click）。
    pub moved: bool,
}

// ---------------------------------------------------------------------------
// 每个视图的布局 / 视图状态
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub(crate) struct ViewState {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub zoom: f64,
    pub pan_x: f64,
    pub pan_y: f64,
    /// 是否已经做过首次全量布局 + fit。
    pub fitted: bool,
    /// 用户是否手动缩放/平移/拖拽过（决定 resize 时是否自动重新 fit）。
    pub user_moved: bool,
    /// 当前图对应的数据签名。
    pub signature: String,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            nodes: Vec::new(),
            edges: Vec::new(),
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
            fitted: false,
            user_moved: false,
            signature: String::new(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ViewStates {
    pub characters: ViewState,
    pub items: ViewState,
    pub locations: ViewState,
}

impl ViewStates {
    pub fn get(&self, view: GraphView) -> &ViewState {
        match view {
            GraphView::Characters => &self.characters,
            GraphView::Items => &self.items,
            GraphView::Locations => &self.locations,
        }
    }

    pub fn get_mut(&mut self, view: GraphView) -> &mut ViewState {
        match view {
            GraphView::Characters => &mut self.characters,
            GraphView::Items => &mut self.items,
            GraphView::Locations => &mut self.locations,
        }
    }
}

// ---------------------------------------------------------------------------
// 数据加载
// ---------------------------------------------------------------------------

async fn load_characters(project_id: &str, fresh: bool) -> Result<Vec<Character>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    let path = format!("/characters/projects/{project_id}");
    if fresh {
        api_get_fresh(&path).await
    } else {
        api_get(&path).await
    }
}

async fn load_items(project_id: &str, fresh: bool) -> Result<Vec<Item>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    let path = format!("/items/projects/{project_id}");
    if fresh {
        api_get_fresh(&path).await
    } else {
        api_get(&path).await
    }
}

async fn load_locations(project_id: &str, fresh: bool) -> Result<Vec<Location>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    let path = format!("/locations/projects/{project_id}");
    if fresh {
        api_get_fresh(&path).await
    } else {
        api_get(&path).await
    }
}

fn refresh_resource(tick: RwSignal<u32>, fresh: StoredValue<bool>) {
    fresh.set_value(true);
    tick.update(|value| *value += 1);
}

/// 把新构图结果并入视图状态：
/// - 首次 / 未布局 → 全量布局 + fit；
/// - 节点集合不变 → 保留位置，只换半径/边；
/// - 节点集合变化 → 旧节点钉住，新节点靠邻居增量落位。
fn apply_built(
    state: &mut ViewState,
    mut nodes: Vec<GraphNode>,
    edges: Vec<GraphEdge>,
    signature: String,
    viewport: (f64, f64),
) {
    let old_keys: HashSet<NodeKey> = state.nodes.iter().map(|node| node.key.clone()).collect();
    let old_positions: HashMap<NodeKey, (f64, f64, f64, f64)> = state
        .nodes
        .iter()
        .map(|node| (node.key.clone(), (node.x, node.y, node.vx, node.vy)))
        .collect();
    let new_keys: HashSet<NodeKey> = nodes.iter().map(|node| node.key.clone()).collect();

    if state.nodes.is_empty() || !state.fitted {
        simulate_full(&mut nodes, &edges);
        let fit = fit_view(&nodes, viewport.0, viewport.1);
        state.zoom = fit.zoom;
        state.pan_x = fit.pan_x;
        state.pan_y = fit.pan_y;
        state.fitted = true;
        state.user_moved = false;
    } else if old_keys == new_keys {
        for node in nodes.iter_mut() {
            if let Some(&(x, y, vx, vy)) = old_positions.get(&node.key) {
                node.x = x;
                node.y = y;
                node.vx = vx;
                node.vy = vy;
            }
        }
    } else {
        for node in nodes.iter_mut() {
            if let Some(&(x, y, vx, vy)) = old_positions.get(&node.key) {
                node.x = x;
                node.y = y;
                node.vx = vx;
                node.vy = vy;
            }
        }
        layout::layout_incremental(&mut nodes, &edges, &old_keys);
    }

    state.nodes = nodes;
    state.edges = edges;
    state.signature = signature;
}

fn focus_tab(view: GraphView) {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let selector = format!("[data-graph-tab='{}']", view.key());
    if let Ok(Some(element)) = document.query_selector(&selector) {
        if let Ok(element) = element.dyn_into::<web_sys::HtmlElement>() {
            let _ = element.focus();
        }
    }
}

// ---------------------------------------------------------------------------
// 面板
// ---------------------------------------------------------------------------

#[component]
pub fn RelationGraphPanel(project_id: String) -> impl IntoView {
    let project_id = StoredValue::new(project_id);
    let view = RwSignal::new(GraphView::Characters);
    let views = RwSignal::new(ViewStates::default());
    // 是否已至少构建过一次图。body 只依赖它决定「加载中 / 画布」，
    // 不能在 body 里读 views（否则拖拽/缩放更新 views 会让 GraphCanvas 重挂、StoredValue 被释放）。
    let built = RwSignal::new(false);
    let selection = RwSignal::new(Selection::None);
    let hovered_node = RwSignal::new(None::<NodeKey>);
    let hovered_edge = RwSignal::new(None::<String>);
    let search = RwSignal::new(String::new());
    let search_open = RwSignal::new(false);
    let viewport = RwSignal::new((layout::DEFAULT_WIDTH, layout::DEFAULT_HEIGHT));
    let canvas_ref = NodeRef::<leptos::html::Div>::new();
    // 进行中的节点拖拽（GraphCanvas 与刷新 Effect 共享；非响应式，避免 mousemove 触发重渲染）。
    let drag: StoredValue<Option<DragState>> = StoredValue::new(None);

    let chars_tick = RwSignal::new(0u32);
    let items_tick = RwSignal::new(0u32);
    let locs_tick = RwSignal::new(0u32);
    let chars_fresh = StoredValue::new(false);
    let items_fresh = StoredValue::new(false);
    let locs_fresh = StoredValue::new(false);

    // 实体变更：按 detail.kind 刷新对应资源（缺失/其它值 → 三个全刷新），走 api_get_fresh。
    {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "nm:entities-changed",
            move |ev| {
                let ev: web_sys::CustomEvent = ev.unchecked_into();
                let kind = js_sys::Reflect::get(&ev.detail(), &JsValue::from_str("kind"))
                    .ok()
                    .and_then(|value| value.as_string());
                match kind.as_deref() {
                    Some("characters") => refresh_resource(chars_tick, chars_fresh),
                    Some("items") => refresh_resource(items_tick, items_fresh),
                    Some("locations") => refresh_resource(locs_tick, locs_fresh),
                    _ => {
                        refresh_resource(chars_tick, chars_fresh);
                        refresh_resource(items_tick, items_fresh);
                        refresh_resource(locs_tick, locs_fresh);
                    }
                }
            },
        );
        on_cleanup(move || listener.remove());
    }

    let characters = LocalResource::new(move || {
        let _ = chars_tick.get();
        let fresh = chars_fresh.get_value();
        chars_fresh.set_value(false);
        let pid = project_id.get_value();
        async move { load_characters(&pid, fresh).await }
    });

    let items = LocalResource::new(move || {
        let _ = items_tick.get();
        let fresh = items_fresh.get_value();
        items_fresh.set_value(false);
        let pid = project_id.get_value();
        async move { load_items(&pid, fresh).await }
    });

    let locations = LocalResource::new(move || {
        let _ = locs_tick.get();
        let fresh = locs_fresh.get_value();
        locs_fresh.set_value(false);
        let pid = project_id.get_value();
        async move { load_locations(&pid, fresh).await }
    });

    // 数据到达 / 变更后构图；内容签名不变则不动布局。
    Effect::new(move |_| {
        let chars = characters.get();
        let items_res = items.get();
        let locs = locations.get();
        let viewport_now = viewport.get_untracked();

        // 刷新应用前先提交进行中的拖拽：写回当前坐标、清零速度、结束拖拽，
        // 再走构图（节点集合不变保留位置；变化时旧节点按提交后的位置钉住）。
        if let Some(drag_state) = drag.get_value() {
            if let Some((x, y)) = drag_state.pos {
                let current = view.get_untracked();
                let mut states_now = views.get_untracked();
                let mut committed = false;
                {
                    let state = states_now.get_mut(current);
                    if let Some(node) =
                        state.nodes.iter_mut().find(|node| node.key == drag_state.key)
                    {
                        node.x = x;
                        node.y = y;
                        node.vx = 0.0;
                        node.vy = 0.0;
                        state.user_moved = true;
                        committed = true;
                    }
                }
                if committed {
                    views.set(states_now);
                }
            }
            drag.set_value(None);
        }

        let mut states = views.get_untracked();
        let mut changed = false;

        if let Some(Ok(list)) = &chars {
            let sig = signature(list);
            if states.characters.signature != sig {
                let (nodes, edges) = build_character_graph(list);
                apply_built(&mut states.characters, nodes, edges, sig, viewport_now);
                changed = true;
            }
        }
        if let (Some(Ok(char_list)), Some(Ok(item_list))) = (&chars, &items_res) {
            let sig = signature_pair(item_list, char_list);
            if states.items.signature != sig {
                let (nodes, edges) = build_item_graph(item_list, char_list);
                apply_built(&mut states.items, nodes, edges, sig, viewport_now);
                changed = true;
            }
        }
        if let (Some(Ok(char_list)), Some(Ok(loc_list))) = (&chars, &locs) {
            let sig = signature_pair(loc_list, char_list);
            if states.locations.signature != sig {
                let (nodes, edges) = build_location_graph(loc_list, char_list);
                apply_built(&mut states.locations, nodes, edges, sig, viewport_now);
                changed = true;
            }
        }

        if changed {
            views.set(states);
            if !built.get_untracked() {
                built.set(true);
            }
            // 清理已不存在的选中/悬停（改名、删实体、删关系后）。
            let current = view.get_untracked();
            let (selection_ok, hover_node_ok, hover_edge_ok) = views.with_untracked(|vs| {
                let state = vs.get(current);
                let selection_ok = match selection.get_untracked() {
                    Selection::Node(key) => state.nodes.iter().any(|node| node.key == key),
                    Selection::Edge(id) => state.edges.iter().any(|edge| edge.id == id),
                    Selection::None => true,
                };
                let hover_node_ok = hovered_node
                    .get_untracked()
                    .map_or(true, |key| state.nodes.iter().any(|node| node.key == key));
                let hover_edge_ok = hovered_edge
                    .get_untracked()
                    .map_or(true, |id| state.edges.iter().any(|edge| edge.id == id));
                (selection_ok, hover_node_ok, hover_edge_ok)
            });
            if !selection_ok {
                selection.set(Selection::None);
            }
            if !hover_node_ok {
                hovered_node.set(None);
            }
            if !hover_edge_ok {
                hovered_edge.set(None);
            }
        }
    });

    // 画布尺寸：跟随容器像素；resize 时若用户未手动移动过则自动重新 fit。
    // 以下状态都是实例级（StoredValue<_, LocalStorage>，Copy）：面板关闭后旧实例的
    // 晚到回调/cleanup 只影响自己，不会动到新面板的观察者。
    let graph_alive: StoredValue<bool, LocalStorage> = StoredValue::new_local(true);
    let resize_observer: StoredValue<Option<web_sys::ResizeObserver>, LocalStorage> =
        StoredValue::new_local(None);
    let resize_callback: StoredValue<Option<Closure<dyn FnMut(js_sys::Array)>>, LocalStorage> =
        StoredValue::new_local(None);
    let measure = move || {
        if !graph_alive.get_value() {
            return;
        }
        let Some(card) = canvas_ref.get_untracked() else {
            return;
        };
        let width = card.client_width() as f64;
        let height = card.client_height() as f64;
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let (prev_w, prev_h) = viewport.get_untracked();
        if (prev_w - width).abs() < 0.5 && (prev_h - height).abs() < 0.5 {
            return;
        }
        viewport.set((width, height));
        views.update(|vs| {
            for target in GraphView::ALL {
                let state = vs.get_mut(target);
                if state.fitted && !state.user_moved && !state.nodes.is_empty() {
                    let fit = fit_view(&state.nodes, width, height);
                    state.zoom = fit.zoom;
                    state.pan_x = fit.pan_x;
                    state.pan_y = fit.pan_y;
                }
            }
        });
    };

    Effect::new(move |_| {
        leptos::leptos_dom::helpers::request_animation_frame(move || measure());
    });
    {
        let listener =
            leptos::leptos_dom::helpers::window_event_listener_untyped("resize", move |_| measure());
        on_cleanup(move || listener.remove());
    }
    // 真实宿主是 dockview 停靠面板：拖分隔条、最大化、恢复、关闭重开都不触发 window resize。
    // 用 ResizeObserver 跟随画布卡片尺寸；隐藏时为 0 直接跳过，重新显示后会自动补测。
    {
        Effect::new(move |_| {
            if !graph_alive.get_value() {
                return;
            }
            let Some(card) = canvas_ref.get() else {
                return;
            };
            if let Some(old) = resize_observer.get_value() {
                old.disconnect();
            }
            let callback =
                Closure::<dyn FnMut(js_sys::Array)>::new(move |_entries: js_sys::Array| {
                    measure();
                });
            let Ok(ro) = web_sys::ResizeObserver::new(callback.as_ref().unchecked_ref()) else {
                return;
            };
            ro.observe(&card);
            resize_observer.set_value(Some(ro));
            resize_callback.set_value(Some(callback));
        });
        on_cleanup(move || {
            // 先置 alive=false，再断开本实例的观察者并释放闭包。
            graph_alive.set_value(false);
            if let Some(ro) = resize_observer.get_value() {
                ro.disconnect();
            }
            resize_observer.set_value(None);
            resize_callback.set_value(None);
        });
    }

    let switch_view = move |next: GraphView| {
        if view.get_untracked() == next {
            return;
        }
        view.set(next);
        drag.set_value(None);
        selection.set(Selection::None);
        hovered_node.set(None);
        hovered_edge.set(None);
        search.set(String::new());
        search_open.set(false);
    };

    let ready_for = move |target: GraphView| -> bool {
        match target {
            GraphView::Characters => matches!(characters.get(), Some(Ok(_))),
            GraphView::Items => {
                matches!(characters.get(), Some(Ok(_))) && matches!(items.get(), Some(Ok(_)))
            }
            GraphView::Locations => {
                matches!(characters.get(), Some(Ok(_))) && matches!(locations.get(), Some(Ok(_)))
            }
        }
    };

    let errored_for = move |target: GraphView| -> bool {
        match target {
            GraphView::Characters => matches!(characters.get(), Some(Err(_))),
            GraphView::Items => {
                matches!(characters.get(), Some(Err(_))) || matches!(items.get(), Some(Err(_)))
            }
            GraphView::Locations => {
                matches!(characters.get(), Some(Err(_))) || matches!(locations.get(), Some(Err(_)))
            }
        }
    };

    let count_text = move || {
        let current = view.get();
        if !ready_for(current) {
            return if errored_for(current) {
                "加载失败".to_string()
            } else {
                "加载中…".to_string()
            };
        }
        views.with(|vs| {
            let state = vs.get(current);
            format!("{} 个节点 · {} 条关系", state.nodes.len(), state.edges.len())
        })
    };

    let tab_count = move |target: GraphView| -> Option<usize> {
        match target {
            GraphView::Characters => characters.get().and_then(|res| res.ok()).map(|list| list.len()),
            GraphView::Items => items.get().and_then(|res| res.ok()).map(|list| list.len()),
            GraphView::Locations => locations.get().and_then(|res| res.ok()).map(|list| list.len()),
        }
    };

    let fit_current = move |_| {
        let current = view.get_untracked();
        let (width, height) = viewport.get_untracked();
        drag.set_value(None);
        views.update(|vs| {
            let state = vs.get_mut(current);
            if state.nodes.is_empty() {
                return;
            }
            let fit = fit_view(&state.nodes, width, height);
            state.zoom = fit.zoom;
            state.pan_x = fit.pan_x;
            state.pan_y = fit.pan_y;
            state.user_moved = false;
        });
    };

    let reset_current = move |_| {
        let current = view.get_untracked();
        let (width, height) = viewport.get_untracked();
        drag.set_value(None);
        views.update(|vs| {
            let state = vs.get_mut(current);
            if state.nodes.is_empty() {
                return;
            }
            let edges = state.edges.clone();
            let mut nodes = state.nodes.clone();
            simulate_full(&mut nodes, &edges);
            let fit = fit_view(&nodes, width, height);
            state.nodes = nodes;
            state.zoom = fit.zoom;
            state.pan_x = fit.pan_x;
            state.pan_y = fit.pan_y;
            state.fitted = true;
            state.user_moved = false;
        });
        selection.set(Selection::None);
        hovered_node.set(None);
        hovered_edge.set(None);
    };

    let zoom_step = move |factor: f64| {
        let current = view.get_untracked();
        let (width, height) = viewport.get_untracked();
        views.update(|vs| {
            let state = vs.get_mut(current);
            let (zoom, pan_x, pan_y) =
                zoom_button(state.zoom, state.pan_x, state.pan_y, width, height, factor);
            state.zoom = zoom;
            state.pan_x = pan_x;
            state.pan_y = pan_y;
            state.user_moved = true;
        });
    };

    let select_and_center = move |key: NodeKey, x: f64, y: f64| {
        drag.set_value(None);
        selection.set(Selection::Node(key));
        let current = view.get_untracked();
        let (width, height) = viewport.get_untracked();
        views.update(|vs| {
            let state = vs.get_mut(current);
            state.pan_x = width / 2.0 - state.zoom * x;
            state.pan_y = height / 2.0 - state.zoom * y;
            state.user_moved = true;
        });
        hovered_node.set(None);
        hovered_edge.set(None);
    };

    let retry_current = move |_| match view.get_untracked() {
        GraphView::Characters => refresh_resource(chars_tick, chars_fresh),
        GraphView::Items => {
            refresh_resource(chars_tick, chars_fresh);
            refresh_resource(items_tick, items_fresh);
        }
        GraphView::Locations => {
            refresh_resource(chars_tick, chars_fresh);
            refresh_resource(locs_tick, locs_fresh);
        }
    };

    let on_root_keydown = move |ev: web_sys::KeyboardEvent| {
        if ev.key() != "Escape" {
            return;
        }
        if !search.get_untracked().trim().is_empty() {
            search.set(String::new());
            search_open.set(false);
            ev.stop_propagation();
        } else {
            selection.set(Selection::None);
            hovered_node.set(None);
            hovered_edge.set(None);
        }
    };

    let body_content = move || -> AnyView {
        let current = view.get();
        let chars_res = characters.get();
        let items_res = items.get();
        let locs_res = locations.get();

        let mut errors: Vec<ApiError> = Vec::new();
        let mut loading = false;
        let mut primary_empty = false;
        match current {
            GraphView::Characters => match chars_res {
                None => loading = true,
                Some(Err(err)) => errors.push(err),
                Some(Ok(list)) => primary_empty = list.is_empty(),
            },
            GraphView::Items => {
                match chars_res {
                    None => loading = true,
                    Some(Err(err)) => errors.push(err),
                    Some(Ok(_)) => {}
                }
                match items_res {
                    None => loading = true,
                    Some(Err(err)) => errors.push(err),
                    Some(Ok(list)) => primary_empty = list.is_empty(),
                }
            }
            GraphView::Locations => {
                match chars_res {
                    None => loading = true,
                    Some(Err(err)) => errors.push(err),
                    Some(Ok(_)) => {}
                }
                match locs_res {
                    None => loading = true,
                    Some(Err(err)) => errors.push(err),
                    Some(Ok(list)) => primary_empty = list.is_empty(),
                }
            }
        }

        if !errors.is_empty() {
            return view! {
                <div class="yz-graph-canvas-state yz-graph-canvas-state-error">
                    {errors.into_iter().map(|err| view! { <ErrorBanner error=err/> }).collect_view()}
                    <button type="button" class="yz-graph-btn" on:click=retry_current>
                        "重试"
                    </button>
                </div>
            }
            .into_any();
        }
        if loading {
            return view! {
                <div class="yz-graph-canvas-state"><Spinner/></div>
            }
            .into_any();
        }
        if primary_empty {
            let (title, hint) = current.empty_state();
            return view! {
                <div class="yz-graph-canvas-state">
                    <EmptyState title=title.to_string() hint=hint.to_string()/>
                </div>
            }
            .into_any();
        }
        if !built.get() {
            return view! {
                <div class="yz-graph-canvas-state"><Spinner/></div>
            }
            .into_any();
        }
        view! {
            <GraphCanvas
                view=view
                views=views
                viewport=viewport
                selection=selection
                hovered_node=hovered_node
                hovered_edge=hovered_edge
                search=search
                drag=drag
            />
        }
        .into_any()
    };

    let search_results_view = move || -> AnyView {
        if !search_open.get() || search.get().trim().is_empty() {
            return view! {}.into_any();
        }
        let current = view.get();
        let nodes = views.with(|vs| vs.get(current).nodes.clone());
        let query = search.get();
        let results: Vec<GraphNode> = search_nodes(&nodes, &query, 8)
            .into_iter()
            .cloned()
            .collect();
        if results.is_empty() {
            return view! {
                <div class="yz-graph-search-results" role="listbox" aria-label="搜索结果">
                    <div class="yz-graph-search-empty">"没有匹配的节点"</div>
                </div>
            }
            .into_any();
        }
        view! {
            <div class="yz-graph-search-results" role="listbox" aria-label="搜索结果">
                {results
                    .into_iter()
                    .map(|node| {
                        let key = node.key.clone();
                        let key_click = key.clone();
                        let x = node.x;
                        let y = node.y;
                        let kind_label = node.key.kind.label();
                        let name = node.label.clone();
                        view! {
                            <button
                                type="button"
                                class="yz-graph-search-result"
                                role="option"
                                on:click=move |_| {
                                    select_and_center(key_click.clone(), x, y);
                                    search_open.set(false);
                                }
                            >
                                <span class="yz-graph-search-name">{name}</span>
                                <span class="yz-graph-search-kind">{kind_label}</span>
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
        }
        .into_any()
    };

    view! {
        <div class="yz-graph" on:keydown=on_root_keydown>
            <div class="nm-display-head yz-graph-head">
                <h2 class="nm-display-title">"关系图谱"</h2>
                <span class="nm-panel-count yz-graph-count" aria-live="polite">
                    {count_text}
                </span>
            </div>

            <div class="yz-graph-tabs" role="tablist" aria-label="关系图谱类型">
                {GraphView::ALL
                    .into_iter()
                    .map(|target| {
                        let active = move || view.get() == target;
                        let count = move || tab_count(target);
                        view! {
                            <button
                                type="button"
                                role="tab"
                                id=format!("nm-graph-tab-{}", target.key())
                                data-graph-tab=target.key()
                                aria-selected=move || if active() { "true" } else { "false" }
                                aria-controls="nm-graph-tabpanel"
                                tabindex=move || if active() { "0" } else { "-1" }
                                class=move || if active() { "yz-graph-tab is-active" } else { "yz-graph-tab" }
                                on:click=move |_| switch_view(target)
                                on:keydown=move |ev: web_sys::KeyboardEvent| {
                                    let next = match ev.key().as_str() {
                                        "ArrowLeft" => {
                                            let index = GraphView::ALL
                                                .iter()
                                                .position(|item| *item == target)
                                                .unwrap_or(0);
                                            GraphView::ALL[(index + 2) % 3]
                                        }
                                        "ArrowRight" => {
                                            let index = GraphView::ALL
                                                .iter()
                                                .position(|item| *item == target)
                                                .unwrap_or(0);
                                            GraphView::ALL[(index + 1) % 3]
                                        }
                                        "Home" => GraphView::ALL[0],
                                        "End" => GraphView::ALL[2],
                                        _ => return,
                                    };
                                    ev.prevent_default();
                                    switch_view(next);
                                    focus_tab(next);
                                }
                            >
                                <span>{target.label()}</span>
                                {move || count().map(|value| view! { <span class="yz-graph-tab-count">{value}</span> })}
                            </button>
                        }
                    })
                    .collect_view()}
            </div>

            <div class="yz-graph-toolbar">
                <div class="yz-graph-search-wrap">
                    <input
                        type="text"
                        class="yz-graph-search"
                        placeholder="搜索名称或别名"
                        aria-label="搜索名称或别名"
                        prop:value=move || search.get()
                        on:input=move |ev| {
                            let value = ev
                                .target()
                                .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
                                .map(|input| input.value())
                                .unwrap_or_default();
                            search.set(value);
                            search_open.set(true);
                        }
                        on:keydown=move |ev: web_sys::KeyboardEvent| {
                            if ev.key() == "Enter" {
                                ev.prevent_default();
                                let current = view.get_untracked();
                                let nodes = views.with_untracked(|vs| vs.get(current).nodes.clone());
                                let query = search.get_untracked();
                                if let Some(node) = search_nodes(&nodes, &query, 8).first() {
                                    let key = node.key.clone();
                                    let x = node.x;
                                    let y = node.y;
                                    select_and_center(key, x, y);
                                    search_open.set(false);
                                }
                            }
                        }
                    />
                    {search_results_view}
                </div>
                <div class="yz-graph-actions">
                    <button
                        type="button"
                        class="yz-graph-btn"
                        title="适配画布"
                        aria-label="适配画布"
                        on:click=fit_current
                    >
                        "适配"
                    </button>
                    <button
                        type="button"
                        class="yz-graph-btn"
                        title="重置布局与缩放"
                        aria-label="重置布局与缩放"
                        on:click=reset_current
                    >
                        "重置布局"
                    </button>
                    <button
                        type="button"
                        class="yz-graph-btn yz-graph-btn-icon"
                        title="缩小"
                        aria-label="缩小"
                        on:click=move |_| zoom_step(1.0 / 1.2)
                    >
                        "－"
                    </button>
                    <span class="yz-graph-zoom-value" aria-live="polite">
                        {move || {
                            let current = view.get();
                            views.with(|vs| format!("{:.0}%", vs.get(current).zoom * 100.0))
                        }}
                    </span>
                    <button
                        type="button"
                        class="yz-graph-btn yz-graph-btn-icon"
                        title="放大"
                        aria-label="放大"
                        on:click=move |_| zoom_step(1.2)
                    >
                        "＋"
                    </button>
                </div>
            </div>

            {move || view! { <GraphLegend view=view.get()/> }}

            {move || {
                let current = view.get();
                if !ready_for(current) {
                    return view! {}.into_any();
                }
                let show = views.with(|vs| {
                    let state = vs.get(current);
                    !state.nodes.is_empty() && state.edges.is_empty()
                });
                if show {
                    view! { <div class="yz-graph-hint">{current.isolated_hint()}</div> }.into_any()
                } else {
                    view! {}.into_any()
                }
            }}

            <div
                class="yz-graph-body"
                id="nm-graph-tabpanel"
                role="tabpanel"
                aria-labelledby=move || format!("nm-graph-tab-{}", view.get().key())
            >
                <div class="yz-graph-canvas-card" node_ref=canvas_ref>
                    {body_content}
                </div>
                {move || {
                    let current = view.get();
                    if ready_for(current) {
                        view! {
                            <GraphDetail view=view views=views selection=selection/>
                        }
                        .into_any()
                    } else {
                        view! {
                            <aside class="yz-graph-detail" aria-label="关系详情侧栏">
                                <div class="yz-graph-detail-placeholder">"点选节点或关系查看详情"</div>
                            </aside>
                        }
                        .into_any()
                    }
                }}
            </div>
        </div>
    }
}
