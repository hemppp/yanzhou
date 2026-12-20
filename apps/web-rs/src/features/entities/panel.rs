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
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

use super::model::{EntityHandle, EntityKind, EntityModel, FieldDef, FieldKind};
use super::{characters, locations, repository};
use crate::components::{ErrorBanner, Spinner};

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
pub fn EntitiesPanel(project_id: String, kind: EntityKind) -> impl IntoView {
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

    let form_content = {
        let project_id = project_id.clone();
        move || {
            let _ = form_key.get();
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

            let pid_for_save = project_id.clone();
            let pid_for_delete = project_id.clone();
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
                let Some(id) = current_id_for_delete.clone() else {
                    selected.set(None);
                    draft.set(None);
                    selected_model.set(None);
                    form_key.update(|n| *n += 1);
                    return;
                };
                if busy.get_untracked() {
                    return;
                }
                let confirmed = web_sys::window()
                    .and_then(|window| window.confirm_with_message("确定删除？此操作不可撤销。").ok())
                    .unwrap_or(true);
                if !confirmed {
                    return;
                }
                busy.set(true);
                error.set(None);
                notice.set(None);
                let project_id = pid_for_delete.clone();
                spawn_local(async move {
                    match repository::delete(kind, &project_id, &id).await {
                        Ok(_) => {
                            selected.set(None);
                            draft.set(None);
                            selected_model.set(None);
                            notice.set(Some("已删除".to_string()));
                            refresh.update(|n| *n += 1);
                            form_key.update(|n| *n += 1);
                        }
                        Err(err) => error.set(Some(err.to_string())),
                    }
                    busy.set(false);
                });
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
        </div>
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
    view! { <EntitiesPanel project_id=project_id kind=EntityKind::Characters/> }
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
