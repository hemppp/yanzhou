//! 活动栏（左侧竖栏），对应 React 版 `DockShell` 的 `ActivityBar`。
//!
//! 信息架构：全部面板入口都直接显示在竖栏里，按 `section`（写作 / 资料 / 工具）
//! 分组并带分组小标题，便于一眼扫到；竖栏可滚动，不把功能藏进二级菜单。
//!
//! 交互约定：
//! - 按钮 36×36 的点击热区，图标 18px；
//! - 悬停 / 键盘聚焦都显示飞出标签（不再叠加原生 `title` 提示框）；
//! - `aria-pressed` 与 `.is-active` 由 dockview 的真实布局同步（见 `DockHost::on_panels_change`）。

use leptos::prelude::*;
use wasm_bindgen::JsCast;

use crate::components::Icon;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivityItem {
    pub key: String,
    pub label: String,
    pub icon: String,
    pub section: String,
}

/// 活动栏。
///
/// - `items`：注册表里当前模式的面板（含分组）；
/// - `active`：当前活动面板 key；
/// - `open`：已打开的面板 key 集合；
/// - `on_select`：点击回调（由页面决定「打开/收起」）。
#[component]
pub fn ActivityBar(
    items: Vec<ActivityItem>,
    active: Signal<Option<String>>,
    open: Signal<Vec<String>>,
    on_select: Callback<String>,
) -> impl IntoView {
    // 按 section 分组，保持首次出现顺序。
    let mut sections: Vec<(String, Vec<ActivityItem>)> = Vec::new();
    for item in items {
        match sections.iter_mut().find(|(name, _)| *name == item.section) {
            Some((_, list)) => list.push(item),
            None => sections.push((item.section.clone(), vec![item])),
        }
    }
    let sections = StoredValue::new(sections);

    // 抽屉式：收起只显示图标（48px），展开显示名称（112px）；偏好持久化。
    let read_expanded = || -> bool {
        web_sys::window()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|s| s.get_item("novelmuse:activity-expanded").ok().flatten())
            .as_deref()
            == Some("1")
    };
    let expanded = RwSignal::new(read_expanded());
    let toggle_expanded = move |_| {
        let next = !expanded.get_untracked();
        expanded.set(next);
        if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            let _ = storage.set_item("novelmuse:activity-expanded", if next { "1" } else { "0" });
        }
    };

    // 悬停 / 聚焦飞出标签：fixed 定位（祖先 overflow:hidden 会裁掉 absolute）。
    let flyout = RwSignal::new(None::<(String, String, f64)>);
    let show_flyout = move |top: f64, label: String, hint: &str| {
        flyout.set(Some((label, hint.to_string(), top)));
    };
    let center_top = |target: Option<web_sys::EventTarget>| -> f64 {
        target
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            .map(|el| {
                let rect_fn = js_sys::Reflect::get(&el, &wasm_bindgen::JsValue::from_str("getBoundingClientRect")).ok();
                rect_fn
                    .and_then(|f| f.dyn_ref::<js_sys::Function>().map(|f| (f.clone(), el.clone())))
                    .and_then(|(f, el)| f.call0(&el).ok())
                    .map(|rect| {
                        let get = |k: &str| {
                            js_sys::Reflect::get(&rect, &wasm_bindgen::JsValue::from_str(k))
                                .ok()
                                .and_then(|v| v.as_f64())
                                .unwrap_or(0.0)
                        };
                        get("top") + get("height") / 2.0
                    })
                    .unwrap_or(0.0)
            })
            .unwrap_or(0.0)
    };

    view! {
        <nav
            class=move || {
                if expanded.get() {
                    "dock-activity-bar is-expanded"
                } else {
                    "dock-activity-bar"
                }
            }
            aria-label="活动栏"
        >
            <button
                type="button"
                class="dock-activity-toggle"
                aria-label=move || if expanded.get() { "收起名称" } else { "展开名称" }
                aria-expanded=move || if expanded.get() { "true" } else { "false" }
                on:click=toggle_expanded
                on:mouseenter=move |ev| {
                    let label = if expanded.get_untracked() { "收起名称" } else { "展开名称" };
                    let hint = if expanded.get_untracked() { "收起" } else { "展开" };
                    show_flyout(center_top(ev.current_target()), label.to_string(), hint);
                }
                on:mouseleave=move |_| flyout.set(None)
                on:focus=move |ev| {
                    let label = if expanded.get_untracked() { "收起名称" } else { "展开名称" };
                    let hint = if expanded.get_untracked() { "收起" } else { "展开" };
                    show_flyout(center_top(ev.current_target()), label.to_string(), hint);
                }
                on:blur=move |_| flyout.set(None)
            >
                <Show when=move || expanded.get()>
                    <Icon name="chevron-left" size=16/>
                </Show>
                <Show when=move || !expanded.get()>
                    <Icon name="chevron-right" size=16/>
                </Show>
                <span class="dock-activity-label">
                    {move || if expanded.get() { "收起" } else { "展开" }}
                </span>
            </button>
            <div class="dock-activity-scroll">
                {sections
                    .get_value()
                    .into_iter()
                    .map(|(section, group)| {
                        let section_label = section.clone();
                        view! {
                            <div class="dock-activity-group">
                                <div class="dock-activity-group-label" aria-hidden="true">
                                    {section_label}
                                </div>
                                {group
                                    .into_iter()
                                    .map(|item| {
                                        let key_for_active = item.key.clone();
                                        let key_for_open = item.key.clone();
                                        let key_for_click = item.key.clone();
                                        let label = item.label.clone();
                                        let label_for_show = label.clone();
                                        let label_for_show_focus = label.clone();
                                        let label_for_text = label.clone();
                                        let icon_name = crate::components::icon_static(&item.icon);
                                        let key_store = StoredValue::new(key_for_open);
                                        let key_active_store = StoredValue::new(key_for_active);
                                        view! {
                                            <button
                                                type="button"
                                                class=move || {
                                                    let key = key_active_store.get_value();
                                                    if active.get().as_deref() == Some(key.as_str()) {
                                                        "dock-activity-item is-active"
                                                    } else {
                                                        "dock-activity-item"
                                                    }
                                                }
                                                aria-label=label.clone()
                                                aria-pressed=move || {
                                                    let key = key_store.get_value();
                                                    open.get().iter().any(|k| k == &key)
                                                }
                                                on:mouseenter=move |ev| {
                                                    let key = key_store.get_value();
                                                    let hint = if open.get().iter().any(|k| k == &key) { "收起" } else { "打开" };
                                                    show_flyout(center_top(ev.current_target()), label_for_show.clone(), hint);
                                                }
                                                on:mouseleave=move |_| flyout.set(None)
                                                on:focus=move |ev| {
                                                    let key = key_store.get_value();
                                                    let hint = if open.get().iter().any(|k| k == &key) { "收起" } else { "打开" };
                                                    show_flyout(center_top(ev.current_target()), label_for_show_focus.clone(), hint);
                                                }
                                                on:blur=move |_| flyout.set(None)
                                                on:click={
                                                    let key = key_for_click;
                                                    move |_| {
                                                        flyout.set(None);
                                                        on_select.run(key.clone());
                                                    }
                                                }
                                            >
                                                <Icon name=icon_name size=16/>
                                                <span class="dock-activity-label">{label_for_text}</span>
                                            </button>
                                        }
                                    })
                                    .collect_view()}
                            </div>
                        }
                    })
                    .collect_view()}
            </div>

            <Show when=move || flyout.get().is_some()>
                {move || {
                    flyout
                        .get()
                        .map(|(label, hint, top)| {
                            view! {
                                <div
                                    class="dock-activity-flyout"
                                    aria-hidden="true"
                                    style=format!("top: {top}px")
                                >
                                    {label}
                                    <span class="dock-activity-flyout-hint">{hint}</span>
                                </div>
                            }
                        })
                }}
            </Show>
        </nav>
    }
}
