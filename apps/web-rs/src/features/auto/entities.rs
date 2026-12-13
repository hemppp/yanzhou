//! 实体总览面板（对应 React `entities/EntityOverviewPanel.tsx`）。
//!
//! 设计取向与 React 版一致：AI 工作台里只做**速览**，编辑仍在手写台的实体面板完成。
//! 因此这里不重写一套 CRUD，而是：
//! - 顶部汇总角色 / 地点 / 物品三类实体条数；
//! - 下方按页签直接复用 `crate::features::entities::EntitiesPanel`
//!   （列表 / 详情 / 编辑全部沿用既有实现，避免出现第二套表单）。

use leptos::prelude::*;

use crate::components::Spinner;
use crate::features::entities::{EntitiesPanel, EntityKind};

use super::api::fetch_entity_count;
use super::ui::{error_view, fmt_num, PanelHeader};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Characters,
    Locations,
    Items,
}

impl Tab {
    fn label(self) -> &'static str {
        match self {
            Tab::Characters => "角色",
            Tab::Locations => "地点",
            Tab::Items => "物品",
        }
    }

    fn path(self) -> &'static str {
        match self {
            Tab::Characters => "characters",
            Tab::Locations => "locations",
            Tab::Items => "items",
        }
    }
}

#[component]
pub fn EntityOverviewPanel(project_id: String) -> impl IntoView {
    let pid = StoredValue::new(project_id.clone());
    let tick = RwSignal::new(0u32);
    let tab = RwSignal::new(Tab::Characters);

    // 三类计数一次取齐；单类失败不阻塞其它类（返回 None）。
    let counts = LocalResource::new(move || {
        let _ = tick.get();
        let pid = pid.get_value();
        async move {
            let characters = fetch_entity_count(&pid, Tab::Characters.path()).await;
            let locations = fetch_entity_count(&pid, Tab::Locations.path()).await;
            let items = fetch_entity_count(&pid, Tab::Items.path()).await;
            // 三类全失败才算错误；部分失败按 0 展示。
            if characters.is_err() && locations.is_err() && items.is_err() {
                let err = characters.err().unwrap();
                return Err(err);
            }
            Ok::<_, crate::services::ApiError>((
                characters.ok(),
                locations.ok(),
                items.ok(),
            ))
        }
    });

    let loading = Signal::derive(move || counts.get().is_none());

    view! {
        <div class="flex h-full min-h-0 flex-col bg-background text-foreground">
            <PanelHeader
                title="实体与设定"
                hint="AI 写作时的速览：角色 / 地点 / 物品（编辑在手写台的实体面板完成）"
                loading=loading
                tick=tick
            />

            {move || match counts.get() {
                None => view! { <div class="p-4"><Spinner/></div> }.into_any(),
                Some(Err(err)) => view! { <div class="p-4">{error_view(err)}</div> }.into_any(),
                Some(Ok((characters, locations, items))) => view! {
                    <div class="flex shrink-0 items-center gap-1 border-b border-border/60 px-4 py-2">
                        {[Tab::Characters, Tab::Locations, Tab::Items]
                            .into_iter()
                            .map(|item| {
                                let count = match item {
                                    Tab::Characters => characters,
                                    Tab::Locations => locations,
                                    Tab::Items => items,
                                };
                                let label = match count {
                                    Some(n) => format!("{} {}", item.label(), fmt_num(n as i64)),
                                    None => item.label().to_string(),
                                };
                                view! {
                                    <button
                                        type="button"
                                        class=move || {
                                            if tab.get() == item {
                                                "rounded-full bg-secondary px-2.5 py-1 text-[12px] font-medium"
                                            } else {
                                                "rounded-full px-2.5 py-1 text-[12px] text-muted-foreground hover:bg-muted"
                                            }
                                        }
                                        on:click=move |_| tab.set(item)
                                    >
                                        {label}
                                    </button>
                                }
                            })
                            .collect_view()}
                    </div>
                    <div class="min-h-0 flex-1">
                        {move || {
                            let pid = pid.get_value();
                            // 页签切换时重新构造组件（Leptos 每次响应式重跑都会重建组件与信号），
                            // 因此不会沿用上一类实体的选中态。
                            match tab.get() {
                                Tab::Characters => view! {
                                    <EntitiesPanel project_id=pid kind=EntityKind::Characters/>
                                }.into_any(),
                                Tab::Locations => view! {
                                    <EntitiesPanel project_id=pid kind=EntityKind::Locations/>
                                }.into_any(),
                                Tab::Items => view! {
                                    <EntitiesPanel project_id=pid kind=EntityKind::Items/>
                                }.into_any(),
                            }
                        }}
                    </div>
                }.into_any(),
            }}
        </div>
    }
}
