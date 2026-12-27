//! 世界地图 2.0 面板（对应视觉稿 `.tmp/map-2.0-mock.html` / 设计稿 `.tmp/map-2.0-design.md`）。
//!
//! 数据：`GET /locations/projects/{id}`、`GET /characters/projects/{id}`、
//! `GET /chapters/projects/{id}`（三个独立资源，各自错误/重试；不拉 items）。
//! 只读：地图面板不发任何写请求；「自动分配坐标」入口留在「地点」面板。
//! 模块：`model`（DTO/投影/地形/标签/搜索/持久化，纯函数 + F1–F11 单测）、`view`（SVG 画布 + 侧栏）。
//!
//! 总控裁决（2026-12-27）：
//! - 地形 KDE 等高线（确定性、固定网格上限、>200 地点降级同形环）；
//! - 节点屏幕定尺寸（8–11.9px）+ ≥24px 不可见点击热区；
//! - 本章 = 标签下批注线 + 节点本体 2px 石青短标记；详情/列表/Tab 保留；
//! - 画布不用 `location.color`（一律墨绿），合法 hex 只用于详情/列表 8px 色点；
//! - 侧栏 320px「地点一览」+ 未定位分组；边不可选中；平行弧线间距 34；
//! - 章节引用只按 id（不再为旧数字章序做 UI 兼容）；未知 → 「已删除章节」；
//! - 关系锚点章节徽标 P0 不在 UI 展示；窄屏详情在画布下方，不加遮罩。

pub(crate) mod model;
mod view;

use std::collections::{HashMap, HashSet};

use leptos::prelude::*;
use leptos_router::hooks::use_navigate;
use leptos_router::NavigateOptions;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};

use crate::components::{EmptyState, ErrorBanner};
use crate::features::graph::model::{signature, Character, Location};
use crate::services::{api_get, api_get_fresh, set_current_project_id, ApiError};

use model::{
    active_chapter_id, build_map, coords, current_matches_by_world, default_tab, fit_map,
    location_name, parse_view_state, restore_view, search_locations, sort_chapters, storage_key,
    world_key, world_label, world_tabs, zoom_button, ChapterMeta, MapModel, MapViewState, WorldTab,
    DEFAULT_VIEWPORT_H, DEFAULT_VIEWPORT_W,
};
use view::{MapCanvas, MapLegend, MapSide};

// ---------------------------------------------------------------------------
// 数据加载
// ---------------------------------------------------------------------------

async fn load_locations(project_id: &str, fresh: bool) -> Result<Vec<Location>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    let path = format!("/locations/projects/{project_id}");
    if fresh {
        api_get_fresh(&path).await
    } else {
        api_get(&path).await
    }
}

async fn load_characters(project_id: &str, fresh: bool) -> Result<Vec<Character>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    let path = format!("/characters/projects/{project_id}");
    if fresh {
        api_get_fresh(&path).await
    } else {
        api_get(&path).await
    }
}

async fn load_chapters(project_id: &str, fresh: bool) -> Result<Vec<ChapterMeta>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    let path = format!("/chapters/projects/{project_id}");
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

fn local_storage() -> Option<web_sys::Storage> {
    web_sys::window().and_then(|window| window.local_storage().ok().flatten())
}

fn initial_current_chapter() -> Option<String> {
    local_storage()
        .and_then(|storage| storage.get_item("nm:web-rs:current-chapter").ok().flatten())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn read_saved(project_id: &str) -> Option<String> {
    local_storage().and_then(|storage| storage.get_item(&storage_key(project_id)).ok().flatten())
}

fn focus_tab(index: usize) {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let selector = format!("[data-map-tab='{index}']");
    if let Ok(Some(element)) = document.query_selector(&selector) {
        if let Ok(element) = element.dyn_into::<web_sys::HtmlElement>() {
            let _ = element.focus();
        }
    }
}

/// 章节跳转（与 `features/entities/panel.rs::open_chapter_from_character` 同 4 步）：
/// 派发 `nm:open-chapter` → 打开编辑器面板 → 写当前章 → 导航到章节路由。
fn open_chapter(project_id: &str, chapter_id: &str, navigate: &impl Fn(&str, NavigateOptions)) {
    let detail = js_sys::Object::new();
    let _ = js_sys::Reflect::set(
        &detail,
        &JsValue::from_str("chapterId"),
        &JsValue::from_str(chapter_id),
    );
    crate::features::editor::dispatch_custom_event("nm:open-chapter", detail.as_ref());
    crate::features::shell::open_panel("editor");
    if let Some(storage) = local_storage() {
        let _ = storage.set_item("nm:web-rs:current-chapter", chapter_id);
    }
    navigate(
        &format!("/project/{project_id}/{chapter_id}"),
        NavigateOptions::default(),
    );
}

// ---------------------------------------------------------------------------
// 面板
// ---------------------------------------------------------------------------

#[component]
pub fn StoryMapPanel(project_id: String) -> impl IntoView {
    let navigate = use_navigate();
    let project_id = StoredValue::new(project_id);

    // 视图：zoom 与 pan 分开成两个信号——平移只更新 pan（画布场景不重算、不重建 SVG）。
    let zoom = RwSignal::new(1.0f64);
    let pan = RwSignal::new((0.0f64, 0.0f64));
    let user_moved: StoredValue<bool> = StoredValue::new(false);
    let built = RwSignal::new(false);
    let model = RwSignal::new(MapModel::default());
    let tabs = RwSignal::new(Vec::<WorldTab>::new());
    let active_world = RwSignal::new(String::new());
    let selected = RwSignal::new(None::<String>);
    let hovered = RwSignal::new(None::<String>);
    let search = RwSignal::new(String::new());
    let search_open = RwSignal::new(false);
    let search_index = RwSignal::new(0usize);
    let current_chapter = RwSignal::new(initial_current_chapter());
    let current_active = RwSignal::new(None::<String>);
    let chapters_meta = RwSignal::new(Vec::<ChapterMeta>::new());
    let chapter_matches = RwSignal::new(HashMap::<String, Vec<String>>::new());
    let viewport = RwSignal::new((DEFAULT_VIEWPORT_W, DEFAULT_VIEWPORT_H));
    let narrow = RwSignal::new(false);
    let root_ref = NodeRef::<leptos::html::Div>::new();
    let canvas_ref = NodeRef::<leptos::html::Div>::new();
    let last_sig: StoredValue<String> = StoredValue::new(String::new());
    let saved_raw: StoredValue<Option<String>> = StoredValue::new(read_saved(&project_id.get_value()));
    let restored: StoredValue<bool> = StoredValue::new(false);
    // 已从持久化恢复用户视图（restore_view 返回 Some）：首次 build 跳过 fit，别覆盖恢复值（QA Q10）。
    let restored_applied: StoredValue<bool> = StoredValue::new(false);

    let locs_tick = RwSignal::new(0u32);
    let chars_tick = RwSignal::new(0u32);
    let chaps_tick = RwSignal::new(0u32);
    let locs_fresh = StoredValue::new(false);
    let chars_fresh = StoredValue::new(false);
    let chaps_fresh = StoredValue::new(false);

    // 实体变更：locations / characters 刷新对应资源；items 与其它未知 kind 忽略；缺失 kind 全刷。
    {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "nm:entities-changed",
            move |ev| {
                let ev: web_sys::CustomEvent = ev.unchecked_into();
                let kind = js_sys::Reflect::get(&ev.detail(), &JsValue::from_str("kind"))
                    .ok()
                    .and_then(|value| value.as_string());
                match kind.as_deref() {
                    Some("locations") => refresh_resource(locs_tick, locs_fresh),
                    Some("characters") => refresh_resource(chars_tick, chars_fresh),
                    Some(_) => {}
                    None => {
                        refresh_resource(locs_tick, locs_fresh);
                        refresh_resource(chars_tick, chars_fresh);
                    }
                }
            },
        );
        on_cleanup(move || listener.remove());
    }
    // 章节变化：重拉 chapters + locations（删章/清空正文会改 locations.chapters 与关系锚点投影）。
    {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "nm:chapters-changed",
            move |_| {
                refresh_resource(chaps_tick, chaps_fresh);
                refresh_resource(locs_tick, locs_fresh);
            },
        );
        on_cleanup(move || listener.remove());
    }
    // 当前章节变化：只更新信号（不重拉数据）。
    {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "nm:current-chapter-changed",
            move |ev| {
                let ev: web_sys::CustomEvent = ev.unchecked_into();
                let chapter_id = js_sys::Reflect::get(&ev.detail(), &JsValue::from_str("chapterId"))
                    .ok()
                    .and_then(|value| value.as_string())
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty());
                current_chapter.set(chapter_id);
            },
        );
        on_cleanup(move || listener.remove());
    }

    let locations = LocalResource::new(move || {
        let _ = locs_tick.get();
        let fresh = locs_fresh.get_value();
        locs_fresh.set_value(false);
        let pid = project_id.get_value();
        async move { load_locations(&pid, fresh).await }
    });
    let characters = LocalResource::new(move || {
        let _ = chars_tick.get();
        let fresh = chars_fresh.get_value();
        chars_fresh.set_value(false);
        let pid = project_id.get_value();
        async move { load_characters(&pid, fresh).await }
    });
    let chapters = LocalResource::new(move || {
        let _ = chaps_tick.get();
        let fresh = chaps_fresh.get_value();
        chaps_fresh.set_value(false);
        let pid = project_id.get_value();
        async move { load_chapters(&pid, fresh).await }
    });

    // ---- 持久化（localStorage `nm:web-rs:map:{project_id}`） ----
    let persist_now = move || {
        let world = active_world.get_untracked();
        if world.is_empty() {
            return;
        }
        let (pan_x, pan_y) = pan.get_untracked();
        let state = MapViewState::new(
            &world,
            zoom.get_untracked(),
            pan_x,
            pan_y,
            user_moved.get_value(),
        );
        if let Some(storage) = local_storage() {
            let _ = storage.set_item(&storage_key(&project_id.get_value()), &state.to_json());
        }
    };
    let persist_timer: StoredValue<Option<(i32, Closure<dyn FnMut()>)>, LocalStorage> =
        StoredValue::new_local(None);
    let schedule_persist = move || {
        if let Some(window) = web_sys::window() {
            if let Some(handle) = persist_timer.with_value(|slot| slot.as_ref().map(|(handle, _)| *handle)) {
                window.clear_timeout_with_handle(handle);
            }
            let callback = Closure::<dyn FnMut()>::new(move || {
                persist_now();
                let _ = persist_timer.try_set_value(None);
            });
            if let Ok(handle) = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                callback.as_ref().unchecked_ref(),
                150,
            ) {
                persist_timer.set_value(Some((handle, callback)));
            }
        }
    };
    on_cleanup(move || {
        if let Some(window) = web_sys::window() {
            if let Some(handle) = persist_timer.with_value(|slot| slot.as_ref().map(|(handle, _)| *handle)) {
                window.clear_timeout_with_handle(handle);
            }
        }
        let _ = persist_timer.try_set_value(None);
    });

    // 当前章在指定世界的命中集合：fit 的标签布局必须与画布运行时同口径（QA Q12）。
    let chapter_set_for = move |world: &str| -> HashSet<String> {
        chapter_matches.with_untracked(|map| {
            map.get(world)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .collect()
        })
    };

    // ---- 切换世界（一律 fit + 清选中/悬停/搜索词与结果 + 关抽屉 + user_moved=false + 持久化） ----
    let switch_world_to = move |world: String, clear_search: bool| {
        if active_world.get_untracked() == world {
            return;
        }
        selected.set(None);
        hovered.set(None);
        if clear_search {
            search.set(String::new());
            search_index.set(0);
        }
        search_open.set(false);
        user_moved.set_value(false);
        active_world.set(world.clone());
        let loc_list = locations.get_untracked().and_then(|result| result.ok()).unwrap_or_default();
        let chars_list = characters
            .get_untracked()
            .and_then(|result| result.ok())
            .unwrap_or_default();
        let built_model = build_map(&loc_list, &chars_list, &world);
        let (width, height) = viewport.get_untracked();
        let chapter_set = chapter_set_for(&world);
        let fit = fit_map(&built_model, width, height, &chapter_set);
        last_sig.set_value(format!(
            "{}|{}|{}",
            signature(&loc_list),
            signature(&chars_list),
            world
        ));
        model.set(built_model);
        if !built.get_untracked() {
            built.set(true);
        }
        zoom.set(fit.zoom);
        pan.set((fit.pan_x, fit.pan_y));
        persist_now();
    };

    // ---- 选中并定位（搜索 / 列表 / 抽屉关系行） ----
    let select_place = move |id: String, center: bool| {
        let loc_list = locations.get_untracked().and_then(|result| result.ok()).unwrap_or_default();
        let Some(location) = loc_list.iter().find(|location| location.id == id) else {
            return;
        };
        let world = world_key(location);
        if active_world.get_untracked() != world {
            switch_world_to(world, false);
        }
        let located = model.with_untracked(|m| {
            m.places
                .iter()
                .find(|place| place.id == id)
                .map(|place| (place.x, place.y))
        });
        selected.set(Some(id.clone()));
        hovered.set(None);
        if center {
            if let Some((x, y)) = located {
                let (width, height) = viewport.get_untracked();
                let next_zoom = zoom.get_untracked().max(1.0);
                zoom.set(next_zoom);
                pan.set((width / 2.0 - next_zoom * x, height / 2.0 - next_zoom * y));
                user_moved.set_value(true);
            }
        }
        search_open.set(false);
        persist_now();
    };

    // ---- 数据到达 / 变更后：Tab、恢复视图、重建模型 ----
    Effect::new(move |_| {
        let locs_res = locations.get();
        let chars_res = characters.get();
        let _ = chapters.get();
        let Some(Ok(loc_list)) = locs_res else {
            return;
        };
        let tabs_now = world_tabs(&loc_list);
        if tabs.with_untracked(|current| *current != tabs_now) {
            tabs.set(tabs_now.clone());
        }

        // 首次恢复（locations 与 chapters 首次加载成功后）：读持久化视图。
        if !restored.get_value() && chapters.get().is_some() {
            restored.set_value(true);
            let saved = saved_raw.get_value().and_then(|raw| parse_view_state(&raw));
            let restored_view = restore_view(saved.as_ref(), &tabs_now);
            match restored_view.view {
                Some((z, px, py)) => {
                    zoom.set(z);
                    pan.set((px, py));
                    user_moved.set_value(true);
                    restored_applied.set_value(true);
                }
                None => {
                    user_moved.set_value(false);
                }
            }
            if active_world.get_untracked() != restored_view.world {
                active_world.set(restored_view.world);
            }
        }

        let active = active_world.get();
        if active.is_empty() || !tabs_now.iter().any(|tab| tab.key == active) {
            let fallback = default_tab(&tabs_now, None).unwrap_or_default();
            if active_world.get_untracked() != fallback {
                active_world.set(fallback);
            }
            selected.set(None);
            hovered.set(None);
            return;
        }

        let chars_list: Vec<Character> = match &chars_res {
            Some(Ok(list)) => list.clone(),
            _ => Vec::new(),
        };
        let sig = format!(
            "{}|{}|{}",
            signature(&loc_list),
            signature(&chars_list),
            active
        );
        if last_sig.get_value() != sig {
            last_sig.set_value(sig);
            let built_model = build_map(&loc_list, &chars_list, &active);
            // 首次 build：已恢复用户视图（restored_applied）时跳过 fit，不覆盖恢复的 zoom/pan；
            // 否则按原规则（首次 build 或用户未移动过就 fit）。切世界/适配/重置都会先把
            // user_moved 置 false，所以这些路径仍会 fit。
            let restored_pending = restored_applied.get_value();
            let should_fit = if restored_pending {
                false
            } else {
                !built.get_untracked() || !user_moved.get_value()
            };
            let fit = should_fit.then(|| {
                let (width, height) = viewport.get_untracked();
                let chapter_set = chapter_set_for(&active);
                fit_map(&built_model, width, height, &chapter_set)
            });
            let present: HashSet<String> = built_model
                .places
                .iter()
                .map(|place| place.id.clone())
                .chain(built_model.unplaced.iter().cloned())
                .collect();
            model.set(built_model);
            if !built.get_untracked() {
                built.set(true);
            }
            if let Some(fit) = fit {
                zoom.set(fit.zoom);
                pan.set((fit.pan_x, fit.pan_y));
                user_moved.set_value(false);
            }
            if restored_pending {
                // 首次 build 后清掉，后续数据变更/切世界回到正常规则。
                restored_applied.set_value(false);
            }
            if let Some(sel) = selected.get_untracked() {
                if !present.contains(&sel) {
                    selected.set(None);
                }
            }
            if let Some(hov) = hovered.get_untracked() {
                if !present.contains(&hov) {
                    hovered.set(None);
                }
            }
            persist_now();
        }
    });

    // 章节元数据（不含 content；签名里只有 id/order/title）。
    Effect::new(move |_| {
        let meta = match chapters.get() {
            Some(Ok(list)) => sort_chapters(&list),
            _ => Vec::new(),
        };
        if chapters_meta.with_untracked(|current| *current != meta) {
            chapters_meta.set(meta);
        }
    });

    // 本章命中（跨全部世界；仅当当前章在活跃章节列表中才生效）。
    Effect::new(move |_| {
        let locs = locations
            .get()
            .and_then(|result| result.ok())
            .unwrap_or_default();
        let chapters_now = chapters_meta.get();
        let current = current_chapter.get();
        let active = active_chapter_id(current.as_deref(), &chapters_now);
        if current_active.with_untracked(|value| *value != active) {
            current_active.set(active.clone());
        }
        let matches = current_matches_by_world(&locs, &chapters_now, active.as_deref());
        chapter_matches.set(matches);
    });

    // 本章变化会改变低缩放下的可见标签集合：用户没手动移动过视图时重新 fit，
    // 保证本章标签也不会被画布裁切；手动缩放/平移过的视图保持不动。
    Effect::new(move |_| {
        let _ = chapter_matches.get();
        let active = active_world.get();
        if !built.get() || user_moved.get_value() {
            return;
        }
        let (width, height) = viewport.get_untracked();
        let m = model.with_untracked(|m| m.clone());
        if m.world_key != active || m.places.is_empty() {
            return;
        }
        let chapter_set = chapter_set_for(&active);
        let fit = fit_map(&m, width, height, &chapter_set);
        zoom.set(fit.zoom);
        pan.set((fit.pan_x, fit.pan_y));
    });

    // ---- 画布尺寸 / 窄屏（ResizeObserver 观察根节点 + window resize） ----
    let map_alive: StoredValue<bool, LocalStorage> = StoredValue::new_local(true);
    let resize_observer: StoredValue<Option<web_sys::ResizeObserver>, LocalStorage> =
        StoredValue::new_local(None);
    let resize_callback: StoredValue<Option<Closure<dyn FnMut(js_sys::Array)>>, LocalStorage> =
        StoredValue::new_local(None);
    let measure = move || {
        if !map_alive.get_value() {
            return;
        }
        if let Some(root) = root_ref.get_untracked() {
            let width = root.client_width() as f64;
            if width > 0.0 {
                let next = width < 860.0;
                if narrow.get_untracked() != next {
                    narrow.set(next);
                }
            }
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
        if built.get_untracked() && !user_moved.get_value() {
            let m = model.with_untracked(|m| m.clone());
            let chapter_set = chapter_set_for(&m.world_key);
            let fit = fit_map(&m, width, height, &chapter_set);
            zoom.set(fit.zoom);
            pan.set((fit.pan_x, fit.pan_y));
        }
    };
    Effect::new(move |_| {
        leptos::leptos_dom::helpers::request_animation_frame(move || measure());
    });
    Effect::new(move |_| {
        if built.get() {
            leptos::leptos_dom::helpers::request_animation_frame(move || measure());
        }
    });
    {
        let listener =
            leptos::leptos_dom::helpers::window_event_listener_untyped("resize", move |_| measure());
        on_cleanup(move || listener.remove());
    }
    {
        Effect::new(move |_| {
            if !map_alive.get_value() {
                return;
            }
            let Some(root) = root_ref.get() else {
                return;
            };
            if let Some(old) = resize_observer.get_value() {
                old.disconnect();
            }
            let callback =
                Closure::<dyn FnMut(js_sys::Array)>::new(move |_entries: js_sys::Array| {
                    measure();
                });
            let Ok(observer) = web_sys::ResizeObserver::new(callback.as_ref().unchecked_ref())
            else {
                return;
            };
            observer.observe(&root);
            resize_observer.set_value(Some(observer));
            resize_callback.set_value(Some(callback));
        });
        on_cleanup(move || {
            map_alive.set_value(false);
            if let Some(observer) = resize_observer.get_value() {
                observer.disconnect();
            }
            resize_observer.set_value(None);
            resize_callback.set_value(None);
        });
    }

    // ---- Esc：搜索框内有词先清搜索，否则清选中/关抽屉（窗口级，仅面板持焦点或指针悬停时响应） ----
    {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "keydown",
            move |ev| {
                let ev: web_sys::KeyboardEvent = ev.unchecked_into();
                if ev.key() != "Escape" {
                    return;
                }
                let in_panel = root_ref
                    .get_untracked()
                    .map(|root| {
                        let active = web_sys::window()
                            .and_then(|window| window.document())
                            .and_then(|document| document.active_element());
                        let has_focus = active
                            .as_ref()
                            .map(|element| {
                                let node: &web_sys::Node = element.as_ref();
                                root.contains(Some(node))
                            })
                            .unwrap_or(false);
                        let hovered = root.matches(":hover").unwrap_or(false);
                        has_focus || hovered
                    })
                    .unwrap_or(false);
                if !in_panel {
                    return;
                }
                if !search.get_untracked().trim().is_empty() {
                    search.set(String::new());
                    search_open.set(false);
                    search_index.set(0);
                } else if selected.get_untracked().is_some() {
                    selected.set(None);
                    hovered.set(None);
                }
            },
        );
        on_cleanup(move || listener.remove());
    }

    // ---- 工具条动作 ----
    let fit_current = move || {
        let (width, height) = viewport.get_untracked();
        let m = model.with_untracked(|m| m.clone());
        let chapter_set = chapter_set_for(&m.world_key);
        let fit = fit_map(&m, width, height, &chapter_set);
        zoom.set(fit.zoom);
        pan.set((fit.pan_x, fit.pan_y));
        user_moved.set_value(false);
        persist_now();
    };
    let reset_current = move || {
        fit_current();
        selected.set(None);
        hovered.set(None);
        // 保留搜索词（架构 §4.3）。
    };
    let zoom_step = move |factor: f64| {
        let (width, height) = viewport.get_untracked();
        let (next_zoom, next_x, next_y) =
            zoom_button(zoom.get_untracked(), pan.get_untracked().0, pan.get_untracked().1, width, height, factor);
        zoom.set(next_zoom);
        pan.set((next_x, next_y));
        user_moved.set_value(true);
        persist_now();
    };

    let on_persist = Callback::new(move |_: ()| persist_now());
    let on_persist_soon = Callback::new(move |_: ()| schedule_persist());
    let on_select = Callback::new(move |(id, center): (String, bool)| select_place(id, center));
    let on_retry_locations = Callback::new(move |_: ()| refresh_resource(locs_tick, locs_fresh));
    let on_retry_characters = Callback::new(move |_: ()| refresh_resource(chars_tick, chars_fresh));
    let on_retry_chapters = Callback::new(move |_: ()| refresh_resource(chaps_tick, chaps_fresh));
    let on_open_chapter = Callback::new(move |chapter_id: String| {
        open_chapter(&project_id.get_value(), &chapter_id, &navigate)
    });

    // ---- 派生显示状态 ----
    let show_chrome = Memo::new(move |_| matches!(locations.get(), Some(Ok(ref list)) if !list.is_empty()));
    let show_canvas = Memo::new(move |_| {
        matches!(locations.get(), Some(Ok(ref list)) if !list.is_empty())
            && built.get()
            && !model.with(|m| m.places.is_empty())
    });
    let no_places = move || model.with(|m| m.places.is_empty());

    let active_tab_index = move || {
        let active = active_world.get();
        tabs.with(|list| list.iter().position(|tab| tab.key == active).unwrap_or(0))
    };

    let count_text = move || -> String {
        match locations.get() {
            None => "加载中…".to_string(),
            Some(Err(_)) => "加载失败".to_string(),
            Some(Ok(list)) if list.is_empty() => "0 个地点".to_string(),
            Some(Ok(_)) => {
                let active = active_world.get();
                let total = tabs.with(|list| {
                    list.iter()
                        .find(|tab| tab.key == active)
                        .map(|tab| tab.count)
                        .unwrap_or(0)
                });
                let located = model.with(|m| {
                    if m.world_key == active {
                        m.places.len()
                    } else {
                        0
                    }
                });
                format!("{total} 个地点 · {located} 个已定位")
            }
        }
    };

    // 世界 Tab
    let tabs_view = move || -> AnyView {
        if !show_chrome.get() {
            return view! {}.into_any();
        }
        let tabs_now = tabs.get();
        let active = active_world.get();
        let keys: Vec<String> = tabs_now.iter().map(|tab| tab.key.clone()).collect();
        let items: Vec<AnyView> = tabs_now
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                let key = tab.key.clone();
                let key_click = key.clone();
                let key_keydown = key.clone();
                let keys_for_keydown = keys.clone();
                let label = tab.label.clone();
                let count = tab.count;
                let is_active = active == key;
                let chapter_count = chapter_matches.with(|map| {
                    map.get(&tab.key).map(|ids| ids.len()).unwrap_or(0)
                });
                let tab_id = format!("map-tab-{index}");
                view! {
                    <button
                        type="button"
                        role="tab"
                        id=tab_id
                        data-map-tab=index.to_string()
                        aria-selected=if is_active { "true" } else { "false" }
                        aria-controls="map-panel"
                        tabindex=if is_active { "0" } else { "-1" }
                        class=if is_active { "yz-graph-tab is-active" } else { "yz-graph-tab" }
                        on:click=move |_| switch_world_to(key_click.clone(), true)
                        on:keydown=move |ev: web_sys::KeyboardEvent| {
                            let next_index = match ev.key().as_str() {
                                "ArrowLeft" => (index + keys_for_keydown.len() - 1) % keys_for_keydown.len(),
                                "ArrowRight" => (index + 1) % keys_for_keydown.len(),
                                "Home" => 0,
                                "End" => keys_for_keydown.len() - 1,
                                _ => return,
                            };
                            ev.prevent_default();
                            if let Some(next_key) = keys_for_keydown.get(next_index) {
                                switch_world_to(next_key.clone(), true);
                                focus_tab(next_index);
                            }
                            let _ = &key_keydown;
                        }
                    >
                        <span>{label}</span>
                        <span class="yz-graph-tab-count">{count.to_string()}</span>
                        {(chapter_count > 0).then(|| view! {
                            <span class="yz-map-tab-chapter" aria-hidden="true">
                                {chapter_count.to_string()}
                            </span>
                        })}
                        <span class="yz-map-sr">
                            {(chapter_count > 0).then(|| format!("，本章涉及 {chapter_count} 个地点"))}
                        </span>
                    </button>
                }
                .into_any()
            })
            .collect();
        view! {
            <div class="yz-graph-tabs" role="tablist" aria-label="世界">
                {items.into_iter().collect_view()}
            </div>
        }
        .into_any()
    };

    // 搜索（跨全部世界；最多 8 行「名称 · 世界（· 未定位）」）
    let search_results_view = move || -> AnyView {
        if !search_open.get() || search.get().trim().is_empty() {
            return view! {}.into_any();
        }
        let locs = locations
            .get()
            .and_then(|result| result.ok())
            .unwrap_or_default();
        let query = search.get();
        let results: Vec<Location> = search_locations(&locs, &query, 8)
            .into_iter()
            .cloned()
            .collect();
        if results.is_empty() {
            return view! {
                <div class="yz-graph-search-results" role="listbox" aria-label="搜索结果">
                    <div class="yz-graph-search-empty">"没有找到匹配的地点"</div>
                </div>
            }
            .into_any();
        }
        let active_index = search_index.get().min(results.len() - 1);
        view! {
            <div class="yz-graph-search-results" role="listbox" aria-label="搜索结果">
                {results
                    .iter()
                    .enumerate()
                    .map(|(index, location)| {
                        let id = location.id.clone();
                        let id_click = id.clone();
                        let name = location_name(location);
                        let world_text = world_label(&world_key(location)).to_string();
                        let meta = if coords(location).is_some() {
                            world_text
                        } else {
                            format!("{world_text} · 未定位")
                        };
                        let class = if index == active_index {
                            "yz-graph-search-result is-active"
                        } else {
                            "yz-graph-search-result"
                        };
                        view! {
                            <button
                                type="button"
                                class=class
                                role="option"
                                aria-selected=if index == active_index { "true" } else { "false" }
                                data-loc=id
                                on:mouseenter=move |_| search_index.set(index)
                                on:click=move |_| {
                                    select_place(id_click.clone(), true);
                                    search_open.set(false);
                                }
                            >
                                <span class="yz-graph-search-name">{name}</span>
                                <span class="yz-graph-search-kind">{meta}</span>
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
        }
        .into_any()
    };

    // 工具条（只在 ready 状态出现；内部搜索框的响应式属性不重建输入框）
    let toolbar_view = move || -> AnyView {
        if !show_chrome.get() {
            return view! {}.into_any();
        }
        view! {
            <div class="yz-graph-toolbar">
                <div class="yz-graph-search-wrap">
                    <input
                        type="text"
                        class="yz-graph-search"
                        placeholder="搜索地点名称或标签"
                        aria-label="搜索地点名称或标签"
                        autocomplete="off"
                        prop:value=move || search.get()
                        on:input=move |ev| {
                            let value = ev
                                .target()
                                .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
                                .map(|input| input.value())
                                .unwrap_or_default();
                            search.set(value);
                            search_index.set(0);
                            search_open.set(true);
                        }
                        on:keydown=move |ev: web_sys::KeyboardEvent| {
                            match ev.key().as_str() {
                                "ArrowDown" => {
                                    ev.prevent_default();
                                    let locs = locations
                                        .get_untracked()
                                        .and_then(|result| result.ok())
                                        .unwrap_or_default();
                                    let count = search_locations(&locs, &search.get_untracked(), 8).len();
                                    if count > 0 {
                                        search_index.update(|index| *index = (*index + 1) % count);
                                        search_open.set(true);
                                    }
                                }
                                "ArrowUp" => {
                                    ev.prevent_default();
                                    let locs = locations
                                        .get_untracked()
                                        .and_then(|result| result.ok())
                                        .unwrap_or_default();
                                    let count = search_locations(&locs, &search.get_untracked(), 8).len();
                                    if count > 0 {
                                        search_index.update(|index| *index = (*index + count - 1) % count);
                                        search_open.set(true);
                                    }
                                }
                                "Enter" => {
                                    ev.prevent_default();
                                    let locs = locations
                                        .get_untracked()
                                        .and_then(|result| result.ok())
                                        .unwrap_or_default();
                                    let query = search.get_untracked();
                                    let ids: Vec<String> = search_locations(&locs, &query, 8)
                                        .into_iter()
                                        .map(|location| location.id.clone())
                                        .collect();
                                    if !ids.is_empty() {
                                        let index = search_index.get_untracked().min(ids.len() - 1);
                                        select_place(ids[index].clone(), true);
                                        search_open.set(false);
                                    }
                                }
                                "Escape" => {
                                    if !search.get_untracked().trim().is_empty() {
                                        ev.stop_propagation();
                                        search.set(String::new());
                                        search_open.set(false);
                                        search_index.set(0);
                                    } else {
                                        search_open.set(false);
                                    }
                                }
                                _ => {}
                            }
                        }
                    />
                    {search_results_view}
                </div>
                <div class="yz-graph-actions">
                    <button
                        type="button"
                        class="yz-graph-btn"
                        title="适配视图"
                        aria-label="适配视图"
                        disabled=move || no_places()
                        on:click=move |_| fit_current()
                    >
                        "适配"
                    </button>
                    <button
                        type="button"
                        class="yz-graph-btn"
                        title="重置视图"
                        aria-label="重置视图"
                        disabled=move || no_places()
                        on:click=move |_| reset_current()
                    >
                        "重置"
                    </button>
                    <button
                        type="button"
                        class="yz-graph-btn yz-graph-btn-icon"
                        title="缩小"
                        aria-label="缩小"
                        disabled=move || no_places()
                        on:click=move |_| zoom_step(1.0 / 1.2)
                    >
                        "－"
                    </button>
                    <span class="yz-graph-zoom-value" aria-live="polite">
                        {move || {
                            if no_places() {
                                "—".to_string()
                            } else {
                                format!("{:.0}%", zoom.get() * 100.0)
                            }
                        }}
                    </span>
                    <button
                        type="button"
                        class="yz-graph-btn yz-graph-btn-icon"
                        title="放大"
                        aria-label="放大"
                        disabled=move || no_places()
                        on:click=move |_| zoom_step(1.2)
                    >
                        "＋"
                    </button>
                </div>
            </div>
        }
        .into_any()
    };

    // 画布区状态（加载 / 错误 / 无地点 / 无坐标 / 正常）
    let canvas_overlay = move || -> AnyView {
        match locations.get() {
            None => view! {
                <div class="yz-map-canvas-state">
                    <span class="yz-map-spinner" aria-hidden="true"></span>
                    <span>"加载中…"</span>
                </div>
            }
            .into_any(),
            Some(Err(err)) => view! {
                <div class="yz-map-canvas-state is-error">
                    <ErrorBanner error=err/>
                    <button
                        type="button"
                        class="yz-graph-btn"
                        on:click=move |_| on_retry_locations.run(())
                    >
                        "重试"
                    </button>
                </div>
            }
            .into_any(),
            Some(Ok(list)) if list.is_empty() => view! {
                <div class="yz-map-canvas-state">
                    <EmptyState
                        title="还没有地点".to_string()
                        hint="在「地点」页签创建地点后，可在这里查看世界地图".to_string()
                    />
                </div>
            }
            .into_any(),
            Some(Ok(_)) => {
                if !built.get() {
                    return view! {
                        <div class="yz-map-canvas-state">
                            <span class="yz-map-spinner" aria-hidden="true"></span>
                            <span>"加载中…"</span>
                        </div>
                    }
                    .into_any();
                }
                if model.with(|m| m.places.is_empty()) {
                    return view! {
                        <div class="yz-map-canvas-state">
                            <EmptyState
                                title="地点还没有坐标".to_string()
                                hint="到「地点」页签点「自动分配坐标」，再回来看地图".to_string()
                            />
                        </div>
                    }
                    .into_any();
                }
                view! {}.into_any()
            }
        }
    };

    view! {
        <div class="yz-map" node_ref=root_ref>
            <div class="nm-display-head yz-map-head">
                <h2 class="nm-display-title">"世界地图"</h2>
                <span class="nm-panel-count yz-map-count" aria-live="polite">
                    {count_text}
                </span>
            </div>

            {tabs_view}
            {toolbar_view}

            <div
                class="yz-map-body"
                data-narrow=move || if narrow.get() { "true" } else { "false" }
                role="tabpanel"
                id="map-panel"
                aria-labelledby=move || format!("map-tab-{}", active_tab_index())
            >
                <div class="yz-map-canvas-card" node_ref=canvas_ref>
                    {canvas_overlay}
                    {move || {
                        show_canvas
                            .get()
                            .then(|| {
                                view! {
                                    <MapCanvas
                                        model=model
                                        zoom=zoom
                                        pan=pan
                                        viewport=viewport
                                        selected=selected
                                        hovered=hovered
                                        search=search
                                        chapter_matches=chapter_matches
                                        user_moved=user_moved
                                        on_persist=on_persist
                                        on_persist_soon=on_persist_soon
                                    />
                                    <MapLegend/>
                                }
                            })
                    }}
                </div>
                {move || {
                    show_chrome
                        .get()
                        .then(|| {
                            view! {
                                <MapSide
                                    model=model
                                    locations=locations
                                    characters=characters
                                    chapters=chapters
                                    chapters_meta=chapters_meta
                                    chapter_matches=chapter_matches
                                    selected=selected
                                    on_select=on_select
                                    on_retry_characters=on_retry_characters
                                    on_retry_chapters=on_retry_chapters
                                    on_open_chapter=on_open_chapter
                                />
                            }
                        })
                }}
            </div>
        </div>
    }
}
