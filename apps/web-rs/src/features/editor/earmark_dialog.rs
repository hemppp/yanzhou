//! 选区「标记」对话框（对应 React `SelectionMenu.tsx` 的 EarmarkDialog）。
//!
//! 从选区气泡菜单打开：把当前章节的一处剧情走向记成书角标记
//! （伏笔播种 / 伏笔回收 / 可能性），可关联已有伏笔，或顺手新建一个伏笔
//! 再关联。
//!
//! 数据流：
//! - 保存时 `POST /api/earmarks`，请求体与后端 `EarmarkInput` 对齐（camelCase）；
//! - 需要“新建伏笔”时先 `POST /api/foreshadows`（`status = planted`，
//!   `seedChapter` 取当前章节的 order），再拿返回 id 写 `foreshadowId`；
//! - 成功后派发 `nm:entities-changed`（`earmarks`，新建了伏笔时再加
//!   `foreshadows`），对应实体面板自行刷新列表。
//!
//! 项目 id 沿用批注对话框的兜底：localStorage → URL `/project/{id}`。

use leptos::portal::Portal;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

use crate::components::{push_toast, ToastKind};
use crate::features::entities::{earmarks, foreshadows};

use super::annotation_dialog::resolve_project_id;
use super::{chapter_order, dispatch_entities_changed, stored_current_chapter_id};

/// 「关联伏笔」下拉里代表“新建伏笔”的哨兵值。
const NEW_FORESHADOW: &str = "__new_foreshadow__";
const DEFAULT_TYPE: &str = "foreshadow_seed";
const DEFAULT_PROBABILITY: &str = "50";

fn clip(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars).collect();
    out.push('…');
    out
}

/// 书角标记对话框。协调者挂载一个实例并传入 `open` 信号即可。
#[component]
pub fn EarmarkDialog(open: RwSignal<bool>) -> impl IntoView {
    let earmark_type = RwSignal::new(DEFAULT_TYPE.to_string());
    let foreshadow_choice = RwSignal::new(String::new());
    let foreshadow_options = RwSignal::new(Vec::<foreshadows::Foreshadow>::new());
    let new_fs_description = RwSignal::new(String::new());
    let new_fs_type = RwSignal::new("motivation".to_string());
    let description = RwSignal::new(String::new());
    let outcome = RwSignal::new(String::new());
    let probability = RwSignal::new(DEFAULT_PROBABILITY.to_string());
    let error = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);

    // 每次打开：重置表单，并拉取项目里的伏笔供“关联伏笔”下拉使用。
    Effect::new(move |_| {
        if !open.get() {
            return;
        }
        earmark_type.set(DEFAULT_TYPE.to_string());
        foreshadow_choice.set(String::new());
        foreshadow_options.set(Vec::new());
        new_fs_description.set(String::new());
        new_fs_type.set("motivation".to_string());
        description.set(String::new());
        outcome.set(String::new());
        probability.set(DEFAULT_PROBABILITY.to_string());
        error.set(None);
        saving.set(false);

        let project = resolve_project_id(None);
        if project.is_empty() {
            return;
        }
        spawn_local(async move {
            if let Ok(list) = foreshadows::list(&project).await {
                foreshadow_options.set(list);
            }
        });
    });

    // Esc 关闭（保存中不打断）。
    {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "keydown",
            move |ev| {
                let ev: web_sys::KeyboardEvent = ev.unchecked_into();
                if ev.key().to_lowercase() == "escape"
                    && open.get_untracked()
                    && !saving.get_untracked()
                {
                    open.set(false);
                }
            },
        );
        on_cleanup(move || listener.remove());
    }

    let is_new_foreshadow = move || foreshadow_choice.get() == NEW_FORESHADOW;

    let close = move || {
        open.set(false);
        saving.set(false);
        error.set(None);
    };

    let on_save = move || {
        if saving.get_untracked() {
            return;
        }
        let project = resolve_project_id(None);
        if project.is_empty() {
            error.set(Some("缺少项目 id，无法创建书角标记".to_string()));
            return;
        }
        let chapter = stored_current_chapter_id();
        if chapter.trim().is_empty() {
            error.set(Some(
                "缺少当前章节（项目页未写入 nm:web-rs:current-chapter）".to_string(),
            ));
            return;
        }

        let probability_value = match probability.get_untracked().trim() {
            "" => None,
            text => match text.parse::<f64>() {
                Ok(value) if (0.0..=100.0).contains(&value) => Some(value),
                _ => {
                    error.set(Some("发生可能性需在 0-100 之间".to_string()));
                    return;
                }
            },
        };

        let choice = foreshadow_choice.get_untracked();
        let creating_new = choice == NEW_FORESHADOW;
        let new_description = new_fs_description.get_untracked().trim().to_string();
        if creating_new && new_description.is_empty() {
            error.set(Some("请填写新伏笔的描述".to_string()));
            return;
        }

        let earmark_type_value = earmark_type.get_untracked();
        let description_value = description.get_untracked().trim().to_string();
        let outcome_value = outcome.get_untracked().trim().to_string();
        let new_type_value = new_fs_type.get_untracked();

        saving.set(true);
        error.set(None);

        spawn_local(async move {
            // 需要新建伏笔时先建伏笔，再拿 id 关联到标记上。
            let link_id = if creating_new {
                let order = chapter_order(&project, &chapter).await;
                let foreshadow_body = serde_json::json!({
                    "projectId": project,
                    "description": new_description,
                    "type": new_type_value,
                    "status": "planted",
                    "seedChapter": order,
                });
                match foreshadows::create(&project, &foreshadow_body).await {
                    Ok(data) => data
                        .get("id")
                        .and_then(|value| value.as_str())
                        .map(str::to_string),
                    Err(err) => {
                        saving.set(false);
                        let message = format!("创建伏笔失败：{}", err.message);
                        error.set(Some(message.clone()));
                        push_toast(ToastKind::Error, message);
                        return;
                    }
                }
            } else if choice.is_empty() {
                None
            } else {
                Some(choice)
            };

            let mut body = serde_json::Map::new();
            body.insert("projectId".to_string(), serde_json::json!(project));
            body.insert("chapterId".to_string(), serde_json::json!(chapter));
            body.insert("type".to_string(), serde_json::json!(earmark_type_value));
            if !description_value.is_empty() {
                body.insert("description".to_string(), serde_json::json!(description_value));
            }
            if !outcome_value.is_empty() {
                body.insert("outcome".to_string(), serde_json::json!(outcome_value));
            }
            if let Some(value) = probability_value {
                body.insert("probability".to_string(), serde_json::json!(value));
            }
            if let Some(id) = link_id.as_deref() {
                body.insert("foreshadowId".to_string(), serde_json::json!(id));
            }

            match earmarks::create(&project, &serde_json::Value::Object(body)).await {
                Ok(_) => {
                    saving.set(false);
                    open.set(false);
                    if creating_new {
                        dispatch_entities_changed("foreshadows");
                    }
                    dispatch_entities_changed("earmarks");
                    push_toast(ToastKind::Success, "已添加书角标记");
                }
                Err(err) => {
                    saving.set(false);
                    // 伏笔已经建出来了：让面板刷新，避免用户以为没保存。
                    if creating_new {
                        dispatch_entities_changed("foreshadows");
                    }
                    let message = format!("保存失败：{}", err.message);
                    error.set(Some(message.clone()));
                    push_toast(ToastKind::Error, message);
                }
            }
        });
    };

    view! {
        <Show when=move || open.get()>
            <Portal>
                <div
                    class="nm-modal-overlay"
                    role="presentation"
                    on:click=move |_| close()
                >
                    <div
                        class="nm-modal-card w-[440px] max-w-[calc(100vw-32px)]"
                        role="dialog"
                        aria-modal="true"
                        aria-label="添加书角标记"
                        on:click=move |ev| ev.stop_propagation()
                    >
                        <div class="nm-modal-header flex items-center gap-2">
                            <h2 class="nm-modal-title flex-1">"添加书角标记"</h2>
                            <button
                                type="button"
                                class="nm-modal-close"
                                aria-label="关闭"
                                on:click=move |_| close()
                            >
                                "✕"
                            </button>
                        </div>

                        <div class="nm-modal-body space-y-3 px-4 py-3">
                            <p class="text-xs text-muted-foreground">
                                "把这一处剧情走向记进当前章节：伏笔播种 / 回收，或一个值得记住的可能性。"
                            </p>

                            <div class="nm-tabstrip" role="tablist">
                                {earmarks::TYPE_OPTIONS
                                    .iter()
                                    .map(|(value, label)| {
                                        let value = *value;
                                        let label = *label;
                                        view! {
                                            <button
                                                type="button"
                                                role="tab"
                                                class="nm-tab"
                                                aria-selected=move || {
                                                    (earmark_type.get() == value).to_string()
                                                }
                                                on:click=move |_| earmark_type.set(value.to_string())
                                            >
                                                {label}
                                            </button>
                                        }
                                    })
                                    .collect_view()}
                            </div>

                            <label class="block">
                                <span class="nm-label">"关联伏笔"</span>
                                <select
                                    class="nm-input"
                                    style="height:34px"
                                    prop:value=move || foreshadow_choice.get()
                                    on:change=move |ev| foreshadow_choice.set(event_target_value(&ev))
                                >
                                    <option value="">"不关联伏笔"</option>
                                    {move || {
                                        foreshadow_options
                                            .get()
                                            .into_iter()
                                            .map(|foreshadow| {
                                                let id = foreshadow.id.clone();
                                                let type_label = foreshadows::TYPE_OPTIONS
                                                    .iter()
                                                    .find(|(value, _)| {
                                                        *value == foreshadow.foreshadow_type
                                                    })
                                                    .map(|(_, label)| *label)
                                                    .unwrap_or("伏笔");
                                                let description = clip(&foreshadow.description, 24);
                                                view! {
                                                    <option value=id>
                                                        {format!("{type_label} · {description}")}
                                                    </option>
                                                }
                                            })
                                            .collect_view()
                                    }}
                                    <option value=NEW_FORESHADOW>"＋ 新建伏笔…"</option>
                                </select>
                            </label>

                            <Show when=is_new_foreshadow>
                                <div class="space-y-2 rounded-lg border border-border/60 bg-muted/30 p-2">
                                    <label class="block">
                                        <span class="nm-label">"新伏笔描述"</span>
                                        <textarea
                                            class="w-full resize-none rounded border border-border bg-background px-2 py-1 text-sm"
                                            style="height:56px"
                                            placeholder="这个伏笔暗示了什么？"
                                            prop:value=move || new_fs_description.get()
                                            on:input=move |ev| {
                                                new_fs_description.set(event_target_value(&ev))
                                            }
                                        ></textarea>
                                    </label>
                                    <label class="block">
                                        <span class="nm-label">"伏笔类型"</span>
                                        <select
                                            class="nm-input"
                                            style="height:32px"
                                            prop:value=move || new_fs_type.get()
                                            on:change=move |ev| {
                                                new_fs_type.set(event_target_value(&ev))
                                            }
                                        >
                                            {foreshadows::TYPE_OPTIONS
                                                .iter()
                                                .map(|(value, label)| {
                                                    view! {
                                                        <option value=*value>{*label}</option>
                                                    }
                                                })
                                                .collect_view()}
                                        </select>
                                    </label>
                                </div>
                            </Show>

                            <label class="block">
                                <span class="nm-label">"标记说明（可选）"</span>
                                <textarea
                                    class="w-full resize-none rounded border border-border bg-background px-2 py-1 text-sm"
                                    style="height:56px"
                                    placeholder="这一处剧情为什么值得记下？"
                                    prop:value=move || description.get()
                                    on:input=move |ev| description.set(event_target_value(&ev))
                                ></textarea>
                            </label>

                            <div class="grid grid-cols-2 gap-2">
                                <label class="block">
                                    <span class="nm-label">"预期结局（可选）"</span>
                                    <textarea
                                        class="w-full resize-none rounded border border-border bg-background px-2 py-1 text-sm"
                                        style="height:48px"
                                        placeholder="你打算怎么收这个标记？"
                                        prop:value=move || outcome.get()
                                        on:input=move |ev| outcome.set(event_target_value(&ev))
                                    ></textarea>
                                </label>
                                <label class="block">
                                    <span class="nm-label">"发生可能性（0-100）"</span>
                                    <input
                                        type="number"
                                        min="0"
                                        max="100"
                                        class="nm-input"
                                        style="height:34px"
                                        prop:value=move || probability.get()
                                        on:input=move |ev| {
                                            probability.set(event_target_value(&ev))
                                        }
                                    />
                                </label>
                            </div>

                            {move || {
                                error
                                    .get()
                                    .map(|message| {
                                        view! {
                                            <div class="rounded border border-destructive/40 bg-destructive/10 px-2 py-1 text-xs text-destructive break-words">
                                                {message}
                                            </div>
                                        }
                                    })
                            }}
                        </div>

                        <div class="flex items-center justify-end gap-2 border-t border-border/60 px-4 py-3">
                            <button
                                type="button"
                                class="rounded border border-border px-3 py-1 text-xs hover:bg-muted"
                                on:click=move |_| close()
                            >
                                "取消"
                            </button>
                            <button
                                type="button"
                                class="rounded bg-primary px-3 py-1 text-xs text-primary-foreground disabled:opacity-50"
                                disabled=move || saving.get()
                                on:click=move |_| on_save()
                            >
                                {move || if saving.get() { "保存中…" } else { "保存标记" }}
                            </button>
                        </div>
                    </div>
                </div>
            </Portal>
        </Show>
    }
}
