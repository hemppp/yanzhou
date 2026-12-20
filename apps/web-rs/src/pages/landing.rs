//! 落地页：整屏毛笔题字 + 「进入」+ 底部「了解更多」。
//!
//! 「了解更多」不再跳转书架，而是在原地展开功能介绍面板（不打断首屏）；
//! 真正进入书架用「进入」按钮或面板底部的「进入书架」。
//! 书架预取与首页导览接续逻辑保持不变。

use leptos::prelude::*;
use wasm_bindgen::JsCast;

/// 「了解更多」面板里的功能清单：(序号, 标题, 说明)。
const MORE_FEATURES: &[(&str, &str, &str)] = &[
    (
        "01",
        "沉浸式写作",
        "章节正文专注书写，支持专注模式与分屏对照；自动保存，字数、今日目标与写作时长实时统计。",
    ),
    (
        "02",
        "AI 伴写",
        "侧栏对话、选中续写与 ghost 预判；自动写作模式可整章推进，随时接管。",
    ),
    (
        "03",
        "资料与设定",
        "人物、地点、道具、大纲与批注集中管理，跨章节引用保持一致。",
    ),
    (
        "04",
        "创作工具",
        "脑洞、简介、抽卡、风格蒸馏，配合扫榜与联网搜索找灵感。",
    ),
    (
        "05",
        "插件系统",
        "内置 26 个插件按需挂载，写作面板自由组合；第三方插件在隔离宿主中运行。",
    ),
    (
        "06",
        "导出与本地优先",
        "整本书按「文件夹 + 章节」导出；数据存放在本机，无需登录，也不依赖云端账号。",
    ),
];

#[component]
pub fn Landing() -> impl IntoView {
    // 落地页是书架的必经入口：挂载后稍晚一点就把书架数据预取进缓存，
    // 用户点「了解更多」时书架直接同步渲染，不再出现「正在整理书架…」。
    //
    // 用 requestIdleCallback 让首屏渲染优先，但**必须带 timeout** ——
    // 落地页有淡入动效，主线程很难真正进入 idle，不带超时的回调
    // 实测 1.5 s 内都不触发，预取就形同虚设。超时值让它在动效跑完之前
    // 一定能发出请求；没有该 API 的内核退回 setTimeout。
    {
        use wasm_bindgen::JsCast;
        let warm = wasm_bindgen::closure::Closure::once(move || {
            crate::services::cache::prefetch_bookshelf();
        });
        let callback: &js_sys::Function = warm.as_ref().unchecked_ref();
        let scheduled = web_sys::window()
            .and_then(|window| {
                js_sys::Reflect::get(
                    &window,
                    &wasm_bindgen::JsValue::from_str("requestIdleCallback"),
                )
                .ok()
                .and_then(|value| value.dyn_into::<js_sys::Function>().ok())
            })
            .and_then(|idle| {
                let options = js_sys::Object::new();
                let _ = js_sys::Reflect::set(
                    &options,
                    &wasm_bindgen::JsValue::from_str("timeout"),
                    &wasm_bindgen::JsValue::from_f64(600.0),
                );
                idle.call2(&js_sys::global(), callback, &options).ok()
            })
            .is_some();
        if !scheduled {
            if let Some(window) = web_sys::window() {
                let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(callback, 400);
            }
        }
        // 浏览器持有回调引用；`once` 执行后自释放，这里只需保证闭包活到那时。
        warm.forget();
    }

    // 首页不自动播放导览。但从别的页面点「首页导览」跳过来时，落地后要接着播。
    {
        use wasm_bindgen::JsCast;
        let start = wasm_bindgen::closure::Closure::once(|| {
            crate::features::tour::resume_pending();
        });
        if let Some(window) = web_sys::window() {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                start.as_ref().unchecked_ref(),
                900,
            );
        }
        start.forget();
    }

    // 「了解更多」：原地展开功能介绍面板，不跳转。
    let show_features = RwSignal::new(false);
    let panel_ref = NodeRef::<leptos::html::Div>::new();
    let more_btn_ref = NodeRef::<leptos::html::Button>::new();
    let was_open = StoredValue::new(false);
    // 打开后把焦点放到面板上；关闭后把焦点还给「了解更多」按钮。
    Effect::new(move |_| {
        let open_now = show_features.get();
        if open_now {
            if let Some(panel) = panel_ref.get() {
                let _ = panel.focus();
            }
        } else if was_open.get_value() {
            if let Some(btn) = more_btn_ref.get() {
                let _ = btn.focus();
            }
        }
        was_open.set_value(open_now);
    });

    view! {
        <div class="landing-page landing-splash">
            <header class="splash-brand">
                <span class="splash-seal" aria-hidden="true">"砚"</span>
                <span class="splash-brand-name">"砚舟"</span>
                <span class="splash-brand-tag">"本地小说写作台"</span>
            </header>

            // 淡墨远山：铺在底部，给首屏一点纸面与水墨的记忆点。
            <svg
                class="splash-mountains"
                viewBox="0 0 1440 320"
                preserveAspectRatio="none"
                aria-hidden="true"
            >
                <path d="M0 250 L150 170 L290 235 L430 140 L590 225 L740 120 L900 220 L1060 155 L1210 230 L1330 185 L1440 240 L1440 320 L0 320 Z" fill="currentColor" opacity="0.06"/>
                <path d="M0 285 L180 225 L340 270 L520 205 L700 268 L880 215 L1060 275 L1240 230 L1440 285 L1440 320 L0 320 Z" fill="currentColor" opacity="0.08"/>
            </svg>

            <h1 class="landing-hero-title splash-title" aria-label="挥笔方遒书写壮阔篇章">
                <span class="splash-col">"挥笔方遒"</span>
                <span class="splash-col">"书写壮阔篇章"</span>
            </h1>
            <p class="splash-subtitle">
                "一方安静的写作台 —— 正文、资料与 AI 同处一屏，数据只留在本机。"
            </p>
            <div class="splash-actions">
                <a class="nm-btn-apple-primary splash-enter-btn" href="/bookshelf">"进入书架"</a>
                <button
                    type="button"
                    class="splash-more"
                    aria-haspopup="dialog"
                    aria-expanded=move || if show_features.get() { "true" } else { "false" }
                    node_ref=more_btn_ref
                    on:click=move |_| show_features.set(true)
                >
                    "了解更多"
                </button>
            </div>
            <p class="splash-footnote">"本地优先 · 无需登录 · 离线可用"</p>

            <Show when=move || show_features.get()>
                <div
                    class="landing-more-backdrop"
                    on:click=move |_| show_features.set(false)
                >
                    <div
                        class="landing-more-panel"
                        role="dialog"
                        aria-modal="true"
                        aria-labelledby="landing-more-title"
                        tabindex="-1"
                        node_ref=panel_ref
                        on:click=|ev| ev.stop_propagation()
                        on:keydown=move |ev| {
                            let key = ev.key();
                            if key == "Escape" {
                                show_features.set(false);
                                return;
                            }
                            // 焦点陷阱：Tab / Shift+Tab 只在弹窗内的可聚焦元素之间循环。
                            if key == "Tab" {
                                let Some(panel) = panel_ref.get_untracked() else { return };
                                let Ok(list) = panel.query_selector_all("a[href], button:not([disabled])") else { return };
                                let count = list.length();
                                if count == 0 {
                                    ev.prevent_default();
                                    return;
                                }
                                let item = |index: u32| list.get(index).and_then(|n| n.dyn_into::<web_sys::Element>().ok());
                                let (Some(first), Some(last)) = (item(0), item(count - 1)) else { return };
                                let same = |a: &web_sys::Element, b: &web_sys::Element| -> bool {
                                    js_sys::Object::is(
                                        a.unchecked_ref::<wasm_bindgen::JsValue>(),
                                        b.unchecked_ref::<wasm_bindgen::JsValue>(),
                                    )
                                };
                                let focus = |el: &web_sys::Element| {
                                    if let Some(html) = el.dyn_ref::<web_sys::HtmlElement>() {
                                        let _ = html.focus();
                                    }
                                };
                                let active = web_sys::window()
                                    .and_then(|w| w.document())
                                    .and_then(|d| d.active_element());
                                let Some(active) = active else { return };
                                if ev.shift_key() {
                                    if same(&active, &first) {
                                        ev.prevent_default();
                                        focus(&last);
                                    }
                                } else if same(&active, &last) {
                                    ev.prevent_default();
                                    focus(&first);
                                }
                            }
                        }
                    >
                        <header class="landing-more-head">
                            <div>
                                <h2 id="landing-more-title" class="landing-more-title">
                                    "砚舟能做什么"
                                </h2>
                                <p class="landing-more-sub">
                                    "本地运行的小说写作台：正文、资料与 AI 放在同一处，数据只存在你自己的机器上。"
                                </p>
                            </div>
                            <button
                                type="button"
                                class="landing-more-close"
                                aria-label="关闭功能介绍"
                                on:click=move |_| show_features.set(false)
                            >
                                "×"
                            </button>
                        </header>

                        <ol class="landing-more-list">
                            {MORE_FEATURES
                                .iter()
                                .map(|(num, title, desc)| {
                                    view! {
                                        <li class="landing-more-row">
                                            <span class="landing-more-num" aria-hidden="true">
                                                {*num}
                                            </span>
                                            <div class="landing-more-body">
                                                <h3 class="landing-more-item-title">{*title}</h3>
                                                <p class="landing-more-desc">{*desc}</p>
                                            </div>
                                        </li>
                                    }
                                })
                                .collect_view()}
                        </ol>

                        <footer class="landing-more-foot">
                            <a
                                class="nm-btn-apple-primary landing-more-enter"
                                href="/bookshelf"
                            >
                                "进入书架"
                            </a>
                            <span class="landing-more-note">"本地优先 · 无需登录"</span>
                        </footer>
                    </div>
                </div>
            </Show>
        </div>
    }
}
