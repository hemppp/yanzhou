//! 快捷短语（对应 React 版 `editor/panels/QuickPhrasePanel.tsx`）。
//!
//! 数据面：项目里的角色 / 地点 / 物品名称（各取前几条）+ 用户自定义短语
//! （localStorage `nm:web-rs:quick-phrases`）。点击短语 = 在编辑器光标处插入。
//!
//! 与 React 版的差异（如实说明）：
//! - React 有「使用次数排序」与 AI 启发式推荐（`quickPhraseHeuristic`），
//!   这里只做名称 + 自定义两类，够用且无额外 AI 依赖；
//! - React 存在 Zustand store；这里直接用信号 + localStorage。

use leptos::prelude::*;
use serde::Deserialize;

use crate::components::{push_toast, ToastKind};
use crate::features::editor::with_active_editor;
use crate::services::{api_get, set_current_project_id, ApiError};

const STORAGE_KEY: &str = "nm:web-rs:quick-phrases";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phrase {
    pub text: String,
    /// 来源：character / location / item / custom
    pub kind: &'static str,
}

#[derive(Debug, Clone, Deserialize)]
struct Named {
    #[serde(default)]
    name: String,
}

fn read_custom() -> Vec<String> {
    web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|s| s.get_item(STORAGE_KEY).ok().flatten())
        .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
        .unwrap_or_default()
}

fn write_custom(list: &[String]) {
    // 通知壳层刷新细条上的计数（项目页监听）。
    if let Some(window) = web_sys::window() {
        if let Ok(event) = web_sys::CustomEvent::new("nm:quick-phrases-changed") {
            use wasm_bindgen::JsCast;
            let _ = window.dispatch_event(event.unchecked_ref());
        }
    }
    if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        if let Ok(raw) = serde_json::to_string(list) {
            let _ = storage.set_item(STORAGE_KEY, &raw);
        }
    }
}

async fn load_named(path: &str, project_id: &str) -> Result<Vec<String>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    let list: Vec<Named> = api_get(path).await?;
    Ok(list.into_iter().map(|n| n.name).filter(|n| !n.trim().is_empty()).collect())
}

/// 拉取项目短语（角色 5 / 地点 3 / 物品 3）+ 自定义。
pub async fn load_phrases(project_id: &str) -> Vec<Phrase> {
    let mut out = Vec::new();
    if !project_id.is_empty() {
        if let Ok(names) = load_named(&format!("/characters/projects/{project_id}"), project_id).await {
            for name in names.into_iter().take(5) {
                out.push(Phrase { text: name, kind: "character" });
            }
        }
        if let Ok(names) = load_named(&format!("/locations/projects/{project_id}"), project_id).await {
            for name in names.into_iter().take(3) {
                out.push(Phrase { text: name, kind: "location" });
            }
        }
        if let Ok(names) = load_named(&format!("/items/projects/{project_id}"), project_id).await {
            for name in names.into_iter().take(3) {
                out.push(Phrase { text: name, kind: "item" });
            }
        }
    }
    for text in read_custom() {
        out.push(Phrase { text, kind: "custom" });
    }
    out
}

/// 底部面板展开区的「快捷短语」栏。
#[component]
pub fn QuickPhraseSection(project_id: String) -> impl IntoView {
    let project_id = StoredValue::new(project_id);
    let custom = RwSignal::new(read_custom());
    let phrases = LocalResource::new(move || {
        let pid = project_id.get_value();
        let _ = custom.get();
        async move { load_phrases(&pid).await }
    });
    let (draft, set_draft) = signal(String::new());

    let insert = move |text: String| {
        let ok = with_active_editor(|handle| handle.insert_text(&text)).unwrap_or(false);
        if ok {
            push_toast(ToastKind::Success, format!("已插入「{text}」"));
        } else {
            push_toast(ToastKind::Error, "先点一下正文，把光标放到要插入的位置");
        }
    };

    let add = move |_| {
        let text = draft.get_untracked().trim().to_string();
        if text.is_empty() {
            return;
        }
        let mut list = read_custom();
        if !list.contains(&text) {
            list.push(text);
            write_custom(&list);
            custom.set(list);
        }
        set_draft.set(String::new());
    };

    let remove = move |text: String| {
        let mut list = read_custom();
        list.retain(|item| item != &text);
        write_custom(&list);
        custom.set(list);
    };

    view! {
        <section class="dock-bottom-section dock-bottom-section--main">
            <div class="dock-bottom-section-title">"快捷短语"</div>
            <div class="dock-bottom-section-body">
                <div class="flex flex-col gap-2 p-3">
                    <div class="flex items-center gap-2">
                        <input
                            class="w-56 rounded-md border border-input bg-background px-2 py-1 text-xs outline-none focus:ring-1 focus:ring-ring"
                            placeholder="新增短语…"
                            prop:value=move || draft.get()
                            on:input=move |ev| set_draft.set(event_target_value(&ev))
                            on:keydown=move |ev: web_sys::KeyboardEvent| {
                                if ev.key() == "Enter" {
                                    ev.prevent_default();
                                    add(());
                                }
                            }
                        />
                        <button
                            type="button"
                            class="rounded-md border border-border px-2 py-1 text-xs hover:bg-muted"
                            on:click=move |_| add(())
                        >
                            "添加"
                        </button>
                        <span class="text-[11px] text-muted-foreground">"点击短语插入到光标处"</span>
                    </div>

                    {move || match phrases.get() {
                        None => view! { <div class="p-2 text-xs text-muted-foreground">"加载中…"</div> }.into_any(),
                        Some(list) if list.is_empty() => view! {
                            <div class="p-2 text-xs text-muted-foreground">"还没有短语：新建角色/地点/物品，或直接添加自定义短语"</div>
                        }.into_any(),
                        Some(list) => view! {
                            <div class="flex flex-wrap gap-1">
                                {list.into_iter().map(|phrase| {
                                    let text = phrase.text.clone();
                                    let kind = phrase.kind;
                                    let removable = kind == "custom";
                                    let text_for_insert = text.clone();
                                    let text_for_remove = text.clone();
                                    view! {
                                        <span class="inline-flex items-center gap-1 rounded-chip border border-border px-2 py-0.5 text-[11px]">
                                            <button
                                                type="button"
                                                class="hover:text-primary"
                                                title=format!("插入「{text}」")
                                                on:click=move |_| insert(text_for_insert.clone())
                                            >
                                                {text.clone()}
                                            </button>
                                            <span class="text-[9px] text-muted-foreground">
                                                {match kind {
                                                    "character" => "角色",
                                                    "location" => "地点",
                                                    "item" => "物品",
                                                    _ => "自定义",
                                                }}
                                            </span>
                                            {removable.then(|| view! {
                                                <button
                                                    type="button"
                                                    class="text-muted-foreground hover:text-destructive"
                                                    title="删除短语"
                                                    on:click=move |_| remove(text_for_remove.clone())
                                                >
                                                    "×"
                                                </button>
                                            })}
                                        </span>
                                    }
                                }).collect_view()}
                            </div>
                        }.into_any(),
                    }}
                </div>
            </div>
        </section>
    }
}
