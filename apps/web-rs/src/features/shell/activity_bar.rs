//! 活动栏（左侧竖栏），对应 React 版 `DockShell` 的 `ActivityBar`。
//!
//! 结构逐项对齐：按 `section` 分组（写作/资料/工具…），每项 = 图标按钮 +
//! `title`/`aria-label`/`aria-pressed`，悬停飞出文字标签。
//!
//! 样式复用 `dock-activity-*` 类（`dist/assets/project.css` 已包含）。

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
/// - `items`：注册表里当前模式的面板；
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

    // 悬停飞出标签：fixed 定位（祖先 overflow:hidden 会裁掉 absolute）。
    let flyout = RwSignal::new(None::<(String, bool, f64)>);
    let show = move |ev: web_sys::MouseEvent, label: String, is_open: bool| {
        let top = ev
            .current_target()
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
            .unwrap_or(0.0);
        flyout.set(Some((label, is_open, top)));
    };

    view! {
        <nav class="dock-activity-bar" aria-label="活动栏">
            <div class="dock-activity-scroll">
                {sections
                    .get_value()
                    .into_iter()
                    .map(|(section, group)| {
                        view! {
                            <div class="dock-activity-group">
                                <div class="dock-activity-group-label" aria-hidden="true">
                                    {section}
                                </div>
                                {group
                                    .into_iter()
                                    .map(|item| {
                                        let key_for_active = item.key.clone();
                                        let key_for_open = item.key.clone();
                                        let key_for_click = item.key.clone();
                                        let label = item.label.clone();
                                        let label_for_title = label.clone();
                                        let label_for_show = label.clone();
                                        // Icon 的 name 是 &'static str：注册表图标名有限，用静态表映射。
                                        let icon_name = crate::components::icon_static(&item.icon);
                                        // 多处闭包都要用：存成 StoredValue（Copy）。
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
                                                title=move || {
                                                    let key = key_store.get_value();
                                                    if open.get().iter().any(|k| k == &key) {
                                                        format!("{label_for_title}（点击收起）")
                                                    } else {
                                                        format!("{label_for_title}（点击打开）")
                                                    }
                                                }
                                                aria-label=label.clone()
                                                aria-pressed=move || {
                                                    let key = key_store.get_value();
                                                    open.get().iter().any(|k| k == &key)
                                                }
                                                on:mouseenter=move |ev| {
                                                    let key = key_store.get_value();
                                                    let opened = open.get().iter().any(|k| k == &key);
                                                    show(ev, label_for_show.clone(), opened);
                                                }
                                                on:mouseleave=move |_| flyout.set(None)
                                                on:focus=move |_| flyout.set(None)
                                                on:blur=move |_| flyout.set(None)
                                                on:click={
                                                    let key = key_for_click;
                                                    move |_| {
                                                        flyout.set(None);
                                                        on_select.run(key.clone());
                                                    }
                                                }
                                            >
                                                <Icon name=icon_name size=18/>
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
                        .map(|(label, is_open, top)| {
                            view! {
                                <div
                                    class="dock-activity-flyout"
                                    aria-hidden="true"
                                    style=format!("top: {top}px")
                                >
                                    {label}
                                    <span class="dock-activity-flyout-hint">
                                        {if is_open { "收起" } else { "打开" }}
                                    </span>
                                </div>
                            }
                        })
                }}
            </Show>
        </nav>
    }
}
