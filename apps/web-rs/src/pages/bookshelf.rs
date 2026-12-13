//! 书架页入口（对应 `apps/web/src/pages/BookshelfPage.tsx`）。
//!
//! 页面实现位于 `features/projects`：列表、搜索、排序、封面、增删改与状态处理。

use leptos::prelude::*;

use crate::features::projects::ProjectsPage;

#[component]
pub fn Bookshelf() -> impl IntoView {
    view! { <ProjectsPage/> }
}
