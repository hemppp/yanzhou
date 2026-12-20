//! 通栏状态栏，对应 React 版 `ProjectLayout` 的 `footer.shell-statusbar`。
//!
//! 左组：保存态（● 已保存 / 保存中…）· 项目总字数 · 今日目标 · 分隔 · 当前模式；
//! 右组：本次写作时长与速度 · 本机时间（每分钟刷新）。

use leptos::prelude::*;
use wasm_bindgen::JsCast;

use crate::components::Icon;

#[component]
pub fn StatusBar(
    saving: Signal<bool>,
    word_count: Signal<i64>,
    mode_label: Signal<String>,
    /// 今日已写字数（本地累计）。
    #[prop(optional, into)]
    today_words: Signal<i64>,
    /// 每日目标字数；0 表示未设。
    #[prop(optional, into)]
    daily_goal: Signal<i64>,
    /// 本次写作：已用秒数与会话字数。
    #[prop(optional, into)]
    session: Signal<(i64, i64)>,
    /// 当前章「最后修改 HH:MM」文案；空串时不渲染。
    #[prop(optional)]
    last_modified: Option<Signal<String>>,
    /// 快捷短语条数：为 0 时底部条隐藏，这里补一个入口用于展开添加。
    #[prop(optional, into)]
    quick_phrase_count: Option<Signal<usize>>,
    /// 点击状态栏「快捷短语」入口时回调（展开底部快捷短语区）。
    #[prop(optional)]
    on_open_phrases: Option<Callback<()>>,
) -> impl IntoView {
    let clock = RwSignal::new(current_time());
    // 保存完成瞬间触发一次「朱砂落印」微动效：saving true → false。
    let stamped = RwSignal::new(false);
    let was_saving = StoredValue::new(false);
    Effect::new(move |_| {
        let now_saving = saving.get();
        if was_saving.get_value() && !now_saving {
            stamped.set(true);
            if let Some(window) = web_sys::window() {
                let clear = wasm_bindgen::closure::Closure::once_into_js(move || {
                    let _ = stamped.try_set(false);
                });
                let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                    clear.unchecked_ref::<js_sys::Function>(),
                    700,
                );
            }
        }
        was_saving.set_value(now_saving);
    });
    // 每 30 秒刷新一次时间；组件卸载时清掉定时器。
    {
        let interval = web_sys::window().and_then(|w| {
            let cb = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || {
                clock.set(current_time());
            });
            let id = w
                .set_interval_with_callback_and_timeout_and_arguments_0(
                    cb.as_ref().unchecked_ref(),
                    30_000,
                )
                .ok();
            cb.forget();
            id
        });
        on_cleanup(move || {
            if let (Some(window), Some(id)) = (web_sys::window(), interval) {
                window.clear_interval_with_handle(id);
            }
        });
    }

    view! {
        <footer class="shell-statusbar" role="contentinfo">
            <div class="shell-statusbar-group">
                <span class="shell-statusbar-item" title="自动保存状态">
                    <span
                        class=move || {
                            if saving.get() {
                                "shell-save-seal is-saving"
                            } else if stamped.get() {
                                "shell-save-seal is-saved is-stamped"
                            } else {
                                "shell-save-seal is-saved"
                            }
                        }
                        aria-hidden="true"
                    >
                        {move || if saving.get() { "…" } else { "存" }}
                    </span>
                    {move || if saving.get() { "保存中…" } else { "已保存" }}
                </span>
                <span class="shell-statusbar-item" title="项目总字数">
                    {move || format_word_count(word_count.get())} " 字"
                </span>
                <span
                    class="shell-statusbar-item"
                    title=move || {
                        let goal = daily_goal.get();
                        if goal > 0 {
                            format!("今日已写 {} 字，目标 {goal} 字", today_words.get())
                        } else {
                            "今日已写字数；可在设置 → 通用里设置每日目标".to_string()
                        }
                    }
                >
                    <span>"今日 "</span>
                    {move || today_words.get()}
                    // 注意：`view!` 属性里的裸 `>` 会提前闭合标签，
                    // 比较运算用花括号包成块（括号会被 lint 判为多余）。
                    <Show when=move || { daily_goal.get() > 0 }>
                        <span style="opacity:0.6">
                            {move || format!(" / {}", daily_goal.get())}
                        </span>
                    </Show>
                </span>
                <span class="shell-statusbar-divider" aria-hidden="true"></span>
                <span class="shell-statusbar-item is-remote">{move || mode_label.get()}</span>
            </div>
            <div class="shell-statusbar-group">
                <Show when=move || {
                    quick_phrase_count
                        .map(|count| count.get() == 0)
                        .unwrap_or(false)
                        && on_open_phrases.is_some()
                }>
                    <button
                        type="button"
                        class="shell-statusbar-btn"
                        title="快捷短语：0 条时底部条隐藏，点这里展开添加"
                        on:click=move |_| {
                            if let Some(callback) = on_open_phrases {
                                callback.run(());
                            }
                        }
                    >
                        <Icon name="zap" size=11/>
                        <span>"快捷短语"</span>
                    </button>
                    <span class="shell-statusbar-divider" aria-hidden="true"></span>
                </Show>
                <Show when=move || { session.get().0 >= 60 }>
                    <span class="shell-statusbar-item" title="本次写作时长与平均速度">
                        {move || {
                            let (secs, words) = session.get();
                            let minutes = secs / 60;
                            let speed = if secs > 0 {
                                (words as f64 / (secs as f64 / 60.0)).round() as i64
                            } else {
                                0
                            };
                            format!("{} 分钟 · {speed} 字/分", minutes.max(1))
                        }}
                    </span>
                    <span class="shell-statusbar-divider" aria-hidden="true"></span>
                </Show>
                <Show when=move || {
                    last_modified
                        .map(|text| !text.get().is_empty())
                        .unwrap_or(false)
                }>
                    <span class="shell-statusbar-item" title="本章最后修改时间">
                        {move || last_modified.map(|text| text.get()).unwrap_or_default()}
                    </span>
                    <span class="shell-statusbar-divider" aria-hidden="true"></span>
                </Show>
                <span class="shell-statusbar-item" title="本机时间">
                    {move || clock.get()}
                </span>
            </div>
        </footer>
    }
}

/// 与 React 版 `formatWordCount` 同口径（万以上转 `x.x 万`）。
fn format_word_count(count: i64) -> String {
    if count >= 10_000 {
        format!("{:.1} 万", count as f64 / 10_000.0)
    } else {
        count.to_string()
    }
}

fn current_time() -> String {
    let date = js_sys::Date::new_0();
    format!(
        "{:02}:{:02}",
        date.get_hours() as u32 % 24,
        date.get_minutes()
    )
}
