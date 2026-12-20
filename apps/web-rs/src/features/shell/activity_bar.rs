//! 活动栏（左侧竖栏），对应 React 版 `DockShell` 的 `ActivityBar`。
//!
//! 信息架构：高频入口（章节 / AI 对话 / 大纲 / 角色 / 统计）常驻「常用」分组，
//! 其余面板收进「更多」分组，展开后仍按 `section`（写作 / 资料 / 工具）分组并带
//! 分组小标题，避免 20 多个同款图标一屏堆满、只能靠悬停辨认。
//!
//! 交互约定：
//! - 按钮 36×36 的点击热区，图标 18px；
//! - 悬停 / 键盘聚焦都显示飞出标签（不再叠加原生 `title` 提示框）；
//! - `aria-pressed` 与 `.is-active` 由 dockview 的真实布局同步（见 `DockHost::on_panels_change`）；
//! - 当前活动面板不在常用里时，「更多」自动保持展开，选中项始终可见。

use leptos::prelude::*;
use wasm_bindgen::JsCast;

use crate::components::Icon;

/// 常驻活动栏的高频入口（按此顺序显示）。
const PINNED: &[&str] = &["chapters", "ai-chat", "outline", "characters", "stats"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivityItem {
    pub key: String,
    pub label: String,
    pub icon: String,
    pub section: String,
}

fn center_top(target: Option<web_sys::EventTarget>) -> f64 {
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
}

fn render_activity_item(
    item: ActivityItem,
    active: Signal<Option<String>>,
    open: Signal<Vec<String>>,
    flyout: RwSignal<Option<(String, String, f64)>>,
    on_select: Callback<String>,
) -> AnyView {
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
                if open.get().iter().any(|k| k == &key) { "true" } else { "false" }
            }
            on:mouseenter=move |ev| {
                let key = key_store.get_value();
                let hint = if open.get().iter().any(|k| k == &key) { "收起" } else { "打开" };
                flyout.set(Some((label_for_show.clone(), hint.to_string(), center_top(ev.current_target()))));
            }
            on:mouseleave=move |_| flyout.set(None)
            on:focus=move |ev| {
                let key = key_store.get_value();
                let hint = if open.get().iter().any(|k| k == &key) { "收起" } else { "打开" };
                flyout.set(Some((label_for_show_focus.clone(), hint.to_string(), center_top(ev.current_target()))));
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
    .into_any()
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
    // 拆成「常用」与「更多（按 section 分组，保持首次出现顺序）」。
    let mut pinned: Vec<ActivityItem> = Vec::new();
    let mut rest: Vec<(String, Vec<ActivityItem>)> = Vec::new();
    for item in items {
        if PINNED.contains(&item.key.as_str()) {
            pinned.push(item);
            continue;
        }
        match rest.iter_mut().find(|(name, _)| *name == item.section) {
            Some((_, list)) => list.push(item),
            None => rest.push((item.section.clone(), vec![item])),
        }
    }
    pinned.sort_by_key(|item| {
        PINNED
            .iter()
            .position(|key| *key == item.key.as_str())
            .unwrap_or(usize::MAX)
    });
    let rest_keys: Vec<String> = rest
        .iter()
        .flat_map(|(_, items)| items.iter().map(|item| item.key.clone()))
        .collect();
    let pinned = StoredValue::new(pinned);
    let rest = StoredValue::new(rest);
    let rest_keys = StoredValue::new(rest_keys);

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

    // 「更多」分组开合；活动面板在更多里时自动保持展开（正文等非活动栏面板不算）。
    let show_more = RwSignal::new(false);
    let more_active = move || {
        active
            .get()
            .map(|key| rest_keys.with_value(|keys| keys.contains(&key)))
            .unwrap_or(false)
    };
    let more_open = move || show_more.get() || more_active();

    // 悬停 / 聚焦飞出标签：fixed 定位（祖先 overflow:hidden 会裁掉 absolute）。
    let flyout = RwSignal::new(None::<(String, String, f64)>);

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
                    flyout.set(Some((label.to_string(), hint.to_string(), center_top(ev.current_target()))));
                }
                on:mouseleave=move |_| flyout.set(None)
                on:focus=move |ev| {
                    let label = if expanded.get_untracked() { "收起名称" } else { "展开名称" };
                    let hint = if expanded.get_untracked() { "收起" } else { "展开" };
                    flyout.set(Some((label.to_string(), hint.to_string(), center_top(ev.current_target()))));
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
                <div class="dock-activity-group">
                    <div class="dock-activity-group-label" aria-hidden="true">
                        "常用"
                    </div>
                    {move || {
                        pinned
                            .get_value()
                            .into_iter()
                            .map(|item| {
                                render_activity_item(item, active, open, flyout, on_select)
                            })
                            .collect_view()
                    }}
                </div>

                <Show when=move || !rest.get_value().is_empty()>
                    <button
                        type="button"
                        class=move || {
                            if more_open() {
                                "dock-activity-item dock-activity-more is-open"
                            } else {
                                "dock-activity-item dock-activity-more"
                            }
                        }
                        aria-label=move || if more_open() { "收起更多功能" } else { "更多功能" }
                        aria-expanded=move || if more_open() { "true" } else { "false" }
                        on:mouseenter=move |ev| {
                            let hint = if more_open() { "收起" } else { "展开" };
                            flyout.set(Some((
                                if more_open() { "收起更多".to_string() } else { "更多功能".to_string() },
                                hint.to_string(),
                                center_top(ev.current_target()),
                            )));
                        }
                        on:mouseleave=move |_| flyout.set(None)
                        on:focus=move |ev| {
                            let hint = if more_open() { "收起" } else { "展开" };
                            flyout.set(Some((
                                if more_open() { "收起更多".to_string() } else { "更多功能".to_string() },
                                hint.to_string(),
                                center_top(ev.current_target()),
                            )));
                        }
                        on:blur=move |_| flyout.set(None)
                        on:click=move |_| {
                            flyout.set(None);
                            show_more.update(|open| *open = !*open);
                        }
                    >
                        <Icon name="ellipsis" size=16/>
                        <span class="dock-activity-label">
                            {move || if more_open() { "收起更多" } else { "更多" }}
                        </span>
                    </button>
                </Show>

                <Show when=move || more_open()>
                    {move || {
                        rest.get_value()
                            .into_iter()
                            .map(|(section, group)| {
                                view! {
                                    <div class="dock-activity-group dock-activity-group-more">
                                        <div class="dock-activity-group-label" aria-hidden="true">
                                            {section}
                                        </div>
                                        {group
                                            .into_iter()
                                            .map(|item| {
                                                render_activity_item(item, active, open, flyout, on_select)
                                            })
                                            .collect_view()}
                                    </div>
                                }
                            })
                            .collect_view()
                    }}
                </Show>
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
