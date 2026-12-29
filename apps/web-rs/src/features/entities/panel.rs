//! 资料实体通用面板。
//!
//! 一个面板同时覆盖七类实体的列表 / 搜索 / 详情 / 新建 / 编辑 / 删除；
//! 字段与请求体由各实体的 `EntityModel` 提供。角色与地点在此追加
//! 「自动合并」「手动合并」「分配坐标」三个领域操作。
//!
//! 使用方式（后续路由接线时）：
//! ```ignore
//! <EntitiesPanel project_id=project_id kind=EntityKind::Characters/>
//! // 或显式构造宏生成的 props 结构体：
//! let props = EntitiesPanelProps::new(project_id, EntityKind::Characters);
//! ```

use leptos::prelude::*;
use leptos_router::hooks::use_navigate;
use leptos_router::NavigateOptions;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

use super::model::{EntityHandle, EntityKind, EntityModel, FieldDef, FieldKind};
use super::{characters, locations, repository};
use crate::components::{ErrorBanner, Spinner};
use crate::features::writing::api::{chapter_option_label, list_chapters, ChapterTitleIndex};

/// 编辑草稿：持有原始 id 与全部字段值。
#[derive(Clone, Debug)]
struct Draft {
    id: Option<String>,
    is_new: bool,
    display: String,
    fields: Vec<FieldDef>,
}

impl Draft {
    fn set(&mut self, key: &str, value: String) {
        if let Some(field) = self.fields.iter_mut().find(|field| field.key == key) {
            field.value = value;
        }
    }
}

fn draft_from(model: &dyn EntityModel, is_new: bool) -> Draft {
    Draft {
        id: if is_new { None } else { Some(model.id().to_string()) },
        is_new,
        display: model.display_name(),
        fields: model.fields(),
    }
}

/// 侧栏中的一个列表项。
fn render_row(
    model: EntityHandle,
    selected: RwSignal<Option<String>>,
    draft: RwSignal<Option<Draft>>,
    selected_model: RwSignal<Option<EntityHandle>, LocalStorage>,
    merge_target: RwSignal<String>,
    form_key: RwSignal<u32>,
) -> AnyView {
    let id = model.id().to_string();
    let name = model.display_name();
    let id_for_click = id.clone();
    let model_for_click = model;
    let is_selected = move || selected.get().as_deref() == Some(id.as_str());
    // `class` 与 `aria-pressed` 各要一个闭包；闭包捕获 String，按值移动前先克隆。
    let is_selected_class = is_selected.clone();

    view! {
        <button
            type="button"
            aria-pressed=move || is_selected().to_string()
            class=move || {
                if is_selected_class() {
                    "nm-list-row is-active"
                } else {
                    "nm-list-row"
                }
            }
            on:click=move |_| {
                selected.set(Some(id_for_click.clone()));
                draft.set(Some(draft_from(model_for_click.as_ref(), false)));
                selected_model.set(Some(model_for_click.clone()));
                merge_target.set(String::new());
                form_key.update(|n| *n += 1);
            }
        >
            <div class="truncate">{name}</div>
        </button>
    }
    .into_any()
}

/// 书角标记的「关联伏笔」选择器：用项目里的伏笔下拉替代手填 ID。
#[component]
fn ForeshadowPicker(
    project_id: String,
    value: String,
    on_change: Callback<String>,
) -> impl IntoView {
    let pid = project_id;
    let resource = LocalResource::new(move || {
        let pid = pid.clone();
        async move { super::foreshadows::list(&pid).await }
    });

    view! {
        <select
            class="nm-input"
            prop:value=value
            on:change=move |ev| on_change.run(event_target_value(&ev))
        >
            <option value="">"不关联伏笔"</option>
            {move || match resource.get() {
                Some(Ok(list)) => {
                    list
                        .into_iter()
                        .map(|foreshadow| {
                            let id = foreshadow.id.clone();
                            let type_label = super::foreshadows::TYPE_OPTIONS
                                .iter()
                                .find(|(value, _)| *value == foreshadow.foreshadow_type)
                                .map(|(_, label)| *label)
                                .unwrap_or("伏笔");
                            let description: String = if foreshadow.description.chars().count() > 28
                            {
                                let mut text: String =
                                    foreshadow.description.chars().take(28).collect();
                                text.push('…');
                                text
                            } else {
                                foreshadow.description.clone()
                            };
                            let label = if description.trim().is_empty() {
                                format!("{type_label} · 未命名伏笔")
                            } else {
                                format!("{type_label} · {description}")
                            };
                            view! { <option value=id>{label}</option> }
                        })
                        .collect_view()
                        .into_any()
                }
                _ => view! {}.into_any(),
            }}
        </select>
    }
}

/// 单个表单字段。
fn field_editor(
    field: FieldDef,
    draft: RwSignal<Option<Draft>>,
    kind: EntityKind,
    project_id: String,
) -> AnyView {
    let key = field.key;
    let label = field.label;
    let value = field.value;
    let update = move |ev: web_sys::Event| {
        let next = event_target_value(&ev);
        draft.update(move |slot| {
            if let Some(current) = slot {
                current.set(key, next.clone());
            }
        });
    };

    // 书角标记的「关联伏笔」改用下拉：直接选已有伏笔，避免手抄 UUID。
    if kind == EntityKind::Earmarks && key == "foreshadowId" {
        let on_change = Callback::new(move |next: String| {
            draft.update(|slot| {
                if let Some(current) = slot {
                    current.set("foreshadowId", next);
                }
            });
        });
        return view! {
            <label class="block space-y-1.5">
                <span class="nm-label">{label}</span>
                <ForeshadowPicker project_id=project_id value=value on_change=on_change/>
            </label>
        }
        .into_any();
    }

    match field.kind {
        FieldKind::Text => view! {
            <label class="block space-y-1.5">
                <span class="nm-label">{label}</span>
                <input class="nm-input" type="text" prop:value=value on:input=update/>
            </label>
        }
        .into_any(),
        FieldKind::TextArea => view! {
            <label class="block space-y-1.5">
                <span class="nm-label">{label}</span>
                <textarea
                    class="nm-input"
                    style="height:auto;min-height:76px;padding-top:8px;padding-bottom:8px;resize:vertical"
                    prop:value=value
                    on:input=update
                ></textarea>
            </label>
        }
        .into_any(),
        FieldKind::Number => view! {
            <label class="block space-y-1.5">
                <span class="nm-label">{label}</span>
                <input class="nm-input" type="number" step="any" prop:value=value on:input=update/>
            </label>
        }
        .into_any(),
        FieldKind::List => view! {
            <label class="block space-y-1.5">
                <span class="nm-label">{label}</span>
                <input
                    class="nm-input"
                    type="text"
                    placeholder="多个值用逗号分隔"
                    prop:value=value
                    on:input=update
                />
            </label>
        }
        .into_any(),
        FieldKind::Select(options) => {
            let initial = value.clone();
            let current = value;
            let options_view = options
                .iter()
                .map(move |(option_value, option_label)| {
                    let is_selected = *option_value == current.as_str();
                    view! {
                        <option value=*option_value selected=is_selected>{*option_label}</option>
                    }
                })
                .collect_view();
            view! {
                <label class="block space-y-1.5">
                    <span class="nm-label">{label}</span>
                    <select class="nm-input" prop:value=initial on:change=update>
                        {options_view}
                    </select>
                </label>
            }
            .into_any()
        }
    }
}

#[component]
fn GenericEntitiesPanel(project_id: String, kind: EntityKind) -> impl IntoView {
    let refresh = RwSignal::new(0u32);
    let form_key = RwSignal::new(0u32);
    let search = RwSignal::new(String::new());
    let selected = RwSignal::new(None::<String>);
    let draft = RwSignal::new(None::<Draft>);
    let selected_model = RwSignal::new_local(None::<EntityHandle>);
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let notice = RwSignal::new(None::<String>);
    let merge_target = RwSignal::new(String::new());
    let show_delete_modal = RwSignal::new(false);
    let modal_error = RwSignal::new(None::<String>);

    // 草稿清空时一并释放选中的模型（含 LocalStorage 信号，不放进 Send+Sync 回调）。
    Effect::new(move |_| {
        if draft.get().is_none() {
            selected_model.set(None);
        }
    });

    // 外部入口（选区「伏笔」/「标记」）创建实体后派发 nm:entities-changed：
    // 只刷新与当前面板同类的一份列表，其它类别不动。
    {
        let slug = kind.slug();
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "nm:entities-changed",
            move |ev| {
                let ev: web_sys::CustomEvent = ev.unchecked_into();
                let changed = js_sys::Reflect::get(
                    &ev.detail(),
                    &wasm_bindgen::JsValue::from_str("kind"),
                )
                .ok()
                .and_then(|value| value.as_string());
                if changed.as_deref().map_or(true, |value| value == slug) {
                    refresh.update(|n| *n += 1);
                }
            },
        );
        on_cleanup(move || listener.remove());
    }

    let pid_for_list = project_id.clone();
    let items = LocalResource::new(move || {
        let _ = refresh.get();
        let project_id = pid_for_list.clone();
        async move { repository::list(kind, &project_id).await }
    });

    // 章节列表变化后刷新，物品的「章节关联」按最新章节标题解析。
    {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "nm:chapters-changed",
            move |_| {
                refresh.update(|n| *n += 1);
            },
        );
        on_cleanup(move || listener.remove());
    }
    let pid_for_chapters_resource = project_id.clone();
    let chapters = LocalResource::new(move || {
        let _ = refresh.get();
        let pid = pid_for_chapters_resource.clone();
        async move { list_chapters(&pid).await }
    });
    // 物品详情需要的原始物品列表与角色名（接口有 GET 缓存，与列表请求合并）。
    let pid_for_item_records = project_id.clone();
    let item_records = LocalResource::new(move || {
        let _ = refresh.get();
        let pid = pid_for_item_records.clone();
        async move {
            if kind == EntityKind::Items {
                super::items::list(&pid).await
            } else {
                Ok(Vec::new())
            }
        }
    });
    let pid_for_item_characters = project_id.clone();
    let item_characters = LocalResource::new(move || {
        let _ = refresh.get();
        let pid = pid_for_item_characters.clone();
        async move {
            if kind == EntityKind::Items {
                characters::list(&pid).await
            } else {
                Ok(Vec::new())
            }
        }
    });

    let open_new = {
        let project_id = project_id.clone();
        move |_| {
            let model = repository::blank(kind, &project_id);
            let fields = model.fields();
            selected.set(None);
            draft.set(Some(Draft {
                id: None,
                is_new: true,
                display: format!("新{}", kind.singular()),
                fields,
            }));
            selected_model.set(Some(model));
            merge_target.set(String::new());
            error.set(None);
            notice.set(None);
            form_key.update(|n| *n += 1);
        }
    };

    let merge_similar_action = {
        let project_id = project_id.clone();
        move |_| {
            if busy.get_untracked() {
                return;
            }
            busy.set(true);
            error.set(None);
            notice.set(None);
            let project_id = project_id.clone();
            spawn_local(async move {
                match characters::merge_similar(&project_id).await {
                    Ok(result) => {
                        notice.set(Some(format!("已合并 {} 组相似角色", result.merge_count)));
                        refresh.update(|n| *n += 1);
                        form_key.update(|n| *n += 1);
                    }
                    Err(err) => error.set(Some(err.to_string())),
                }
                busy.set(false);
            });
        }
    };

    let assign_coords_action = {
        let project_id = project_id.clone();
        move |_| {
            if busy.get_untracked() {
                return;
            }
            busy.set(true);
            error.set(None);
            notice.set(None);
            let project_id = project_id.clone();
            spawn_local(async move {
                match locations::assign_coords(&project_id).await {
                    Ok(result) => {
                        notice.set(Some(format!(
                            "已为 {} 个地点分配坐标",
                            result.assigned_count
                        )));
                        refresh.update(|n| *n += 1);
                        form_key.update(|n| *n += 1);
                    }
                    Err(err) => error.set(Some(err.to_string())),
                }
                busy.set(false);
            });
        }
    };

    let confirm_delete = Callback::new({
        let project_id = project_id.clone();
        move |()| {
            if busy.get_untracked() {
                return;
            }
            let Some(id) = draft.get_untracked().and_then(|current| current.id) else {
                show_delete_modal.set(false);
                return;
            };
            busy.set(true);
            modal_error.set(None);
            let pid = project_id.clone();
            spawn_local(async move {
                match repository::delete(kind, &pid, &id).await {
                    Ok(_) => {
                        show_delete_modal.set(false);
                        selected.set(None);
                        draft.set(None);
                        notice.set(Some("已删除".to_string()));
                        refresh.update(|n| *n += 1);
                        form_key.update(|n| *n += 1);
                    }
                    Err(err) => modal_error.set(Some(err.to_string())),
                }
                busy.set(false);
            });
        }
    });

    let form_content = {
        let project_id = project_id.clone();
        move || {
            let _ = form_key.get();
            let _ = refresh.get();
            let Some(current) = draft.get_untracked() else {
                return view! {
                    <div class="h-full flex items-center justify-center px-6">
                        <div class="text-center">
                            <div class="text-sm text-muted-foreground">
                                {format!("选择{}查看详情，或点击右上角新建", kind.singular())}
                            </div>
                        </div>
                    </div>
                }
                .into_any();
            };

            let is_new = current.is_new;
            let current_id = current.id.clone();
            let display = current.display.clone();
            let fields = current.fields.clone();
            let detail_rows = selected_model
                .get_untracked()
                .map(|model| model.detail_rows())
                .unwrap_or_default();
            let all_items = items
                .get_untracked()
                .and_then(|result| result.ok())
                .unwrap_or_default();
            let other_characters: Vec<EntityHandle> = if kind == EntityKind::Characters {
                all_items
                    .into_iter()
                    .filter(|model| {
                        model.kind() == EntityKind::Characters
                            && Some(model.id()) != current_id.as_deref()
                    })
                    .collect()
            } else {
                Vec::new()
            };

            let item_section = if kind == EntityKind::Items && !is_new {
                let chapter_index = ChapterTitleIndex::from_chapters(
                    &chapters.get().and_then(|result| result.ok()).unwrap_or_default(),
                );
                let names: std::collections::HashMap<String, String> = item_characters
                    .get()
                    .and_then(|result| result.ok())
                    .unwrap_or_default()
                    .into_iter()
                    .map(|character| (character.id.clone(), character.display_name()))
                    .collect();
                let item = item_records
                    .get()
                    .and_then(|result| result.ok())
                    .unwrap_or_default()
                    .into_iter()
                    .find(|item| Some(item.id.as_str()) == current_id.as_deref());
                item.map(|item| {
                    let lines = item.chapter_lines(|id| names.get(id).cloned());
                    let current_holders = item.current_holder_names(|id| names.get(id).cloned());
                    let rows: Vec<(&'static str, String, Option<String>)> = lines
                        .into_iter()
                        .filter_map(|line| {
                            let badge =
                                chapter_index.badge(line.chapter_id.as_deref(), line.legacy_chapter);
                            // 契约：未命中的章节不显示徽标；关联章节本身没有可展示文字时跳过该行，
                            // 状态 / 流转记录仍展示文字（只是不带章节徽标）。
                            if badge.is_none() && line.text.is_empty() {
                                return None;
                            }
                            Some((line.kind, line.text, badge))
                        })
                        .collect();
                    view! {
                        <div class="nm-card mt-6 p-4 space-y-2">
                            <div class="nm-section-title mb-1">"章节关联"</div>
                            {if current_holders.is_empty() {
                                view! {}.into_any()
                            } else {
                                view! {
                                    <div class="text-xs text-muted-foreground">
                                        {format!("当前持有者：{}", current_holders.join("、"))}
                                    </div>
                                }
                                .into_any()
                            }}
                            {if rows.is_empty() {
                                view! {
                                    <div class="text-xs text-muted-foreground">"暂无章节关联记录"</div>
                                }
                                .into_any()
                            } else {
                                view! {
                                    <div class="space-y-1.5">
                                        {rows
                                            .into_iter()
                                            .map(|(line_kind, text, badge)| {
                                                view! {
                                                    <div class="flex flex-wrap items-center gap-1.5 text-xs">
                                                        <span class="text-muted-foreground">{line_kind}</span>
                                                        {badge.map(|badge| view! {
                                                            <span class="yz-char-rel-badge">{badge}</span>
                                                        })}
                                                        {if text.is_empty() {
                                                            view! {}.into_any()
                                                        } else {
                                                            view! {
                                                                <span class="text-foreground">{text}</span>
                                                            }
                                                            .into_any()
                                                        }}
                                                    </div>
                                                }
                                            })
                                            .collect_view()}
                                    </div>
                                }
                                .into_any()
                            }}
                        </div>
                    }
                    .into_any()
                })
                .unwrap_or_else(|| view! {}.into_any())
            } else {
                view! {}.into_any()
            };

            let pid_for_save = project_id.clone();
            let pid_for_merge = project_id.clone();
            let base_for_save = selected_model.get_untracked();
            let current_id_for_delete = current_id.clone();
            let current_id_for_merge = current_id.clone();

            let save = move |_| {
                if busy.get_untracked() {
                    return;
                }
                let Some(current_draft) = draft.get_untracked() else {
                    return;
                };
                let base = if is_new {
                    Some(repository::blank(kind, &pid_for_save))
                } else {
                    base_for_save.clone()
                };
                let Some(base) = base else {
                    return;
                };
                let model = base.with_fields(&current_draft.fields);
                let request = if is_new {
                    model.create_body(&pid_for_save)
                } else {
                    model.update_body()
                };
                let id = model.id().to_string();
                let project_id = pid_for_save.clone();
                busy.set(true);
                error.set(None);
                notice.set(None);
                spawn_local(async move {
                    let result = if is_new {
                        repository::create(kind, &project_id, &request).await
                    } else {
                        repository::update(kind, &project_id, &id, &request).await
                    };
                    match result {
                        Ok(_) => {
                            if is_new {
                                // 新建成功后服务端才生成 id；清空草稿，
                                // 让用户从刷新后的列表点开刚创建的条目。
                                selected.set(None);
                                draft.set(None);
                                selected_model.set(None);
                            } else {
                                let next_draft = draft_from(model.as_ref(), false);
                                selected.set(Some(model.id().to_string()));
                                draft.set(Some(next_draft));
                                selected_model.set(Some(model));
                            }
                            notice.set(Some(if is_new {
                                "已创建".to_string()
                            } else {
                                "已保存".to_string()
                            }));
                            refresh.update(|n| *n += 1);
                            form_key.update(|n| *n += 1);
                        }
                        Err(err) => error.set(Some(err.to_string())),
                    }
                    busy.set(false);
                });
            };

            let delete = move |_| {
                if current_id_for_delete.is_none() {
                    selected.set(None);
                    draft.set(None);
                    selected_model.set(None);
                    form_key.update(|n| *n += 1);
                    return;
                }
                if busy.get_untracked() {
                    return;
                }
                modal_error.set(None);
                show_delete_modal.set(true);
            };

            let manual_merge = move |_| {
                let Some(id) = current_id_for_merge.clone() else {
                    return;
                };
                let target = merge_target.get_untracked();
                if target.is_empty() || target == id || busy.get_untracked() {
                    return;
                }
                busy.set(true);
                error.set(None);
                notice.set(None);
                let project_id = pid_for_merge.clone();
                spawn_local(async move {
                    match characters::merge_into(&project_id, &id, &target, true).await {
                        Ok(_) => {
                            selected.set(None);
                            draft.set(None);
                            selected_model.set(None);
                            merge_target.set(String::new());
                            notice.set(Some("角色已合并".to_string()));
                            refresh.update(|n| *n += 1);
                            form_key.update(|n| *n += 1);
                        }
                        Err(err) => error.set(Some(err.to_string())),
                    }
                    busy.set(false);
                });
            };

            view! {
                <div class="px-6 py-5 max-w-2xl">
                    <div class="mb-5">
                        <div class="text-lg font-semibold tracking-tight text-foreground truncate">
                            {display}
                        </div>
                        <div class="mt-1.5 h-px bg-border"></div>
                    </div>

                    {if is_new {
                        view! {
                            <div class="mb-4 text-xs text-muted-foreground">
                                "填写字段后点击保存；必填项由后端校验，失败信息会显示在顶部。"
                            </div>
                        }
                        .into_any()
                    } else {
                        view! {}.into_any()
                    }}

                    {if !is_new && !detail_rows.is_empty() {
                        view! {
                            <div class="nm-card mb-5 p-4 space-y-2">
                                <div class="nm-section-title mb-2">"概览"</div>
                                {detail_rows
                                    .into_iter()
                                    .map(|(label, value)| {
                                        view! {
                                            <div class="flex items-start gap-3 text-sm">
                                                <span class="w-24 shrink-0 text-xs text-muted-foreground">
                                                    {label}
                                                </span>
                                                <span class="text-foreground break-words">{value}</span>
                                            </div>
                                        }
                                    })
                                    .collect_view()}
                            </div>
                        }
                        .into_any()
                    } else {
                        view! {}.into_any()
                    }}

                    {item_section}

                    <div class="space-y-4">
                        {fields
                            .into_iter()
                            .map(|field| {
                                field_editor(field, draft, kind, project_id.clone())
                            })
                            .collect_view()}
                    </div>

                    {if kind == EntityKind::Characters && !is_new && !other_characters.is_empty() {
                        view! {
                            <div class="nm-card mt-6 p-4 space-y-2">
                                <div class="nm-section-title mb-1">"手动合并"</div>
                                <p class="text-xs text-muted-foreground">
                                    "把当前角色并入所选角色；保留名字较长的一方作为主角色。"
                                </p>
                                <div class="flex items-center gap-2">
                                    <select
                                        class="nm-input"
                                        style="height:36px"
                                        on:change=move |ev| merge_target.set(event_target_value(&ev))
                                    >
                                        <option value="">"选择目标角色…"</option>
                                        {other_characters
                                            .into_iter()
                                            .map(|model| {
                                                let id = model.id().to_string();
                                                let name = model.display_name();
                                                view! { <option value=id>{name}</option> }
                                            })
                                            .collect_view()}
                                    </select>
                                    <button
                                        type="button"
                                        class="nm-btn-apple-primary"
                                        style="height:36px;white-space:nowrap"
                                        disabled=move || merge_target.get().is_empty() || busy.get()
                                        on:click=manual_merge
                                    >
                                        "合并到所选"
                                    </button>
                                </div>
                            </div>
                        }
                        .into_any()
                    } else {
                        view! {}.into_any()
                    }}

                    <div class="mt-6 border-t border-border/60 pt-4 flex items-center gap-2">
                        <button
                            type="button"
                            class="nm-btn-apple-primary"
                            disabled=move || busy.get()
                            on:click=save
                        >
                            {move || if busy.get() { "保存中…" } else { "保存" }}
                        </button>
                        {if is_new {
                            view! {
                                <button
                                    type="button"
                                    class="nm-btn-apple-ghost"
                                    on:click=move |_| {
                                        selected.set(None);
                                        draft.set(None);
                                        selected_model.set(None);
                                        form_key.update(|n| *n += 1);
                                    }
                                >
                                    "取消"
                                </button>
                            }
                            .into_any()
                        } else {
                            view! {
                                <button
                                    type="button"
                                    class="nm-btn-apple-destructive"
                                    disabled=move || busy.get()
                                    on:click=delete
                                >
                                    "删除"
                                </button>
                            }
                            .into_any()
                        }}
                    </div>
                </div>
            }
            .into_any()
        }
    };

    view! {
        <div class="h-full flex flex-col bg-background text-foreground">
            <div class="nm-panel-head">
                <span class="nm-panel-title">{kind.label()}</span>
                <span class="nm-panel-count">
                    {move || match items.get() {
                        Some(Ok(list)) => format!("{} 项", list.len()),
                        _ => String::new(),
                    }}
                </span>
                <div class="nm-panel-actions">
                    {if kind == EntityKind::Characters {
                        view! {
                            <button
                                type="button"
                                class="nm-btn-apple-secondary"
                                aria-label="识别当前章节中的角色"
                                title="用算法识别当前章节里的角色与别名（无需配置 AI），确认后写入项目"
                                on:click=move |_| {
                                    let chapter_id =
                                        crate::features::editor::stored_current_chapter_id();
                                    let chapter_id = (!chapter_id.trim().is_empty())
                                        .then_some(chapter_id);
                                    crate::features::detection::request_scan_for_chapter(chapter_id);
                                }
                            >
                                "识别角色"
                            </button>
                            <button
                                type="button"
                                class="nm-btn-apple-secondary"
                                title="自动合并名称相似的角色（如「林砚」与「林砚秋」）"
                                style=move || {
                                    if matches!(items.get(), Some(Ok(list)) if list.len() >= 2) {
                                        ""
                                    } else {
                                        "display:none"
                                    }
                                }
                                disabled=move || busy.get()
                                on:click=merge_similar_action
                            >
                                "合并相似角色"
                            </button>
                        }
                        .into_any()
                    } else {
                        view! {}.into_any()
                    }}
                    {if kind == EntityKind::Locations {
                        view! {
                            <button
                                type="button"
                                class="nm-btn-apple-secondary"
                                title="用算法识别当前章节里的地点（无需配置 AI），确认后写入项目"
                                on:click=move |_| {
                                    let chapter_id =
                                        crate::features::editor::stored_current_chapter_id();
                                    let chapter_id = (!chapter_id.trim().is_empty())
                                        .then_some(chapter_id);
                                    crate::features::detection::request_scan_for_chapter(chapter_id);
                                }
                            >
                                "识别地点"
                            </button>
                            <button
                                type="button"
                                class="nm-btn-apple-ghost"
                                disabled=move || busy.get()
                                on:click=assign_coords_action
                            >
                                "自动分配坐标"
                            </button>
                        }
                        .into_any()
                    } else {
                        view! {}.into_any()
                    }}
                    <button
                        type="button"
                        class="nm-btn-apple-primary"
                        on:click=open_new
                    >
                        "＋ 新建"
                    </button>
                </div>
            </div>

            {move || match notice.get() {
                Some(text) => view! {
                    <div class="mx-4 mt-3 rounded-lg border border-emerald-200 bg-emerald-50 px-4 py-2 text-sm text-emerald-700">
                        {text}
                    </div>
                }
                .into_any(),
                None => view! {}.into_any(),
            }}

            {move || match error.get() {
                Some(text) => view! {
                    <div class="mx-4 mt-3 rounded-lg border border-destructive/40 bg-destructive/10 px-4 py-3 text-sm text-destructive">
                        {text}
                    </div>
                }
                .into_any(),
                None => view! {}.into_any(),
            }}

            <div class="flex-1 flex overflow-hidden">
                <aside
                    class="w-72 border-r border-border/50 flex flex-col"
                    style="background:hsl(var(--card) / 0.4)"
                >
                    <div class="px-2 pt-2 pb-1">
                        <input
                            class="nm-input"
                            placeholder=format!("搜索{}…", kind.singular())
                            on:input=move |ev| search.set(event_target_value(&ev))
                        />
                    </div>
                    <div class="flex-1 overflow-y-auto px-2 pb-2">
                        {move || match items.get() {
                            None => view! { <Spinner/> }.into_any(),
                            Some(Err(err)) => view! {
                                <div class="p-2">
                                    <ErrorBanner error=err/>
                                </div>
                            }
                            .into_any(),
                            Some(Ok(list)) => {
                                let query = search.get();
                                let filtered: Vec<EntityHandle> = list
                                    .into_iter()
                                    .filter(|model| model.matches(&query))
                                    .collect();
                                if filtered.is_empty() {
                                    view! {
                                        <div class="nm-empty mx-1 my-2" style="padding:var(--space-6) var(--space-3)">
                                            <div class="nm-empty-title">
                                                {if query.trim().is_empty() {
                                                    format!("暂无{}", kind.singular())
                                                } else {
                                                    "无匹配结果".to_string()
                                                }}
                                            </div>
                                            <div class="nm-empty-hint">
                                                {if query.trim().is_empty() {
                                                    "点右上角「＋ 新建」添加第一个".to_string()
                                                } else {
                                                    "换个关键词试试".to_string()
                                                }}
                                            </div>
                                        </div>
                                    }
                                    .into_any()
                                } else {
                                    view! {
                                        <div>
                                            {filtered
                                                .into_iter()
                                                .map(|model| {
                                                    render_row(
                                                        model,
                                                        selected,
                                                        draft,
                                                        selected_model,
                                                        merge_target,
                                                        form_key,
                                                    )
                                                })
                                                .collect_view()}
                                        </div>
                                    }
                                    .into_any()
                                }
                            }
                        }}
                    </div>
                </aside>

                <section class="flex-1 overflow-y-auto">{form_content}</section>
            </div>

            // 通用删除确认：与角色面板共用应用内模态，替换浏览器原生 confirm。
            {move || {
                if !show_delete_modal.get() {
                    return view! {}.into_any();
                }
                let label = draft
                    .get()
                    .map(|current| current.display)
                    .filter(|value| !value.trim().is_empty())
                    .unwrap_or_else(|| kind.singular().to_string());
                let line = format!("确定删除「{label}」？此操作不可撤销。");
                let on_cancel = Callback::new(move |()| {
                    show_delete_modal.set(false);
                    modal_error.set(None);
                });
                view! {
                    <CharacterModal
                        dialog_id=format!("yz-generic-delete-{}", kind.slug())
                        title=format!("删除{}", kind.singular())
                        confirm_label="删除".to_string()
                        busy_label="删除中…".to_string()
                        busy=busy
                        confirm_disabled=Signal::derive(|| false)
                        destructive=true
                        error=modal_error
                        on_cancel=on_cancel
                        on_confirm=confirm_delete
                    >
                        <p class="yz-char-modal-line">{line}</p>
                    </CharacterModal>
                }
                .into_any()
            }}
        </div>
    }
}

/// 角色定位筛选选项（`none` 匹配空值与枚举外旧值）。
const ROLE_FILTERS: &[(&str, &str)] = &[
    ("all", "全部"),
    ("protagonist", "主角"),
    ("femaleLead", "女主"),
    ("supporting", "配角"),
    ("minor", "路人甲"),
    ("none", "未设定"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CharSort {
    Default,
    Name,
    Updated,
}

impl CharSort {
    fn value(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Name => "name",
            Self::Updated => "updated",
        }
    }

    fn from_value(value: &str) -> Self {
        match value {
            "name" => Self::Name,
            "updated" => Self::Updated,
            _ => Self::Default,
        }
    }
}

/// 只接受 `#hex` 或 `rgb()/rgba()/hsl()/hsla()` 形式的角色自定义颜色，避免样式注入。
fn safe_css_color(raw: Option<&str>) -> Option<String> {
    let raw = raw?.trim();
    if raw.is_empty() || raw.len() > 48 {
        return None;
    }
    let lower = raw.to_ascii_lowercase();
    let hex_ok = lower
        .strip_prefix('#')
        .map(|hex| {
            !hex.is_empty()
                && hex.len() <= 8
                && hex.chars().all(|ch| ch.is_ascii_hexdigit())
        })
        .unwrap_or(false);
    let fn_ok = (lower.starts_with("rgb(")
        || lower.starts_with("rgba(")
        || lower.starts_with("hsl(")
        || lower.starts_with("hsla("))
        && lower.ends_with(')')
        && lower.chars().all(|ch| {
            ch.is_ascii_alphanumeric()
                || matches!(ch, '(' | ')' | ',' | '.' | '%' | ' ' | '/' | '-')
        });
    if hex_ok || fn_ok {
        Some(raw.to_string())
    } else {
        None
    }
}

/// 角色头像：有 `thumbnail` 显示缩略图；否则显示首字色块（`color` 优先，其次定位 token 色）。
fn character_avatar(character: &characters::Character, size: &'static str) -> AnyView {
    let role_cls = characters::role_class(character.role.as_deref());
    let thumbnail = character
        .thumbnail
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if let Some(src) = thumbnail {
        return view! {
            <span class=format!("yz-char-avatar {size}")>
                <img class="yz-char-avatar-img" src=src.to_string() alt="" loading="lazy"/>
            </span>
        }
        .into_any();
    }
    let initial = characters::name_initial(&character.name);
    if let Some(color) = safe_css_color(character.color.as_deref()) {
        return view! {
            <span
                class=format!("yz-char-avatar {size} has-color")
                style=format!("background-color: {color}")
            >
                {initial}
            </span>
        }
        .into_any();
    }
    view! {
        <span class=format!("yz-char-avatar {size} yz-role-{role_cls}")>{initial}</span>
    }
    .into_any()
}

fn character_matches(character: &characters::Character, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let role_label = characters::role_label(character.role.as_deref());
    character.name.to_lowercase().contains(&query)
        || character
            .aliases
            .iter()
            .any(|alias| alias.to_lowercase().contains(&query))
        || character
            .tags
            .iter()
            .any(|tag| tag.to_lowercase().contains(&query))
        || role_label.to_lowercase().contains(&query)
}

fn role_filter_matches(character: &characters::Character, filter: &str) -> bool {
    match filter {
        "all" | "" => true,
        "none" => characters::role_value(character.role.as_deref()).is_empty(),
        other => characters::role_value(character.role.as_deref()) == other,
    }
}

fn tag_filter_matches(character: &characters::Character, tag: Option<&str>) -> bool {
    match tag {
        None => true,
        Some(tag) => character.tags.iter().any(|value| value.trim() == tag),
    }
}

/// 从角色详情 chip 跳转到章节：派发事件（项目页监听后切换 `selected`）、打开编辑区，
/// 并更新路由作为刷新 / 重挂载时的兜底。
fn open_chapter_from_character(
    project_id: &str,
    chapter_id: &str,
    navigate: &impl Fn(&str, NavigateOptions),
) {
    let detail = js_sys::Object::new();
    let _ = js_sys::Reflect::set(
        &detail,
        &wasm_bindgen::JsValue::from_str("chapterId"),
        &wasm_bindgen::JsValue::from_str(chapter_id),
    );
    crate::features::editor::dispatch_custom_event("nm:open-chapter", detail.as_ref());
    crate::features::shell::open_panel("editor");
    if let Some(storage) = web_sys::window().and_then(|window| window.local_storage().ok().flatten()) {
        let _ = storage.set_item("nm:web-rs:current-chapter", chapter_id);
    }
    navigate(
        &format!("/project/{project_id}/{chapter_id}"),
        NavigateOptions::default(),
    );
}

/// 角色面板的应用内模态壳：初始焦点落「取消」、Tab 焦点陷阱、Escape 取消、
/// 背景遮罩点击取消；失败信息显示在弹窗内。
#[component]
fn CharacterModal(
    dialog_id: String,
    title: String,
    confirm_label: String,
    busy_label: String,
    busy: RwSignal<bool>,
    confirm_disabled: Signal<bool>,
    destructive: bool,
    error: RwSignal<Option<String>>,
    on_cancel: Callback<()>,
    on_confirm: Callback<()>,
    children: Children,
) -> impl IntoView {
    let dialog_ref = NodeRef::<leptos::html::Div>::new();
    let cancel_ref = NodeRef::<leptos::html::Button>::new();

    // 破坏性操作默认落点放在「取消」，避免误按 Enter 直接执行。
    cancel_ref.on_load(|el| {
        let _ = el.focus();
    });

    let on_keydown = move |ev: web_sys::KeyboardEvent| {
        if ev.key() == "Escape" {
            if busy.get_untracked() {
                return;
            }
            ev.prevent_default();
            ev.stop_propagation();
            on_cancel.run(());
            return;
        }
        if ev.key() != "Tab" {
            return;
        }
        let Some(dialog) = dialog_ref.get() else {
            return;
        };
        let Ok(list) = dialog.query_selector_all(
            "button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex=\"-1\"])",
        ) else {
            return;
        };
        let count = list.length();
        if count == 0 {
            ev.prevent_default();
            return;
        }
        let item = |index: u32| {
            list.get(index)
                .and_then(|node| node.dyn_into::<web_sys::Element>().ok())
        };
        let (Some(first), Some(last)) = (item(0), item(count - 1)) else {
            return;
        };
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
            .and_then(|window| window.document())
            .and_then(|document| document.active_element());
        let Some(active) = active else {
            ev.prevent_default();
            focus(&first);
            return;
        };
        if ev.shift_key() {
            if same(&active, &first) {
                ev.prevent_default();
                focus(&last);
            }
        } else if same(&active, &last) {
            ev.prevent_default();
            focus(&first);
        }
    };

    // 键盘处理挂在 window 上：焦点落到 body（例如按钮 busy 后变 disabled）时
    // Escape / Tab 陷阱仍然生效；组件卸载时移除监听。
    {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "keydown",
            move |ev| {
                let ev: web_sys::KeyboardEvent = ev.unchecked_into();
                on_keydown(ev);
            },
        );
        on_cleanup(move || listener.remove());
    }

    let title_id = format!("{dialog_id}-title");
    let title_id_attr = title_id.clone();
    let confirm_class = if destructive {
        "nm-modal-btn yz-char-modal-danger"
    } else {
        "nm-modal-btn yz-char-modal-primary"
    };

    view! {
        <div class="nm-modal-overlay" role="presentation" on:click=move |_| on_cancel.run(())>
            <div
                node_ref=dialog_ref
                class="nm-modal-card yz-char-modal-card"
                role="dialog"
                aria-modal="true"
                aria-labelledby=title_id_attr
                tabindex="-1"
                on:click=move |ev| ev.stop_propagation()
            >
                <div class="nm-modal-header flex items-center gap-2">
                    <h2 id=title_id class="nm-modal-title flex-1">{title}</h2>
                    <button
                        type="button"
                        class="nm-modal-close"
                        aria-label="关闭"
                        on:click=move |_| on_cancel.run(())
                    >
                        "✕"
                    </button>
                </div>
                <div class="nm-modal-body yz-char-modal-body px-3 py-3 space-y-2">
                    {children()}
                    <Show when=move || error.get().is_some()>
                        <div class="yz-char-modal-error" role="alert">
                            {move || error.get().unwrap_or_default()}
                        </div>
                    </Show>
                </div>
                <div class="nm-modal-footer">
                    <button
                        type="button"
                        node_ref=cancel_ref
                        class="nm-modal-btn"
                        disabled=move || busy.get()
                        on:click=move |_| on_cancel.run(())
                    >
                        "取消"
                    </button>
                    <button
                        type="button"
                        class=confirm_class
                        disabled=move || busy.get() || confirm_disabled.get()
                        on:click=move |_| on_confirm.run(())
                    >
                        {move || if busy.get() { busy_label.clone() } else { confirm_label.clone() }}
                    </button>
                </div>
            </div>
        </div>
    }
}

/// 角色面板（P0）：档案详情、关系管理、状态时间线、出场章节、列表筛选排序与
/// 应用内删除 / 合并确认（含影响预览）。
#[component]
pub fn CharacterPanel(project_id: String) -> impl IntoView {
    let refresh = RwSignal::new(0u32);
    let form_key = RwSignal::new(0u32);
    let search = RwSignal::new(String::new());
    let role_filter = RwSignal::new("all".to_string());
    let tag_filter = RwSignal::new(None::<String>);
    let sort = RwSignal::new(CharSort::Default);
    let selected = RwSignal::new(None::<String>);
    let selected_char = RwSignal::new(None::<characters::Character>);
    let is_new = RwSignal::new(false);
    let draft = RwSignal::new(None::<Draft>);
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let notice = RwSignal::new(None::<String>);
    let notice_seq = RwSignal::new(0u32);
    let modal_error = RwSignal::new(None::<String>);
    let show_delete_modal = RwSignal::new(false);
    let show_merge_modal = RwSignal::new(false);
    let show_similar_modal = RwSignal::new(false);
    let confirm_delete_relation = RwSignal::new(None::<characters::CharacterRelation>);
    let merge_target = RwSignal::new(String::new());
    let show_rel_form = RwSignal::new(false);
    let rel_target = RwSignal::new(String::new());
    let rel_type = RwSignal::new(String::new());
    let rel_direction = RwSignal::new("mutual".to_string());
    let rel_description = RwSignal::new(String::new());
    let rel_chapter = RwSignal::new(String::new());
    let rel_form_error = RwSignal::new(None::<String>);
    let rel_busy = RwSignal::new(false);
    let navigate = use_navigate();

    // 轻提示 2 秒后自动消失；代次避免旧定时器清掉新提示。
    let set_notice = move |text: String| {
        notice.set(Some(text));
        let seq = notice_seq.get_untracked().wrapping_add(1);
        notice_seq.set(seq);
        if let Some(window) = web_sys::window() {
            let cb = wasm_bindgen::closure::Closure::once(move || {
                if notice_seq.try_get_untracked() == Some(seq) {
                    let _ = notice.try_set(None);
                }
            });
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                cb.as_ref().unchecked_ref(),
                2000,
            );
            cb.forget();
        }
    };

    // 外部入口创建实体后派发 nm:entities-changed：只刷新角色列表。
    {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "nm:entities-changed",
            move |ev| {
                let ev: web_sys::CustomEvent = ev.unchecked_into();
                let changed = js_sys::Reflect::get(
                    &ev.detail(),
                    &wasm_bindgen::JsValue::from_str("kind"),
                )
                .ok()
                .and_then(|value| value.as_string());
                if changed.as_deref().map_or(true, |value| value == "characters") {
                    refresh.update(|n| *n += 1);
                }
            },
        );
        on_cleanup(move || listener.remove());
    }

    // 章节列表变化（删除 / 还原 / 重排）后刷新，保证关系与状态按最新章节标题解析。
    {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "nm:chapters-changed",
            move |_| {
                refresh.update(|n| *n += 1);
            },
        );
        on_cleanup(move || listener.remove());
    }

    let pid_for_list = project_id.clone();
    let items = LocalResource::new(move || {
        let _ = refresh.get();
        let pid = pid_for_list.clone();
        async move { characters::list(&pid).await }
    });

    // 活跃章节索引：关系 / 状态里的 chapterId 解析成「第 N 章 · 标题」。
    let pid_for_chapters_resource = project_id.clone();
    let chapters = LocalResource::new(move || {
        let _ = refresh.get();
        let pid = pid_for_chapters_resource.clone();
        async move { list_chapters(&pid).await }
    });

    let pid_for_appearances_resource = project_id.clone();
    let appearances = LocalResource::new(move || {
        let _ = refresh.get();
        let pid = pid_for_appearances_resource.clone();
        let id = selected.get();
        async move {
            match id {
                Some(id) if !id.is_empty() => characters::appearances(&pid, &id).await,
                _ => Ok(Vec::new()),
            }
        }
    });

    // 列表刷新后同步选中角色的最新数据（含 backRelations）。
    // 只接受更新版本，避免在途的旧列表响应覆盖刚由关系接口 / 合并接口返回的新数据。
    Effect::new(move |_| {
        let Some(Ok(list)) = items.get() else {
            return;
        };
        let Some(id) = selected.get() else {
            return;
        };
        let Some(found) = list.into_iter().find(|character| character.id == id) else {
            return;
        };
        let should_update = match selected_char.get_untracked() {
            None => true,
            Some(current) => current.id != found.id || found.updated_at > current.updated_at,
        };
        if should_update {
            selected_char.set(Some(found));
        }
    });

    let open_new = Callback::new({
        let project_id = project_id.clone();
        move |()| {
            let blank = characters::Character {
                project_id: project_id.clone(),
                name: "新角色".to_string(),
                ..Default::default()
            };
            selected.set(None);
            selected_char.set(None);
            is_new.set(true);
            draft.set(Some(Draft {
                id: None,
                is_new: true,
                display: "新角色".to_string(),
                fields: blank.fields(),
            }));
            show_rel_form.set(false);
            rel_form_error.set(None);
            show_delete_modal.set(false);
            show_merge_modal.set(false);
            show_similar_modal.set(false);
            confirm_delete_relation.set(None);
            merge_target.set(String::new());
            error.set(None);
            modal_error.set(None);
            notice.set(None);
            form_key.update(|n| *n += 1);
        }
    });

    let cancel_new = Callback::new(move |()| {
        selected.set(None);
        selected_char.set(None);
        is_new.set(false);
        draft.set(None);
        error.set(None);
        form_key.update(|n| *n += 1);
    });

    let save_character = Callback::new({
        let project_id = project_id.clone();
        move |()| {
            if busy.get_untracked() {
                return;
            }
            let Some(current_draft) = draft.get_untracked() else {
                return;
            };
            let creating = is_new.get_untracked();
            let base = if creating {
                characters::Character {
                    project_id: project_id.clone(),
                    ..Default::default()
                }
            } else {
                match selected_char.get_untracked() {
                    Some(character) => character,
                    None => return,
                }
            };
            let model = base.with_fields(&current_draft.fields);
            let request = if creating {
                model.create_body(&project_id)
            } else {
                model.update_body()
            };
            let id = model.id().to_string();
            let pid = project_id.clone();
            busy.set(true);
            error.set(None);
            notice.set(None);
            spawn_local(async move {
                let result = if creating {
                    characters::create(&pid, &request).await
                } else {
                    characters::update(&pid, &id, &request).await
                };
                match result {
                    Ok(value) => {
                        if let Ok(character) =
                            serde_json::from_value::<characters::Character>(value.clone())
                        {
                            if creating {
                                // 清掉可能把新角色过滤掉的筛选条件，保证新角色出现在列表里。
                                search.set(String::new());
                                role_filter.set("all".to_string());
                                tag_filter.set(None);
                            }
                            let cid = character.id.clone();
                            let next_draft = draft_from(&character, false);
                            selected.set(Some(cid));
                            selected_char.set(Some(character));
                            draft.set(Some(next_draft));
                            is_new.set(false);
                            set_notice(if creating {
                                "已创建".to_string()
                            } else {
                                "已保存".to_string()
                            });
                            refresh.update(|n| *n += 1);
                            form_key.update(|n| *n += 1);
                        } else if creating {
                            search.set(String::new());
                            role_filter.set("all".to_string());
                            tag_filter.set(None);
                            let created_id = value
                                .get("id")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or_default()
                                .to_string();
                            if !created_id.is_empty() {
                                selected.set(Some(created_id));
                            }
                            draft.set(None);
                            is_new.set(false);
                            set_notice("已创建".to_string());
                            refresh.update(|n| *n += 1);
                            form_key.update(|n| *n += 1);
                        } else {
                            error.set(Some("保存成功但响应解析失败，请刷新列表".to_string()));
                            refresh.update(|n| *n += 1);
                        }
                    }
                    Err(err) => error.set(Some(err.to_string())),
                }
                busy.set(false);
            });
        }
    });

    let open_delete_modal = Callback::new(move |()| {
        if is_new.get_untracked() || selected_char.get_untracked().is_none() {
            return;
        }
        modal_error.set(None);
        show_delete_modal.set(true);
    });

    let open_merge_modal = Callback::new(move |()| {
        if is_new.get_untracked() || selected_char.get_untracked().is_none() {
            return;
        }
        modal_error.set(None);
        show_merge_modal.set(true);
    });

    let open_similar_modal = Callback::new(move |()| {
        if busy.get_untracked() {
            return;
        }
        modal_error.set(None);
        show_similar_modal.set(true);
    });

    let toggle_rel_form = Callback::new(move |()| {
        if show_rel_form.get_untracked() {
            show_rel_form.set(false);
            rel_form_error.set(None);
        } else {
            rel_target.set(String::new());
            rel_type.set(String::new());
            rel_direction.set("mutual".to_string());
            rel_description.set(String::new());
            rel_chapter.set(String::new());
            rel_form_error.set(None);
            show_rel_form.set(true);
        }
    });

    let pid_for_form = project_id.clone();
    let pid_for_relations = project_id.clone();
    let pid_for_appearances = project_id.clone();
    let pid_delete_modal = project_id.clone();
    let pid_rel_modal = project_id.clone();
    let pid_merge_modal = project_id.clone();
    let pid_similar_modal = project_id.clone();

    let detail_header = move || -> AnyView {
        let Some(current) = selected_char.get() else {
            return view! {}.into_any();
        };
        let name = current.display_name();
        let role_cls = characters::role_class(current.role.as_deref());
        let role_label = characters::role_label(current.role.as_deref());
        let avatar = character_avatar(&current, "is-lg");
        let aliases = current.aliases.clone();
        let tags = current.tags.clone();
        let active_tag = tag_filter.get();
        view! {
            <header class="yz-char-header">
                {avatar}
                <div class="yz-char-title-block">
                    <div class="yz-char-title-row">
                        <h2 class="yz-char-name">{name}</h2>
                        <span class=format!("yz-role-badge yz-role-{role_cls}")>{role_label}</span>
                    </div>
                    {if aliases.is_empty() {
                        view! {}.into_any()
                    } else {
                        view! {
                            <div class="yz-char-tags-line">
                                <span class="yz-char-tags-label">"别名"</span>
                                {aliases
                                    .into_iter()
                                    .map(|alias| view! { <span class="yz-chip">{alias}</span> })
                                    .collect_view()}
                            </div>
                        }
                        .into_any()
                    }}
                    {if tags.is_empty() {
                        view! {}.into_any()
                    } else {
                        view! {
                            <div class="yz-char-tags-line">
                                <span class="yz-char-tags-label">"标签"</span>
                                {tags
                                    .into_iter()
                                    .map(|tag| {
                                        let is_active = active_tag.as_deref() == Some(tag.as_str());
                                        let tag_for_click = tag.clone();
                                        view! {
                                            <button
                                                type="button"
                                                class=if is_active {
                                                    "yz-chip yz-chip-btn is-active"
                                                } else {
                                                    "yz-chip yz-chip-btn"
                                                }
                                                aria-pressed=is_active.to_string()
                                                on:click=move |_| {
                                                    if tag_filter.get_untracked().as_deref()
                                                        == Some(tag_for_click.as_str())
                                                    {
                                                        tag_filter.set(None);
                                                    } else {
                                                        tag_filter.set(Some(tag_for_click.clone()));
                                                    }
                                                }
                                            >
                                                {tag}
                                            </button>
                                        }
                                    })
                                    .collect_view()}
                            </div>
                        }
                        .into_any()
                    }}
                </div>
            </header>
        }
        .into_any()
    };

    let detail_form = move || -> AnyView {
        let _ = form_key.get();
        let Some(current) = draft.get_untracked() else {
            return view! {}.into_any();
        };
        let creating = current.is_new;
        let fields = current.fields.clone();
        let pid = pid_for_form.clone();
        view! {
            <section class="yz-char-section">
                <div class="yz-char-section-head">
                    <span class="yz-char-section-title">"基础档案"</span>
                </div>
                <div class="yz-char-form-stack">
                    {fields
                        .into_iter()
                        .map(|field| {
                            field_editor(field, draft, EntityKind::Characters, pid.clone())
                        })
                        .collect_view()}
                </div>
                <div class="yz-char-actions">
                    <button
                        type="button"
                        class="nm-btn-apple-primary"
                        disabled=move || busy.get()
                        on:click=move |_| save_character.run(())
                    >
                        {move || if busy.get() { "保存中…" } else { "保存" }}
                    </button>
                    {if creating {
                        view! {
                            <button
                                type="button"
                                class="nm-btn-apple-ghost"
                                disabled=move || busy.get()
                                on:click=move |_| cancel_new.run(())
                            >
                                "取消"
                            </button>
                        }
                        .into_any()
                    } else {
                        view! {
                            <button
                                type="button"
                                class="nm-btn-apple-destructive"
                                disabled=move || busy.get()
                                on:click=move |_| open_delete_modal.run(())
                            >
                                "删除角色"
                            </button>
                        }
                        .into_any()
                    }}
                </div>
            </section>
        }
        .into_any()
    };

    let relations_section = move || -> AnyView {
        if is_new.get() {
            return view! {}.into_any();
        }
        let Some(current) = selected_char.get() else {
            return view! {}.into_any();
        };
        let current_id = current.id.clone();
        let current_name = current.display_name();
        let own = current.relation_list();
        let back = current.back_relation_list();
        let own_len = own.len();
        let back_len = back.len();
        let total = own_len + back_len;
        let chapter_index =
            ChapterTitleIndex::from_chapters(&chapters.get().and_then(|result| result.ok()).unwrap_or_default());
        let form_chapters = chapters.get().and_then(|result| result.ok()).unwrap_or_default();
        let list = items.get().and_then(|result| result.ok()).unwrap_or_default();
        let name_of = |id: &str| {
            list.iter()
                .find(|character| character.id == id)
                .map(|character| character.display_name())
        };
        let others: Vec<characters::Character> = list
            .iter()
            .filter(|character| character.id != current_id)
            .cloned()
            .collect();

        let own_rows = own
            .into_iter()
            .map(|relation| {
                let target_id = relation.target_id.clone();
                let (target_name, unknown) = match name_of(&target_id) {
                    Some(name) => (name, false),
                    None => ("未知角色".to_string(), true),
                };
                let arrow = characters::direction_arrow(
                    relation.normalized_direction(),
                    &current_name,
                    &target_name,
                );
                let type_label = relation.type_label().to_string();
                let description = relation.description_text().map(str::to_string);
                let chapter_badge = chapter_index
                    .badge(relation.chapter_id.as_deref(), relation.chapter_number());
                let delete_rel = relation.clone();
                let delete_label = format!("删除与{}的{}关系", target_name, type_label);
                view! {
                    <div class="yz-char-rel">
                        <div class="yz-char-rel-main">
                            <div class="yz-char-rel-top">
                                <span class="yz-char-rel-type">{type_label}</span>
                                <span class=if unknown {
                                    "yz-char-rel-arrow is-unknown"
                                } else {
                                    "yz-char-rel-arrow"
                                }>{arrow}</span>
                                {chapter_badge
                                    .map(|badge| view! { <span class="yz-char-rel-badge">{badge}</span> })}
                            </div>
                            {description.map(|text| view! { <div class="yz-char-rel-desc">{text}</div> })}
                        </div>
                        <button
                            type="button"
                            class="yz-char-rel-delete"
                            aria-label=delete_label
                            on:click=move |_| {
                                modal_error.set(None);
                                confirm_delete_relation.set(Some(delete_rel.clone()));
                            }
                        >
                            "删除"
                        </button>
                    </div>
                }
            })
            .collect_view();

        let back_rows = back
            .into_iter()
            .map(|relation| {
                let source_id = relation.source_id.clone().unwrap_or_default();
                let (source_name, unknown) = match name_of(&source_id) {
                    Some(name) => (name, false),
                    None => ("未知角色".to_string(), true),
                };
                let arrow = characters::direction_arrow(
                    relation.normalized_direction(),
                    &current_name,
                    &source_name,
                );
                let type_label = relation.type_label().to_string();
                let description = relation.description_text().map(str::to_string);
                let chapter_badge = chapter_index
                    .badge(relation.chapter_id.as_deref(), relation.chapter_number());
                let source_line = format!("来源：{source_name}");
                view! {
                    <div class="yz-char-rel is-mirror">
                        <div class="yz-char-rel-main">
                            <div class="yz-char-rel-top">
                                <span class="yz-char-rel-type">{type_label}</span>
                                <span class=if unknown {
                                    "yz-char-rel-arrow is-unknown"
                                } else {
                                    "yz-char-rel-arrow"
                                }>{arrow}</span>
                                <span class="yz-char-rel-source">{source_line}</span>
                                {chapter_badge
                                    .map(|badge| view! { <span class="yz-char-rel-badge">{badge}</span> })}
                            </div>
                            {description.map(|text| view! { <div class="yz-char-rel-desc">{text}</div> })}
                        </div>
                    </div>
                }
            })
            .collect_view();

        let own_empty = own_len == 0;
        let back_empty = back_len == 0;

        let form_current_id = current_id.clone();
        let form_others = others;
        let form_pid = pid_for_relations.clone();
        let rel_form = move || -> AnyView {
            if !show_rel_form.get() {
                return view! {}.into_any();
            }
            let options = form_others
                .iter()
                .map(|character| {
                    let id = character.id.clone();
                    let name = character.display_name();
                    view! { <option value=id>{name}</option> }
                })
                .collect_view();
            let chapter_options = form_chapters
                .iter()
                .map(|chapter| {
                    let id = chapter.id.clone();
                    let label = chapter_option_label(chapter.order, &chapter.title);
                    view! { <option value=id>{label}</option> }
                })
                .collect_view();
            let current_id_for_submit = form_current_id.clone();
            let pid_for_submit = form_pid.clone();
            let submit = move |_| {
                if rel_busy.get_untracked() {
                    return;
                }
                let target = rel_target.get_untracked().trim().to_string();
                let rel_type_value = rel_type.get_untracked().trim().to_string();
                if target.is_empty() {
                    rel_form_error.set(Some("请选择目标角色".to_string()));
                    return;
                }
                if target == current_id_for_submit {
                    rel_form_error.set(Some("不能建立与自身的关系".to_string()));
                    return;
                }
                if rel_type_value.is_empty() {
                    rel_form_error.set(Some("请填写关系类型".to_string()));
                    return;
                }
                if rel_type_value.chars().count() > 64 {
                    rel_form_error.set(Some("关系类型过长".to_string()));
                    return;
                }
                let chapter_raw = rel_chapter.get_untracked().trim().to_string();
                let chapter_id = if chapter_raw.is_empty() {
                    None
                } else {
                    Some(chapter_raw)
                };
                let body = characters::relation_body(
                    &target,
                    &rel_type_value,
                    &rel_direction.get_untracked(),
                    &rel_description.get_untracked(),
                    chapter_id.as_deref(),
                );
                let pid = pid_for_submit.clone();
                let cid = current_id_for_submit.clone();
                rel_busy.set(true);
                rel_form_error.set(None);
                spawn_local(async move {
                    match characters::add_relation(&pid, &cid, &body).await {
                        Ok(updated) => {
                            selected_char.set(Some(updated));
                            show_rel_form.set(false);
                            rel_form_error.set(None);
                            rel_target.set(String::new());
                            rel_type.set(String::new());
                            rel_direction.set("mutual".to_string());
                            rel_description.set(String::new());
                            rel_chapter.set(String::new());
                            set_notice("已添加关系".to_string());
                            refresh.update(|n| *n += 1);
                        }
                        Err(err) => {
                            let msg = err.message.trim();
                            rel_form_error.set(Some(if msg.is_empty() {
                                "添加失败，请重试".to_string()
                            } else {
                                msg.to_string()
                            }));
                        }
                    }
                    rel_busy.set(false);
                });
            };
            view! {
                <div class="yz-char-form">
                    <div class="yz-char-form-title">"新增关系"</div>
                    <div class="yz-char-form-grid">
                        <label class="yz-char-field">
                            <span class="yz-char-field-label">"目标角色"</span>
                            <select
                                class="nm-input"
                                prop:value=rel_target.get_untracked()
                                on:change=move |ev| rel_target.set(event_target_value(&ev))
                            >
                                <option value="">"选择角色"</option>
                                {options}
                            </select>
                        </label>
                        <label class="yz-char-field">
                            <span class="yz-char-field-label">"关系类型"</span>
                            <input
                                class="nm-input"
                                type="text"
                                placeholder="如：师徒 / 宿敌 / 恋人"
                                prop:value=rel_type.get_untracked()
                                on:input=move |ev| rel_type.set(event_target_value(&ev))
                            />
                        </label>
                        <label class="yz-char-field">
                            <span class="yz-char-field-label">"方向"</span>
                            <select
                                class="nm-input"
                                prop:value=rel_direction.get_untracked()
                                on:change=move |ev| rel_direction.set(event_target_value(&ev))
                            >
                                {characters::DIRECTION_OPTIONS
                                    .iter()
                                    .map(|(value, label)| {
                                        let value = *value;
                                        view! { <option value=value>{*label}</option> }
                                    })
                                    .collect_view()}
                            </select>
                        </label>
                        <label class="yz-char-field">
                            <span class="yz-char-field-label">"出场章节"</span>
                            <select
                                class="nm-input"
                                prop:value=rel_chapter.get_untracked()
                                on:change=move |ev| rel_chapter.set(event_target_value(&ev))
                            >
                                <option value="">"不关联章节"</option>
                                {chapter_options}
                            </select>
                        </label>
                    </div>
                    <label class="yz-char-field">
                        <span class="yz-char-field-label">"说明"</span>
                        <textarea
                            class="nm-input yz-char-textarea"
                            placeholder="可选，补充这段关系的来由"
                            prop:value=rel_description.get_untracked()
                            on:input=move |ev| rel_description.set(event_target_value(&ev))
                        ></textarea>
                    </label>
                    <Show when=move || rel_form_error.get().is_some()>
                        <div class="yz-char-form-error" role="alert">
                            {move || rel_form_error.get().unwrap_or_default()}
                        </div>
                    </Show>
                    <div class="yz-char-form-actions">
                        <button
                            type="button"
                            class="nm-btn-apple-ghost"
                            disabled=move || rel_busy.get()
                            on:click=move |_| {
                                show_rel_form.set(false);
                                rel_form_error.set(None);
                            }
                        >
                            "取消"
                        </button>
                        <button
                            type="button"
                            class="nm-btn-apple-primary"
                            disabled=move || rel_busy.get()
                            on:click=submit
                        >
                            {move || if rel_busy.get() { "添加中…" } else { "添加" }}
                        </button>
                    </div>
                </div>
            }
            .into_any()
        };

        view! {
            <section class="yz-char-section">
                <div class="yz-char-section-head">
                    <span class="yz-char-section-title">{format!("关系（{total}）")}</span>
                    <button
                        type="button"
                        class="nm-btn-apple-ghost yz-char-add-rel"
                        disabled=move || busy.get()
                        on:click=move |_| toggle_rel_form.run(())
                    >
                        "＋ 新增关系"
                    </button>
                </div>
                {rel_form()}
                {if own_empty && back_empty {
                    view! {
                        <div class="yz-char-empty">"暂无关系，点击「＋ 新增关系」添加"</div>
                    }
                    .into_any()
                } else {
                    view! {
                        <div class="yz-char-rel-groups">
                            {if own_empty {
                                view! {}.into_any()
                            } else {
                                view! { <div class="yz-char-rel-list">{own_rows}</div> }.into_any()
                            }}
                            {if back_empty {
                                view! {}.into_any()
                            } else {
                                view! {
                                    <div class="yz-char-rel-back">
                                        <div class="yz-char-rel-back-title">
                                            {format!("他人记录（{back_len}）")}
                                        </div>
                                        <div class="yz-char-rel-list">{back_rows}</div>
                                    </div>
                                }
                                .into_any()
                            }}
                        </div>
                    }
                    .into_any()
                }}
            </section>
        }
        .into_any()
    };

    let timeline_section = move || -> AnyView {
        if is_new.get() {
            return view! {}.into_any();
        }
        let Some(current) = selected_char.get() else {
            return view! {}.into_any();
        };
        let chapter_index =
            ChapterTitleIndex::from_chapters(&chapters.get().and_then(|result| result.ok()).unwrap_or_default());
        let mut states = current.state_list();
        states.sort_by_key(|state| {
            chapter_index
                .resolved_order(state.chapter_id.as_deref(), state.chapter_number())
                .unwrap_or(i64::MAX)
        });
        let count = states.len();
        view! {
            <section class="yz-char-section">
                <div class="yz-char-section-head">
                    <span class="yz-char-section-title">{format!("状态变化（{count}）")}</span>
                </div>
                {if states.is_empty() {
                    view! { <div class="yz-char-empty">"暂无状态记录"</div> }.into_any()
                } else {
                    view! {
                        <div class="yz-char-timeline">
                            {states
                                .into_iter()
                                .map(|state| {
                                    let chapter_prefix = chapter_index
                                        .badge(state.chapter_id.as_deref(), state.chapter_number())
                                        .map(|badge| format!("{badge} · "))
                                        .unwrap_or_default();
                                    let field = if state.field.trim().is_empty() {
                                        "状态".to_string()
                                    } else {
                                        state.field.trim().to_string()
                                    };
                                    let old_value = state
                                        .old_value
                                        .as_deref()
                                        .map(str::trim)
                                        .filter(|value| !value.is_empty())
                                        .unwrap_or("—");
                                    let new_value = state
                                        .new_value
                                        .as_deref()
                                        .map(str::trim)
                                        .filter(|value| !value.is_empty())
                                        .unwrap_or("—");
                                    let line =
                                        format!("{chapter_prefix}{field}：{old_value} → {new_value}");
                                    let description = state
                                        .description
                                        .as_deref()
                                        .map(str::trim)
                                        .filter(|value| !value.is_empty())
                                        .map(str::to_string);
                                    view! {
                                        <div class="yz-char-timeline-item">
                                            <div class="yz-char-timeline-line">{line}</div>
                                            {description.map(|text| view! {
                                                <div class="yz-char-timeline-desc">{text}</div>
                                            })}
                                        </div>
                                    }
                                })
                                .collect_view()}
                        </div>
                    }
                    .into_any()
                }}
            </section>
        }
        .into_any()
    };

    let appearances_section = move || -> AnyView {
        if is_new.get() || selected_char.get().is_none() {
            return view! {}.into_any();
        }
        let apps: Vec<characters::Appearance> = match appearances.get() {
            Some(Ok(list)) => list,
            _ => Vec::new(),
        };
        let count = apps.len();
        let pid = pid_for_appearances.clone();
        view! {
            <section class="yz-char-section">
                <div class="yz-char-section-head">
                    <span class="yz-char-section-title">{format!("出场章节（{count}）")}</span>
                </div>
                {if apps.is_empty() {
                    view! {
                        <div class="yz-char-empty">
                            <div>"暂未统计到出场章节"</div>
                            <div class="yz-char-empty-hint">
                                "通过编辑角色出场章节或 AI 识别写入"
                            </div>
                        </div>
                    }
                    .into_any()
                } else {
                    view! {
                        <div class="yz-char-appearances">
                            {apps
                                .into_iter()
                                .map(|appearance| {
                                    let title = if appearance.title.trim().is_empty() {
                                        "未命名章节".to_string()
                                    } else {
                                        appearance.title.clone()
                                    };
                                    let chapter_id = appearance.chapter_id.clone();
                                    let order = appearance.order;
                                    let word_count = appearance.word_count;
                                    let pid = pid.clone();
                                    let navigate = navigate.clone();
                                    let aria = format!("第 {order} 章 {title}");
                                    view! {
                                        <button
                                            type="button"
                                            class="yz-char-appearance-chip"
                                            title=format!("第 {order} 章 · {word_count} 字")
                                            aria-label=aria
                                            on:click=move |_| {
                                                open_chapter_from_character(&pid, &chapter_id, &navigate)
                                            }
                                        >
                                            {title}
                                        </button>
                                    }
                                })
                                .collect_view()}
                        </div>
                    }
                    .into_any()
                }}
            </section>
        }
        .into_any()
    };

    let merge_section = move || -> AnyView {
        if is_new.get() {
            return view! {}.into_any();
        }
        let Some(current) = selected_char.get() else {
            return view! {}.into_any();
        };
        let list = items.get().and_then(|result| result.ok()).unwrap_or_default();
        if !list.iter().any(|character| character.id != current.id) {
            return view! {}.into_any();
        }
        view! {
            <section class="yz-char-section">
                <div class="yz-char-section-head">
                    <span class="yz-char-section-title">"合并"</span>
                </div>
                <p class="yz-char-hint">
                    "把当前角色并入另一个角色；合并前会展示影响预览，确认后不可撤销。"
                </p>
                <div class="yz-char-actions yz-char-actions-start">
                    <button
                        type="button"
                        class="nm-btn-apple-secondary"
                        on:click=move |_| open_merge_modal.run(())
                    >
                        "合并到其他角色…"
                    </button>
                </div>
            </section>
        }
        .into_any()
    };

    view! {
        <div class="h-full flex flex-col bg-background text-foreground">
            <div class="nm-panel-head">
                <span class="nm-panel-title">"角色"</span>
                <span class="nm-panel-count">
                    {move || match items.get() {
                        Some(Ok(list)) => format!("{} 项", list.len()),
                        _ => String::new(),
                    }}
                </span>
                <div class="nm-panel-actions">
                    <button
                        type="button"
                        class="nm-btn-apple-secondary"
                        aria-label="识别当前章节中的角色"
                        title="用算法识别当前章节里的角色与别名（无需配置 AI），确认后写入项目"
                        on:click=move |_| {
                            let chapter_id = crate::features::editor::stored_current_chapter_id();
                            let chapter_id = (!chapter_id.trim().is_empty()).then_some(chapter_id);
                            crate::features::detection::request_scan_for_chapter(chapter_id);
                        }
                    >
                        "识别角色"
                    </button>
                    {move || {
                        let count = items
                            .get()
                            .and_then(|result| result.ok())
                            .map(|list| list.len())
                            .unwrap_or(0);
                        if count < 2 {
                            return view! {}.into_any();
                        }
                        view! {
                            <button
                                type="button"
                                class="nm-btn-apple-secondary"
                                title="自动合并名称相似的角色（如「林砚」与「林砚秋」）"
                                disabled=move || busy.get()
                                on:click=move |_| open_similar_modal.run(())
                            >
                                "合并相似角色"
                            </button>
                        }
                        .into_any()
                    }}
                    <button
                        type="button"
                        class="nm-btn-apple-primary"
                        on:click=move |_| open_new.run(())
                    >
                        "＋ 新建"
                    </button>
                </div>
            </div>

            {move || match notice.get() {
                Some(text) => view! { <div class="mx-4 mt-3 yz-char-notice">{text}</div> }.into_any(),
                None => view! {}.into_any(),
            }}

            {move || match error.get() {
                Some(text) => view! {
                    <div class="mx-4 mt-3 yz-char-error" role="alert">{text}</div>
                }
                .into_any(),
                None => view! {}.into_any(),
            }}

            <div class="flex-1 flex overflow-hidden">
                <aside class="yz-char-side flex flex-col">
                    <div class="yz-char-side-head">
                        <input
                            class="nm-input"
                            type="search"
                            placeholder="筛选角色（姓名 / 别名 / 定位 / 标签）"
                            prop:value=move || search.get()
                            on:input=move |ev| search.set(event_target_value(&ev))
                        />
                        <div class="yz-char-filter-row">
                            <select
                                class="nm-input"
                                aria-label="按角色定位筛选"
                                prop:value=move || role_filter.get()
                                on:change=move |ev| role_filter.set(event_target_value(&ev))
                            >
                                {ROLE_FILTERS
                                    .iter()
                                    .map(|(value, label)| {
                                        let value = *value;
                                        view! { <option value=value>{*label}</option> }
                                    })
                                    .collect_view()}
                            </select>
                            <select
                                class="nm-input"
                                aria-label="角色排序"
                                prop:value=move || sort.get().value()
                                on:change=move |ev| {
                                    sort.set(CharSort::from_value(&event_target_value(&ev)))
                                }
                            >
                                <option value="default">"默认"</option>
                                <option value="name">"姓名 A→Z"</option>
                                <option value="updated">"最近更新"</option>
                            </select>
                        </div>
                        {move || {
                            let list = items
                                .get()
                                .and_then(|result| result.ok())
                                .unwrap_or_default();
                            let mut tags: Vec<String> = Vec::new();
                            for character in &list {
                                for tag in &character.tags {
                                    let tag = tag.trim();
                                    if !tag.is_empty()
                                        && !tags.iter().any(|existing| existing == tag)
                                    {
                                        tags.push(tag.to_string());
                                    }
                                }
                            }
                            tags.sort();
                            if tags.is_empty() {
                                return view! {}.into_any();
                            }
                            let active = tag_filter.get();
                            view! {
                                <div class="yz-char-tag-filters">
                                    {tags
                                        .into_iter()
                                        .map(|tag| {
                                            let is_active =
                                                active.as_deref() == Some(tag.as_str());
                                            let tag_for_click = tag.clone();
                                            view! {
                                                <button
                                                    type="button"
                                                    class=if is_active {
                                                        "yz-char-tag-chip is-active"
                                                    } else {
                                                        "yz-char-tag-chip"
                                                    }
                                                    aria-pressed=is_active.to_string()
                                                    on:click=move |_| {
                                                        if tag_filter.get_untracked().as_deref()
                                                            == Some(tag_for_click.as_str())
                                                        {
                                                            tag_filter.set(None);
                                                        } else {
                                                            tag_filter.set(Some(tag_for_click.clone()));
                                                        }
                                                    }
                                                >
                                                    {tag}
                                                </button>
                                            }
                                        })
                                        .collect_view()}
                                </div>
                            }
                            .into_any()
                        }}
                    </div>
                    <div class="yz-char-list flex-1 overflow-y-auto">
                        {move || match items.get() {
                            None => view! { <Spinner/> }.into_any(),
                            Some(Err(err)) => view! {
                                <div class="p-2"><ErrorBanner error=err/></div>
                            }
                            .into_any(),
                            Some(Ok(list)) => {
                                let total = list.len();
                                let query = search.get();
                                let role = role_filter.get();
                                let tag = tag_filter.get();
                                let order = sort.get();
                                let mut filtered: Vec<characters::Character> = list
                                    .into_iter()
                                    .filter(|character| {
                                        character_matches(character, &query)
                                            && role_filter_matches(character, &role)
                                            && tag_filter_matches(character, tag.as_deref())
                                    })
                                    .collect();
                                match order {
                                    CharSort::Default => {}
                                    CharSort::Name => filtered.sort_by(|a, b| {
                                        a.name
                                            .to_lowercase()
                                            .cmp(&b.name.to_lowercase())
                                            .then_with(|| a.name.cmp(&b.name))
                                    }),
                                    CharSort::Updated => {
                                        filtered.sort_by(|a, b| b.updated_at.cmp(&a.updated_at))
                                    }
                                }
                                if filtered.is_empty() {
                                    let (title, hint) = if total == 0 {
                                        ("暂无角色", "点右上角「＋ 新建」添加第一个")
                                    } else {
                                        ("没有符合条件的角色", "换个关键词或调整筛选条件")
                                    };
                                    return view! {
                                        <div class="nm-empty mx-1 my-2">
                                            <div class="nm-empty-title">{title}</div>
                                            <div class="nm-empty-hint">{hint}</div>
                                        </div>
                                    }
                                    .into_any();
                                }
                                view! {
                                    <div class="yz-char-list-rows">
                                        {filtered
                                            .into_iter()
                                            .map(|character| {
                                                let cid = character.id.clone();
                                                let name = character.display_name();
                                                let role_cls =
                                                    characters::role_class(character.role.as_deref());
                                                let role_label =
                                                    characters::role_label(character.role.as_deref());
                                                let avatar = character_avatar(&character, "is-sm");
                                                let meta = if !character.aliases.is_empty() {
                                                    character.aliases.join("、")
                                                } else if !character.tags.is_empty() {
                                                    character.tags.join(" · ")
                                                } else {
                                                    String::new()
                                                };
                                                let is_active =
                                                    selected.get().as_deref() == Some(cid.as_str());
                                                let character_for_click = character.clone();
                                                let id_for_click = cid.clone();
                                                view! {
                                                    <button
                                                        type="button"
                                                        aria-pressed=is_active.to_string()
                                                        class=if is_active {
                                                            "nm-list-row yz-char-row is-active"
                                                        } else {
                                                            "nm-list-row yz-char-row"
                                                        }
                                                        on:click=move |_| {
                                                            selected.set(Some(id_for_click.clone()));
                                                            selected_char.set(Some(
                                                                character_for_click.clone(),
                                                            ));
                                                            draft.set(Some(draft_from(
                                                                &character_for_click,
                                                                false,
                                                            )));
                                                            is_new.set(false);
                                                            show_rel_form.set(false);
                                                            rel_form_error.set(None);
                                                            merge_target.set(String::new());
                                                            show_delete_modal.set(false);
                                                            show_merge_modal.set(false);
                                                            show_similar_modal.set(false);
                                                            confirm_delete_relation.set(None);
                                                            modal_error.set(None);
                                                            error.set(None);
                                                            form_key.update(|n| *n += 1);
                                                        }
                                                    >
                                                        {avatar}
                                                        <span class="yz-char-row-main">
                                                            <span class="yz-char-row-top">
                                                                <span class="yz-char-row-name">
                                                                    {name}
                                                                </span>
                                                                <span class=format!(
                                                                    "yz-role-badge yz-role-{role_cls}"
                                                                )>{role_label}</span>
                                                            </span>
                                                            {if meta.is_empty() {
                                                                view! {}.into_any()
                                                            } else {
                                                                view! {
                                                                    <span class="yz-char-row-meta">
                                                                        {meta}
                                                                    </span>
                                                                }
                                                                .into_any()
                                                            }}
                                                        </span>
                                                    </button>
                                                }
                                            })
                                            .collect_view()}
                                    </div>
                                }
                                .into_any()
                            }
                        }}
                    </div>
                </aside>

                <section class="flex-1 overflow-y-auto">
                    {move || {
                        if is_new.get() {
                            return view! {
                                <div class="yz-char-detail">
                                    <div class="yz-char-header">
                                        <span class="yz-char-avatar is-lg yz-role-none">"新"</span>
                                        <div class="yz-char-title-block">
                                            <h2 class="yz-char-name">"新建角色"</h2>
                                            <div class="yz-char-hint">
                                                "填写字段后点击保存；必填项由后端校验，失败信息会显示在顶部。"
                                            </div>
                                        </div>
                                    </div>
                                    {detail_form()}
                                </div>
                            }
                            .into_any();
                        }
                        if selected_char.get().is_none() {
                            return view! {
                                <div class="h-full flex items-center justify-center px-6">
                                    <div class="text-sm text-muted-foreground">
                                        "选择角色查看详情，或点击右上角新建"
                                    </div>
                                </div>
                            }
                            .into_any();
                        }
                        view! {
                            <div class="yz-char-detail">
                                {detail_header()}
                                {detail_form()}
                                {relations_section()}
                                {timeline_section()}
                                {appearances_section()}
                                {merge_section()}
                            </div>
                        }
                        .into_any()
                    }}
                </section>
            </div>

            // 删除角色确认
            {move || {
                if !show_delete_modal.get() {
                    return view! {}.into_any();
                }
                let Some(current) = selected_char.get() else {
                    return view! {}.into_any();
                };
                let name = current.display_name();
                let relations = current.relation_list().len();
                let states = current.state_list().len();
                let chapters = current.chapter_ids().len();
                let line1 = format!("确定删除「{name}」？");
                let line2 = format!(
                    "该角色的 {relations} 条关系、{states} 条状态与 {chapters} 个出场章节记录将一并删除，其他角色指向它的关系也会被移除。此操作不可撤销。"
                );
                let pid = pid_delete_modal.clone();
                let on_cancel = Callback::new(move |()| {
                    show_delete_modal.set(false);
                    modal_error.set(None);
                });
                let on_confirm = Callback::new(move |()| {
                    if busy.get_untracked() {
                        return;
                    }
                    let Some(current) = selected_char.get_untracked() else {
                        return;
                    };
                    let id = current.id.clone();
                    let name = current.display_name();
                    let pid = pid.clone();
                    busy.set(true);
                    modal_error.set(None);
                    spawn_local(async move {
                        match characters::delete(&pid, &id).await {
                            Ok(_) => {
                                show_delete_modal.set(false);
                                selected.set(None);
                                selected_char.set(None);
                                draft.set(None);
                                is_new.set(false);
                                show_rel_form.set(false);
                                merge_target.set(String::new());
                                set_notice(format!("已删除角色「{name}」"));
                                refresh.update(|n| *n += 1);
                                form_key.update(|n| *n += 1);
                            }
                            Err(err) => {
                                let msg = err.message.trim();
                                modal_error.set(Some(format!(
                                    "删除失败：{}",
                                    if msg.is_empty() { "请重试" } else { msg }
                                )));
                            }
                        }
                        busy.set(false);
                    });
                });
                view! {
                    <CharacterModal
                        dialog_id="yz-char-delete-dialog".to_string()
                        title="删除角色".to_string()
                        confirm_label="删除".to_string()
                        busy_label="删除中…".to_string()
                        busy=busy
                        confirm_disabled=Signal::derive(|| false)
                        destructive=true
                        error=modal_error
                        on_cancel=on_cancel
                        on_confirm=on_confirm
                    >
                        <p class="yz-char-modal-line">{line1}</p>
                        <p class="yz-char-modal-line">{line2}</p>
                    </CharacterModal>
                }
                .into_any()
            }}

            // 删除关系确认（精准按 type 删除）
            {move || {
                let Some(relation) = confirm_delete_relation.get() else {
                    return view! {}.into_any();
                };
                let Some(current) = selected_char.get() else {
                    confirm_delete_relation.set(None);
                    return view! {}.into_any();
                };
                let current_name = current.display_name();
                let current_id = current.id.clone();
                let list = items.get().and_then(|result| result.ok()).unwrap_or_default();
                let target_name = list
                    .iter()
                    .find(|character| character.id == relation.target_id)
                    .map(|character| character.display_name())
                    .unwrap_or_else(|| "未知角色".to_string());
                let rel_type = relation.type_label().to_string();
                let line = format!(
                    "确定删除「{current_name}」与「{target_name}」的「{rel_type}」关系？"
                );
                let pid = pid_rel_modal.clone();
                let target_id = relation.target_id.clone();
                let type_for_api = relation.rel_type.trim().to_string();
                let on_cancel = Callback::new(move |()| {
                    confirm_delete_relation.set(None);
                    modal_error.set(None);
                });
                let on_confirm = Callback::new(move |()| {
                    if busy.get_untracked() {
                        return;
                    }
                    let pid = pid.clone();
                    let cid = current_id.clone();
                    let tid = target_id.clone();
                    let rel_type = type_for_api.clone();
                    busy.set(true);
                    modal_error.set(None);
                    spawn_local(async move {
                        match characters::remove_relation(&pid, &cid, &tid, &rel_type).await {
                            Ok(updated) => {
                                confirm_delete_relation.set(None);
                                selected_char.set(Some(updated));
                                set_notice("已删除关系".to_string());
                                refresh.update(|n| *n += 1);
                            }
                            Err(err) => {
                                let msg = err.message.trim();
                                modal_error.set(Some(format!(
                                    "删除失败：{}",
                                    if msg.is_empty() { "请重试" } else { msg }
                                )));
                            }
                        }
                        busy.set(false);
                    });
                });
                view! {
                    <CharacterModal
                        dialog_id="yz-char-rel-delete-dialog".to_string()
                        title="删除关系".to_string()
                        confirm_label="删除".to_string()
                        busy_label="删除中…".to_string()
                        busy=busy
                        confirm_disabled=Signal::derive(|| false)
                        destructive=true
                        error=modal_error
                        on_cancel=on_cancel
                        on_confirm=on_confirm
                    >
                        <p class="yz-char-modal-line">{line}</p>
                    </CharacterModal>
                }
                .into_any()
            }}

            // 手动合并：选择目标 + 影响预览 + 确认
            {move || {
                if !show_merge_modal.get() {
                    return view! {}.into_any();
                }
                let Some(source) = selected_char.get() else {
                    return view! {}.into_any();
                };
                let list = items.get().and_then(|result| result.ok()).unwrap_or_default();
                let candidates: Vec<characters::Character> = list
                    .into_iter()
                    .filter(|character| character.id != source.id)
                    .collect();
                let source_id = source.id.clone();
                let source_name = source.display_name();
                let candidate_ids: Vec<String> = candidates
                    .iter()
                    .map(|character| character.id.clone())
                    .collect();
                let options = candidates
                    .iter()
                    .map(|character| {
                        let id = character.id.clone();
                        let name = character.display_name();
                        view! { <option value=id>{name}</option> }
                    })
                    .collect_view();
                let candidates_for_body = candidates.clone();
                let source_for_body = source.clone();
                let source_name_for_body = source_name.clone();
                let candidates_for_confirm = candidates.clone();
                let source_for_confirm = source.clone();
                let pid = pid_merge_modal.clone();
                let on_cancel = Callback::new(move |()| {
                    show_merge_modal.set(false);
                    modal_error.set(None);
                });
                let on_confirm = Callback::new(move |()| {
                    if busy.get_untracked() {
                        return;
                    }
                    let target_id = merge_target.get_untracked();
                    if target_id.is_empty() {
                        return;
                    }
                    let target = candidates_for_confirm
                        .iter()
                        .find(|character| character.id == target_id);
                    let target_name = target
                        .map(|character| character.display_name())
                        .unwrap_or_else(|| "未知角色".to_string());
                    let source_first = target
                        .map(|target| {
                            characters::merge_primary_is_first(&source_for_confirm, target)
                        })
                        .unwrap_or(true);
                    let (primary_name, secondary_name) = if source_first {
                        (source_name.clone(), target_name)
                    } else {
                        (target_name, source_name.clone())
                    };
                    let pid = pid.clone();
                    let source_id = source_id.clone();
                    busy.set(true);
                    modal_error.set(None);
                    spawn_local(async move {
                        match characters::merge_into(&pid, &source_id, &target_id, true).await {
                            Ok(result) => {
                                show_merge_modal.set(false);
                                merge_target.set(String::new());
                                let primary_id = if result.primary_id.is_empty() {
                                    target_id.clone()
                                } else {
                                    result.primary_id.clone()
                                };
                                selected.set(Some(primary_id));
                                if let Some(character) = result.character {
                                    let next_draft = draft_from(&character, false);
                                    selected_char.set(Some(character));
                                    draft.set(Some(next_draft));
                                } else {
                                    selected_char.set(None);
                                }
                                is_new.set(false);
                                set_notice(format!("已合并「{secondary_name}」到「{primary_name}」"));
                                refresh.update(|n| *n += 1);
                                form_key.update(|n| *n += 1);
                            }
                            Err(err) => {
                                let msg = err.message.trim();
                                modal_error.set(Some(format!(
                                    "合并失败：{}",
                                    if msg.is_empty() { "请重试" } else { msg }
                                )));
                            }
                        }
                        busy.set(false);
                    });
                });
                view! {
                    <CharacterModal
                        dialog_id="yz-char-merge-dialog".to_string()
                        title="合并角色".to_string()
                        confirm_label="确认合并".to_string()
                        busy_label="合并中…".to_string()
                        busy=busy
                        confirm_disabled=Signal::derive(move || {
                            let target = merge_target.get();
                            target.is_empty() || !candidate_ids.contains(&target)
                        })
                        destructive=false
                        error=modal_error
                        on_cancel=on_cancel
                        on_confirm=on_confirm
                    >
                        <label class="yz-char-field">
                            <span class="yz-char-field-label">"目标角色"</span>
                            <select
                                class="nm-input"
                                prop:value=merge_target.get_untracked()
                                on:change=move |ev| {
                                    modal_error.set(None);
                                    merge_target.set(event_target_value(&ev));
                                }
                            >
                                <option value="">"选择要合并到的角色"</option>
                                {options}
                            </select>
                        </label>
                        {move || {
                            let target_id = merge_target.get();
                            let Some(target) = candidates_for_body
                                .iter()
                                .find(|character| character.id == target_id)
                            else {
                                return view! {
                                    <p class="yz-char-modal-line">
                                        "选择要合并到的角色，确认前会展示影响。"
                                    </p>
                                }
                                .into_any();
                            };
                            let source_name_text = source_name_for_body.clone();
                            let target_name_text = target.display_name();
                            let source_first =
                                characters::merge_primary_is_first(&source_for_body, target);
                            let secondary = if source_first { target } else { &source_for_body };
                            let rel_count = secondary.relation_list().len();
                            let state_count = secondary.state_list().len();
                            let chapter_count = secondary.chapter_ids().len();
                            let (line1, line2, line3) = if source_first {
                                (
                                    format!(
                                        "将把「{target_name_text}」合并到「{source_name_text}」（保留名字更长的一方作为主角色）。"
                                    ),
                                    format!(
                                        "合并后：{rel_count} 条关系、{state_count} 条状态、{chapter_count} 个出场章节并入「{source_name_text}」；其他角色指向「{target_name_text}」的关系会改为指向「{source_name_text}」。"
                                    ),
                                    format!(
                                        "「{target_name_text}」将从角色列表移除，此操作不可撤销。"
                                    ),
                                )
                            } else {
                                (
                                    format!(
                                        "将把「{source_name_text}」合并到「{target_name_text}」。"
                                    ),
                                    format!(
                                        "合并后：{rel_count} 条关系、{state_count} 条状态、{chapter_count} 个出场章节并入目标角色；其他角色指向「{source_name_text}」的关系会改为指向「{target_name_text}」。"
                                    ),
                                    format!(
                                        "「{source_name_text}」将从角色列表移除，此操作不可撤销。"
                                    ),
                                )
                            };
                            view! {
                                <div class="yz-char-modal-lines">
                                    <p class="yz-char-modal-line">{line1}</p>
                                    <p class="yz-char-modal-line">{line2}</p>
                                    <p class="yz-char-modal-line yz-char-modal-warn">{line3}</p>
                                </div>
                            }
                            .into_any()
                        }}
                    </CharacterModal>
                }
                .into_any()
            }}

            // 自动合并相似角色：本地预览分组 + 确认
            {move || {
                if !show_similar_modal.get() {
                    return view! {}.into_any();
                }
                let list = items.get().and_then(|result| result.ok()).unwrap_or_default();
                let groups = characters::similar_merge_groups(&list);
                let has_groups = !groups.is_empty();
                let group_rows = groups
                    .iter()
                    .map(|group| {
                        let primary_name = list
                            .iter()
                            .find(|character| character.id == group.primary_id)
                            .map(|character| character.display_name())
                            .unwrap_or_else(|| "未知角色".to_string());
                        let members = group
                            .member_ids
                            .iter()
                            .filter_map(|id| {
                                list.iter().find(|character| &character.id == id)
                            })
                            .map(|member| {
                                let name = member.display_name();
                                let rel = member.relation_list().len();
                                let states = member.state_list().len();
                                let chapters = member.chapter_ids().len();
                                view! {
                                    <div class="yz-char-merge-member">
                                        <span class="yz-char-merge-arrow">"←"</span>
                                        <span class="yz-char-merge-name">{name}</span>
                                        <span class="yz-char-merge-meta">
                                            {format!("{rel} 条关系 · {states} 条状态 · {chapters} 个出场章节")}
                                        </span>
                                    </div>
                                }
                            })
                            .collect_view();
                        view! {
                            <div class="yz-char-merge-group">
                                <div class="yz-char-merge-group-head">
                                    <span class="yz-char-merge-tag">"主角色"</span>
                                    <span class="yz-char-merge-name">{primary_name}</span>
                                </div>
                                {members}
                            </div>
                        }
                    })
                    .collect_view();
                let pid = pid_similar_modal.clone();
                let on_cancel = Callback::new(move |()| {
                    show_similar_modal.set(false);
                    modal_error.set(None);
                });
                let on_confirm = Callback::new(move |()| {
                    if busy.get_untracked() {
                        return;
                    }
                    let pid = pid.clone();
                    busy.set(true);
                    modal_error.set(None);
                    spawn_local(async move {
                        match characters::merge_similar(&pid).await {
                            Ok(result) => {
                                show_similar_modal.set(false);
                                selected.set(None);
                                selected_char.set(None);
                                draft.set(None);
                                is_new.set(false);
                                show_rel_form.set(false);
                                merge_target.set(String::new());
                                set_notice(format!(
                                    "已合并 {} 组相似角色",
                                    result.merge_count
                                ));
                                refresh.update(|n| *n += 1);
                                form_key.update(|n| *n += 1);
                            }
                            Err(err) => {
                                let msg = err.message.trim();
                                modal_error.set(Some(format!(
                                    "合并失败：{}",
                                    if msg.is_empty() { "请重试" } else { msg }
                                )));
                            }
                        }
                        busy.set(false);
                    });
                });
                view! {
                    <CharacterModal
                        dialog_id="yz-char-similar-dialog".to_string()
                        title="合并相似角色".to_string()
                        confirm_label="确认合并".to_string()
                        busy_label="合并中…".to_string()
                        busy=busy
                        confirm_disabled=Signal::derive(move || !has_groups)
                        destructive=false
                        error=modal_error
                        on_cancel=on_cancel
                        on_confirm=on_confirm
                    >
                        {if has_groups {
                            view! {
                                <div class="yz-char-modal-lines">
                                    <p class="yz-char-modal-line">
                                        "预计合并以下角色（名称或别名相似；保留名字更长的一方作为主角色，实际结果以服务端合并为准）："
                                    </p>
                                </div>
                                <div class="yz-char-merge-groups">{group_rows}</div>
                                <p class="yz-char-modal-line yz-char-modal-warn">
                                    "被合并角色将从列表移除，其他角色指向它们的关系会改为指向主角色。此操作不可撤销。"
                                </p>
                            }
                            .into_any()
                        } else {
                            view! {
                                <p class="yz-char-modal-line">"没有检测到名称相似的角色。"</p>
                            }
                            .into_any()
                        }}
                    </CharacterModal>
                }
                .into_any()
            }}
        </div>
    }
}

/// 实体面板入口：角色走专用 `CharacterPanel`，其余六类继续复用通用面板。
#[component]
pub fn EntitiesPanel(project_id: String, kind: EntityKind) -> impl IntoView {
    if kind == EntityKind::Characters {
        view! { <CharacterPanel project_id=project_id/> }.into_any()
    } else {
        view! { <GenericEntitiesPanel project_id=project_id kind=kind/> }.into_any()
    }
}

impl EntitiesPanelProps {
    /// 便捷构造：`EntitiesPanelProps::new(project_id, EntityKind::Characters)`。
    pub fn new(project_id: impl Into<String>, kind: EntityKind) -> Self {
        Self { project_id: project_id.into(), kind }
    }
}

/// 每个实体一个薄封装，便于路由直接挂载。
#[component]
pub fn CharactersPanel(project_id: String) -> impl IntoView {
    view! { <CharacterPanel project_id=project_id/> }
}

#[component]
pub fn LocationsPanel(project_id: String) -> impl IntoView {
    view! { <EntitiesPanel project_id=project_id kind=EntityKind::Locations/> }
}

#[component]
pub fn ItemsPanel(project_id: String) -> impl IntoView {
    view! { <EntitiesPanel project_id=project_id kind=EntityKind::Items/> }
}

#[component]
pub fn EventsPanel(project_id: String) -> impl IntoView {
    view! { <EntitiesPanel project_id=project_id kind=EntityKind::Events/> }
}

#[component]
pub fn ForeshadowsPanel(project_id: String) -> impl IntoView {
    view! { <EntitiesPanel project_id=project_id kind=EntityKind::Foreshadows/> }
}

#[component]
pub fn EarmarksPanel(project_id: String) -> impl IntoView {
    view! { <EntitiesPanel project_id=project_id kind=EntityKind::Earmarks/> }
}

#[component]
pub fn AnnotationsPanel(project_id: String) -> impl IntoView {
    view! { <EntitiesPanel project_id=project_id kind=EntityKind::Annotations/> }
}
