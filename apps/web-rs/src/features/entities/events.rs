//! 事件（story_events）模型与接口。
//!
//! 对应后端 `domain/src/events.rs`：列表 / 创建 / 更新（PUT upsert）/ 删除。

use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::fields::{
    body, detail_from_fields, finish, list_field, number, put_i64, put_list, put_opt_text,
    put_text, split_list, text, textarea,
};
use super::model::{EntityHandle, EntityKind, EntityModel, FieldDef};
use crate::services::{api_delete, api_get, api_post, api_put, set_current_project_id, ApiError};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoryEvent {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub chapter: i64,
    #[serde(default)]
    pub participants: Vec<String>,
    #[serde(default)]
    pub related_items: Vec<String>,
    #[serde(default)]
    pub related_locations: Vec<String>,
    #[serde(default)]
    pub consequences: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

pub async fn list(project_id: &str) -> Result<Vec<StoryEvent>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_get(&EntityKind::Events.list_path(project_id)).await
}

pub async fn create(project_id: &str, body: &Value) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_post(EntityKind::Events.create_path(), body).await
}

pub async fn update(project_id: &str, id: &str, body: &Value) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_put(&EntityKind::Events.item_path(id), body).await
}

pub async fn delete(project_id: &str, id: &str) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_delete(&EntityKind::Events.item_path(id)).await
}

impl StoryEvent {
    fn base_body(&self) -> Map<String, Value> {
        let mut map = body();
        put_text(&mut map, "title", &self.title);
        put_opt_text(&mut map, "description", &self.description);
        put_i64(&mut map, "chapter", self.chapter);
        put_list(&mut map, "participants", &self.participants);
        put_list(&mut map, "relatedItems", &self.related_items);
        put_list(&mut map, "relatedLocations", &self.related_locations);
        put_list(&mut map, "consequences", &self.consequences);
        put_list(&mut map, "tags", &self.tags);
        map
    }
}

impl EntityModel for StoryEvent {
    fn kind(&self) -> EntityKind {
        EntityKind::Events
    }

    fn id(&self) -> &str {
        &self.id
    }

    fn project_id(&self) -> &str {
        &self.project_id
    }

    fn display_name(&self) -> String {
        if self.title.trim().is_empty() {
            "未命名事件".to_string()
        } else {
            self.title.clone()
        }
    }

    fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        format!(
            "{} {} {} {}",
            self.title,
            self.description.clone().unwrap_or_default(),
            self.consequences.join(" "),
            self.tags.join(" ")
        )
        .to_lowercase()
        .contains(&query)
    }

    fn detail_rows(&self) -> Vec<(String, String)> {
        detail_from_fields(&self.fields())
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            text("title", "标题", &self.title),
            number("chapter", "章节", self.chapter),
            textarea(
                "description",
                "描述",
                self.description.clone().unwrap_or_default(),
            ),
            list_field("participants", "参与角色 ID", &self.participants),
            list_field("relatedItems", "关联物品 ID", &self.related_items),
            list_field("relatedLocations", "关联地点 ID", &self.related_locations),
            list_field("consequences", "导致的变化", &self.consequences),
            list_field("tags", "标签", &self.tags),
        ]
    }

    fn with_fields(&self, fields: &[FieldDef]) -> EntityHandle {
        let mut next = self.clone();
        for field in fields {
            match field.key {
                "title" => next.title = field.value.clone(),
                "chapter" => {
                    if let Ok(chapter) = field.value.trim().parse::<i64>() {
                        next.chapter = chapter;
                    }
                }
                "description" => next.description = Some(field.value.clone()),
                "participants" => next.participants = split_list(&field.value),
                "relatedItems" => next.related_items = split_list(&field.value),
                "relatedLocations" => next.related_locations = split_list(&field.value),
                "consequences" => next.consequences = split_list(&field.value),
                "tags" => next.tags = split_list(&field.value),
                _ => {}
            }
        }
        Rc::new(next)
    }

    fn create_body(&self, project_id: &str) -> Value {
        let mut map = self.base_body();
        map.insert("projectId".to_string(), json!(project_id));
        finish(map)
    }

    fn update_body(&self) -> Value {
        finish(self.base_body())
    }
}
