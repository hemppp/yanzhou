//! 命令面板（Ctrl/Cmd + K），对应 React 版 `ui/CommandPalette`。
//!
//! 三类条目：
//! 1. 页面跳转（书架 / 设置 / 首页）；
//! 2. 插件/内置面板（来自 Rust 注册表，按当前项目模式过滤）——回车即打开面板；
//! 3. 插件命令（`CommandDef.run`）——执行注册的回调。
//!
//! 注册表从 context 取；若当前不在项目页（没有 registry），只显示页面跳转。

use leptos::prelude::*;
use leptos_router::hooks::use_navigate;
use leptos_router::NavigateOptions;
use wasm_bindgen::JsCast;

use crate::features::plugins::{use_plugin_registry, ProjectMode};

struct NavCommand {
    label: &'static str,
    hint: &'static str,
    path: &'static str,
}

const NAV_COMMANDS: &[NavCommand] = &[
    NavCommand { label: "书架", hint: "全部作品", path: "/bookshelf" },
    NavCommand { label: "设置", hint: "通用 / 外观 / AI / 插件", path: "/settings" },
    NavCommand { label: "首页", hint: "产品介绍", path: "/" },
];

#[derive(Clone)]
enum Entry {
    Nav { label: String, hint: String, path: &'static str },
    Panel { key: String, label: String, hint: String },
    Command { title: String, id: String },
    /// 新手引导：`id` 决定播放哪一套步骤。
    Tour { id: crate::features::tour::TourId, label: &'static str },
}

#[component]
pub fn CommandPalette() -> impl IntoView {
    let open = RwSignal::new(false);
    let query = RwSignal::new(String::new());
    let registry = use_plugin_registry();

    // 全局快捷键：Ctrl/Cmd + K 切换；Esc 关闭。
    {
        let handler = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(move |ev: web_sys::KeyboardEvent| {
            let key = ev.key().to_lowercase();
            if (ev.ctrl_key() || ev.meta_key()) && key == "k" {
                ev.prevent_default();
                open.update(|v| *v = !*v);
            } else if key == "escape" {
                open.set(false);
            }
        });
        if let Some(window) = web_sys::window() {
            let _ = window.add_event_listener_with_callback(
                "keydown",
                handler.as_ref().unchecked_ref(),
            );
            handler.forget();
        }
    }

    // 面板与插件命令：项目模式从 localStorage 读取（与项目页写入的一致），
    // 读不到时按 manual 处理（绝大多数使用场景）。
    let entries = Signal::derive(move || {
        let mode = current_project_mode();
        let mut list: Vec<Entry> = NAV_COMMANDS
            .iter()
            .map(|c| Entry::Nav {
                label: c.label.to_string(),
                hint: c.hint.to_string(),
                path: c.path,
            })
            .collect();
        for panel in registry.panels_for(mode) {
            if panel.key == "editor" {
                continue;
            }
            list.push(Entry::Panel {
                key: panel.key.clone(),
                label: panel.label.clone(),
                hint: "打开面板".to_string(),
            });
        }
        for command in registry.commands_for(mode) {
            list.push(Entry::Command {
                title: command.title.clone(),
                id: command.id.clone(),
            });
        }
        // 新手引导：三套步骤都能在这里重新播放（首页那套只在首次自动播）。
        list.push(Entry::Tour {
            id: crate::features::tour::TourId::Home,
            label: crate::features::tour::label(crate::features::tour::TourId::Home),
        });
        list.push(Entry::Tour {
            id: crate::features::tour::TourId::Bookshelf,
            label: crate::features::tour::label(crate::features::tour::TourId::Bookshelf),
        });
        list.push(Entry::Tour {
            id: crate::features::tour::TourId::Project,
            label: crate::features::tour::label(crate::features::tour::TourId::Project),
        });
        list
    });

    let filtered = Signal::derive(move || {
        let q = query.get().to_lowercase();
        entries
            .get()
            .into_iter()
            .filter(|entry| match entry {
                Entry::Nav { label, hint, .. } => {
                    q.is_empty()
                        || label.to_lowercase().contains(&q)
                        || hint.to_lowercase().contains(&q)
                }
                Entry::Panel { label, .. } => q.is_empty() || label.to_lowercase().contains(&q),
                Entry::Command { title, .. } => q.is_empty() || title.to_lowercase().contains(&q),
                Entry::Tour { label, .. } => q.is_empty() || label.to_lowercase().contains(&q),
            })
            .collect::<Vec<_>>()
    });

    view! {
        <Show when=move || open.get()>
            <div
                class="nm-command-palette fixed inset-0 flex items-start justify-center bg-black/30 px-4 pt-[12vh]"
                role="dialog"
                aria-modal="true"
                aria-label="命令面板"
                on:click=move |_| open.set(false)
            >
                <div
                    class="nm-command-palette-card w-full max-w-lg overflow-hidden rounded-xl border border-border bg-card shadow-2xl"
                    on:click=move |ev| ev.stop_propagation()
                >
                    <input
                        class="w-full border-b border-border bg-transparent px-4 py-3 text-sm outline-none"
                        placeholder="搜索命令、面板或页面…"
                        prop:value=move || query.get()
                        on:input=move |ev| query.set(event_target_value(&ev))
                        autofocus=true
                    />
                    <ul class="max-h-80 overflow-y-auto py-1">
                        {move || {
                            filtered
                                .get()
                                .into_iter()
                                .map(|entry| view! { <PaletteRow entry=entry open=open/> })
                                .collect_view()
                        }}
                    </ul>
                    <div class="border-t border-border px-4 py-2 text-xs text-muted-foreground">
                        "Enter 打开 · Esc 关闭 · Ctrl/Cmd+K 呼出"
                    </div>
                </div>
            </div>
        </Show>
    }
}

#[component]
fn PaletteRow(entry: Entry, open: RwSignal<bool>) -> impl IntoView {
    let navigate = use_navigate();
    let registry = use_plugin_registry();
    let (label, hint, kind) = match &entry {
        Entry::Nav { label, hint, .. } => (label.clone(), hint.clone(), "页面"),
        Entry::Panel { label, hint, .. } => (label.clone(), hint.clone(), "面板"),
        Entry::Command { title, .. } => (title.clone(), "插件命令".to_string(), "命令"),
        Entry::Tour { label, .. } => (label.to_string(), "分步介绍功能".to_string(), "引导"),
    };

    let run = move |_| {
        match &entry {
            Entry::Nav { path, .. } => {
                if *path == "/settings" {
                    crate::features::settings::remember_settings_return_path();
                }
                navigate(path, NavigateOptions::default());
            }
            Entry::Panel { key, .. } => {
                crate::features::shell::open_panel(key);
            }
            Entry::Command { id, .. } => {
                // 通过注册表执行：commands() 里找到同 id 的回调。
                for command in registry.commands() {
                    if &command.id == id {
                        command.run.run(());
                        break;
                    }
                }
            }
            Entry::Tour { id, .. } => {
                // 不在目标页时会先跳转，落地后再播放；创作台导览需要真实项目，
                // 在书架/首页点它只会提示。
                if !crate::features::tour::start_tour(*id) {
                    crate::components::push_toast(
                        crate::components::ToastKind::Info,
                        "请先打开一本书，再观看创作台导览",
                    );
                }
            }
        }
        open.set(false);
    };

    view! {
        <li>
            <button
                class="flex w-full items-center justify-between gap-3 px-4 py-2 text-left text-sm hover:bg-muted"
                on:click=run
            >
                <span class="truncate">{label}</span>
                <span class="shrink-0 text-xs text-muted-foreground">{kind} " · " {hint}</span>
            </button>
        </li>
    }
}

fn current_project_mode() -> ProjectMode {
    // 项目页把当前项目模式写进 localStorage（见 pages::project），避免命令面板
    // 为了读一个枚举再发一次请求。
    web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|s| s.get_item("nm:web-rs:project-mode").ok().flatten())
        .map(|value| ProjectMode::from_optional(Some(value.as_str())))
        .unwrap_or(ProjectMode::Manual)
}
