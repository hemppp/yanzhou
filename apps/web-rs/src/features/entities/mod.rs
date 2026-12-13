//! 资料实体功能域（React `knowledge/*` + `foreshadow/*` 面板的 Rust 移植）。
//!
//! 七类实体各自一个 model + api 模块，共用一个列表 / 详情面板：
//! - 角色（含相似角色自动合并、手动合并）
//! - 地点（含自动分配坐标）
//! - 物品、事件、伏笔、书角标记、标注
//!
//! 路由接线示例：
//! ```ignore
//! use crate::features::entities::{CharactersPanel, EntitiesPanel, EntityKind};
//! view! {
//!     <CharactersPanel project_id=project_id.clone()/>
//!     // 或按需指定实体：
//!     <EntitiesPanel project_id=project_id.clone() kind=EntityKind::Locations/>
//! }
//! ```

pub mod annotations;
pub mod characters;
pub mod earmarks;
pub mod events;
pub mod fields;
pub mod foreshadows;
pub mod items;
pub mod locations;
pub mod model;
pub mod panel;
pub mod repository;

#[allow(unused_imports)]
pub use model::{EntityHandle, EntityKind, EntityModel, FieldDef, FieldKind};
#[allow(unused_imports)]
pub use panel::{
    AnnotationsPanel, CharactersPanel, EarmarksPanel, EntitiesPanel, EntitiesPanelProps,
    EventsPanel, ForeshadowsPanel, ItemsPanel, LocationsPanel,
};
