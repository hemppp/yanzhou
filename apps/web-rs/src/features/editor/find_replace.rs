//! 查找替换浮层（对应 React `FindReplaceBar.tsx`）。
//!
//! 交互：
//! - `Ctrl/Cmd + F` 打开（监听 window，`EditorHost` 外层即可）；
//! - 输入查找词实时统计匹配数（JS `findMatches`）；
//! - 上一个 / 下一个（`focusMatch`，会选中并滚动到视图）；
//! - 替换 / 全部替换（`replaceMatch`）；
//! - `Esc` 关闭并 `clearSearch`。
//!
//! 高亮说明：当前没有维护持久 Decoration —— “当前匹配”就是 ProseMirror 的
//! 原生选区（`setTextSelection`）。查找框获得焦点时浏览器不一定绘制这段选区，
//! 但滚动定位仍然生效；如需常驻高亮，后续可在 JS 侧加 DecorationSet。
//!
//! 本组件独立取“活动编辑器”（`with_active_editor`），因此不需要把 `mount_id`
//! 从 `EditorHost` 逐层透传；协调者只需把它与 `EditorHost` 放在同一页面。

use leptos::portal::Portal;
use leptos::prelude::*;
use wasm_bindgen::JsCast;

use super::{active_selection_snapshot, with_active_editor};

/// 由 `FindReplaceBar` 在 documentElement 上打标记，供选区气泡菜单跳过。
fn set_find_open(open: bool) {
    if let Some(root) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
    {
        if open {
            let _ = root.set_attribute("data-nm-find-open", "1");
        } else {
            let _ = root.remove_attribute("data-nm-find-open");
        }
    }
}

#[component]
pub fn FindReplaceBar() -> impl IntoView {
    let open = RwSignal::new(false);
    let find_text = RwSignal::new(String::new());
    let replace_text = RwSignal::new(String::new());
    let count = RwSignal::new(0u32);
    // 当前匹配索引（0 基）；显示时 +1。
    let current = RwSignal::new(0i32);
    let find_ref = NodeRef::<leptos::html::Input>::new();

    let close = move || {
        set_find_open(false);
        open.set(false);
        count.set(0);
        current.set(0);
        let _ = with_active_editor(|handle| handle.clear_search());
        let _ = with_active_editor(|handle| handle.focus());
    };

    // 重新统计匹配；返回数量。
    let recount = move |query: &str| {
        let n = with_active_editor(|handle| handle.find_matches(query)).unwrap_or(0);
        count.set(n);
        if n == 0 {
            current.set(0);
        } else if current.get_untracked() >= n as i32 {
            current.set(n as i32 - 1);
        }
        n
    };

    // 上一个 / 下一个（delta = -1 / +1）。
    let go = move |delta: i32| {
        let query = find_text.get_untracked();
        let n = count.get_untracked();
        if query.is_empty() || n == 0 {
            return;
        }
        let total = n as i32;
        let next = ((current.get_untracked() + delta) % total + total) % total;
        let selected =
            with_active_editor(|handle| handle.focus_match(&query, next as u32)).unwrap_or(-1);
        if selected >= 0 {
            current.set(selected);
        }
        if let Some(input) = find_ref.get_untracked() {
            let _ = input.focus();
        }
    };

    // 替换一个 / 全部。
    let do_replace = move |all: bool| {
        let query = find_text.get_untracked();
        if query.is_empty() || count.get_untracked() == 0 {
            return;
        }
        let replacement = replace_text.get_untracked();
        let _ = with_active_editor(|handle| handle.replace_match(&query, &replacement, all));
        // 替换会改变文档，重新扫描匹配并尽量保持当前位置。
        let n = recount(&query);
        if n > 0 {
            let index = current.get_untracked().clamp(0, n as i32 - 1);
            let selected =
                with_active_editor(|handle| handle.focus_match(&query, index as u32)).unwrap_or(-1);
            if selected >= 0 {
                current.set(selected);
            }
        }
        if let Some(input) = find_ref.get_untracked() {
            let _ = input.focus();
        }
    };

    // ---- Ctrl/Cmd + F 打开，Esc 关闭 ----
    {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "keydown",
            move |ev| {
                let ev: web_sys::KeyboardEvent = ev.unchecked_into();
                let key = ev.key().to_lowercase();
                if (ev.ctrl_key() || ev.meta_key()) && key == "f" {
                    ev.prevent_default();
                    if !open.get_untracked() {
                        // 有选中文字时预填查找词（与常见编辑器一致）。
                        if let Some(snapshot) = active_selection_snapshot() {
                            if !snapshot.empty && !snapshot.text.trim().is_empty() {
                                find_text.set(snapshot.text);
                            }
                        }
                        set_find_open(true);
                        open.set(true);
                        let query = find_text.get_untracked();
                        let n = recount(&query);
                        if n > 0 {
                            let selected = with_active_editor(|handle| {
                                handle.focus_match(&query, 0)
                            })
                            .unwrap_or(-1);
                            if selected >= 0 {
                                current.set(selected);
                            }
                        }
                    } else if let Some(input) = find_ref.get_untracked() {
                        let _ = input.focus();
                    }
                } else if key == "escape" && open.get_untracked() {
                    ev.prevent_default();
                    close();
                }
            },
        );
        on_cleanup(move || listener.remove());
    }

    // ---- 编辑器内输入时刷新匹配数（查找条打开时） ----
    {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "input",
            move |ev| {
                if !open.get_untracked() {
                    return;
                }
                // 查找/替换输入框自身的 input 事件不触发重扫。
                if ev
                    .target()
                    .map(|t| t.dyn_into::<web_sys::HtmlInputElement>().is_ok())
                    .unwrap_or(false)
                {
                    return;
                }
                let query = find_text.get_untracked();
                if !query.is_empty() {
                    let _ = recount(&query);
                }
            },
        );
        on_cleanup(move || listener.remove());
    }

    // documentElement 上的标记与 open 同步（组件被程序化卸载时也清掉）。
    Effect::new(move |_| set_find_open(open.get()));
    // 动态挂载的 input 不一定触发 autofocus（浏览器行为不一致），这里补一次聚焦。
    Effect::new(move |_| {
        if open.get() {
            if let Some(input) = find_ref.get() {
                let _ = input.focus();
            }
        }
    });
    on_cleanup(|| set_find_open(false));

    let on_keydown = move |ev: web_sys::KeyboardEvent| {
        let key = ev.key().to_lowercase();
        if key == "enter" {
            ev.prevent_default();
            if ev.shift_key() {
                go(-1);
            } else {
                go(1);
            }
        } else if key == "escape" {
            ev.prevent_default();
            close();
        }
    };

    let counter_text = move || {
        if find_text.get().is_empty() {
            String::new()
        } else if count.get() == 0 {
            "0 / 0".to_string()
        } else {
            format!("{} / {}", current.get() + 1, count.get())
        }
    };

    view! {
        <Show when=move || open.get()>
            <Portal>
                <div
                    class="nm-find-bar fixed right-3 top-3 z-[9999] w-[420px] max-w-[calc(100vw-24px)] rounded-xl border border-border bg-card p-2 shadow-2xl"
                    role="dialog"
                    aria-label="查找替换"
                >
                    <div class="flex items-center gap-1.5">
                        <input
                            node_ref=find_ref
                            type="text"
                            class="min-w-0 flex-1 rounded-md border border-border bg-transparent px-2 py-1 text-xs outline-none"
                            placeholder="查找…"
                            aria-label="查找内容"
                            autofocus=true
                            prop:value=move || find_text.get()
                            on:input=move |ev| {
                                let query = event_target_value(&ev);
                                find_text.set(query.clone());
                                let n = recount(&query);
                                if n > 0 {
                                    let selected = with_active_editor(|handle| {
                                        handle.focus_match(&query, 0)
                                    })
                                    .unwrap_or(-1);
                                    if selected >= 0 {
                                        current.set(selected);
                                    }
                                }
                            }
                            on:keydown=on_keydown
                        />
                        <span class="shrink-0 px-1 text-[10px] tabular-nums text-muted-foreground">
                            {counter_text}
                        </span>
                        <button
                            type="button"
                            class="shrink-0 rounded px-1.5 py-0.5 text-xs hover:bg-muted disabled:opacity-40"
                            title="上一个（Shift+Enter）"
                            aria-label="上一个匹配"
                            disabled=move || count.get() == 0
                            on:click=move |_| go(-1)
                        >
                            "↑"
                        </button>
                        <button
                            type="button"
                            class="shrink-0 rounded px-1.5 py-0.5 text-xs hover:bg-muted disabled:opacity-40"
                            title="下一个（Enter）"
                            aria-label="下一个匹配"
                            disabled=move || count.get() == 0
                            on:click=move |_| go(1)
                        >
                            "↓"
                        </button>
                        <button
                            type="button"
                            class="shrink-0 rounded px-1.5 py-0.5 text-xs hover:bg-muted"
                            title="关闭（Esc）"
                            aria-label="关闭查找替换"
                            on:click=move |_| close()
                        >
                            "×"
                        </button>
                    </div>
                    <div class="mt-1.5 flex items-center gap-1.5">
                        <input
                            type="text"
                            class="min-w-0 flex-1 rounded-md border border-border bg-transparent px-2 py-1 text-xs outline-none"
                            placeholder="替换为…"
                            aria-label="替换为"
                            prop:value=move || replace_text.get()
                            on:input=move |ev| replace_text.set(event_target_value(&ev))
                            on:keydown=on_keydown
                        />
                        <button
                            type="button"
                            class="shrink-0 rounded px-2 py-1 text-[10px] hover:bg-muted disabled:opacity-40"
                            title="替换当前（Enter）"
                            aria-label="替换当前"
                            disabled=move || count.get() == 0
                            on:click=move |_| do_replace(false)
                        >
                            "替换"
                        </button>
                        <button
                            type="button"
                            class="shrink-0 rounded px-2 py-1 text-[10px] hover:bg-muted disabled:opacity-40"
                            title="全部替换"
                            aria-label="全部替换"
                            disabled=move || count.get() == 0
                            on:click=move |_| do_replace(true)
                        >
                            "全部替换"
                        </button>
                    </div>
                </div>
            </Portal>
        </Show>
    }
}
