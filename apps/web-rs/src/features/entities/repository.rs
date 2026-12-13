//! 实体种类的统一分发层。
//!
//! `panel.rs` 只跟 `EntityKind` 打交道；这里按种类调用各自的 API 模块。

use std::rc::Rc;

use serde_json::Value;

use super::model::{EntityHandle, EntityKind};
use super::{annotations, characters, earmarks, events, foreshadows, items, locations};
use crate::services::ApiError;

/// 加载项目下的实体列表。
pub async fn list(kind: EntityKind, project_id: &str) -> Result<Vec<EntityHandle>, ApiError> {
    Ok(match kind {
        EntityKind::Characters => characters::list(project_id)
            .await?
            .into_iter()
            .map(|model| Rc::new(model) as EntityHandle)
            .collect(),
        EntityKind::Locations => locations::list(project_id)
            .await?
            .into_iter()
            .map(|model| Rc::new(model) as EntityHandle)
            .collect(),
        EntityKind::Items => items::list(project_id)
            .await?
            .into_iter()
            .map(|model| Rc::new(model) as EntityHandle)
            .collect(),
        EntityKind::Events => events::list(project_id)
            .await?
            .into_iter()
            .map(|model| Rc::new(model) as EntityHandle)
            .collect(),
        EntityKind::Foreshadows => foreshadows::list(project_id)
            .await?
            .into_iter()
            .map(|model| Rc::new(model) as EntityHandle)
            .collect(),
        EntityKind::Earmarks => earmarks::list(project_id)
            .await?
            .into_iter()
            .map(|model| Rc::new(model) as EntityHandle)
            .collect(),
        EntityKind::Annotations => annotations::list(project_id)
            .await?
            .into_iter()
            .map(|model| Rc::new(model) as EntityHandle)
            .collect(),
    })
}

pub async fn create(
    kind: EntityKind,
    project_id: &str,
    body: &Value,
) -> Result<Value, ApiError> {
    match kind {
        EntityKind::Characters => characters::create(project_id, body).await,
        EntityKind::Locations => locations::create(project_id, body).await,
        EntityKind::Items => items::create(project_id, body).await,
        EntityKind::Events => events::create(project_id, body).await,
        EntityKind::Foreshadows => foreshadows::create(project_id, body).await,
        EntityKind::Earmarks => earmarks::create(project_id, body).await,
        EntityKind::Annotations => annotations::create(project_id, body).await,
    }
}

pub async fn update(
    kind: EntityKind,
    project_id: &str,
    id: &str,
    body: &Value,
) -> Result<Value, ApiError> {
    match kind {
        EntityKind::Characters => characters::update(project_id, id, body).await,
        EntityKind::Locations => locations::update(project_id, id, body).await,
        EntityKind::Items => items::update(project_id, id, body).await,
        EntityKind::Events => events::update(project_id, id, body).await,
        EntityKind::Foreshadows => foreshadows::update(project_id, id, body).await,
        EntityKind::Earmarks => earmarks::update(project_id, id, body).await,
        EntityKind::Annotations => annotations::update(project_id, id, body).await,
    }
}

pub async fn delete(
    kind: EntityKind,
    project_id: &str,
    id: &str,
) -> Result<Value, ApiError> {
    match kind {
        EntityKind::Characters => characters::delete(project_id, id).await,
        EntityKind::Locations => locations::delete(project_id, id).await,
        EntityKind::Items => items::delete(project_id, id).await,
        EntityKind::Events => events::delete(project_id, id).await,
        EntityKind::Foreshadows => foreshadows::delete(project_id, id).await,
        EntityKind::Earmarks => earmarks::delete(project_id, id).await,
        EntityKind::Annotations => annotations::delete(project_id, id).await,
    }
}

/// 新建实体时使用的空白草稿。
pub fn blank(kind: EntityKind, project_id: &str) -> EntityHandle {
    match kind {
        EntityKind::Characters => Rc::new(characters::Character {
            project_id: project_id.to_string(),
            name: "新角色".to_string(),
            ..Default::default()
        }),
        EntityKind::Locations => Rc::new(locations::Location {
            project_id: project_id.to_string(),
            name: "新地点".to_string(),
            ..Default::default()
        }),
        EntityKind::Items => Rc::new(items::Item {
            project_id: project_id.to_string(),
            name: "新物品".to_string(),
            item_type: Some("other".to_string()),
            ..Default::default()
        }),
        EntityKind::Events => Rc::new(events::StoryEvent {
            project_id: project_id.to_string(),
            title: "新事件".to_string(),
            chapter: 1,
            ..Default::default()
        }),
        EntityKind::Foreshadows => Rc::new(foreshadows::Foreshadow {
            project_id: project_id.to_string(),
            description: String::new(),
            foreshadow_type: "identity".to_string(),
            status: "planted".to_string(),
            seed_chapter: 1,
            ..Default::default()
        }),
        EntityKind::Earmarks => Rc::new(earmarks::Earmark {
            project_id: project_id.to_string(),
            earmark_type: "foreshadow_seed".to_string(),
            ..Default::default()
        }),
        EntityKind::Annotations => Rc::new(annotations::Annotation {
            project_id: project_id.to_string(),
            annotation_type: "custom".to_string(),
            ..Default::default()
        }),
    }
}
