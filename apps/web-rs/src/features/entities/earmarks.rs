//! 书角标记（earmarks）模型与接口。
//!
//! 对应后端 `domain/src/earmarks.rs`：列表 / 创建 / 更新（PUT upsert）/ 删除。

use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::fields::{
    body, detail_from_fields, finish, list_field, non_empty, opt_number, opt_text, put_list,
    put_opt_f64, put_opt_string, put_opt_text, put_text, select, split_list, text, textarea,
};
use super::model::{EntityHandle, EntityKind, EntityModel, FieldDef};
use crate::services::{api_delete, api_get, api_post, api_put, set_current_project_id, ApiError};

pub(crate) const TYPE_OPTIONS: &[(&str, &str)] = &[
    ("foreshadow_seed", "伏笔播种"),
    ("foreshadow_payoff", "伏笔回收"),
    ("possibility", "可能性"),
];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Earmark {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub chapter_id: String,
    #[serde(rename = "type", default)]
    pub earmark_type: String,
    #[serde(default)]
    pub foreshadow_id: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub probability: Option<f64>,
    #[serde(default)]
    pub related_characters: Vec<String>,
    #[serde(default)]
    pub related_items: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

pub async fn list(project_id: &str) -> Result<Vec<Earmark>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_get(&EntityKind::Earmarks.list_path(project_id)).await
}

pub async fn create(project_id: &str, body: &Value) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_post(EntityKind::Earmarks.create_path(), body).await
}

pub async fn update(project_id: &str, id: &str, body: &Value) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_put(&EntityKind::Earmarks.item_path(id), body).await
}

pub async fn delete(project_id: &str, id: &str) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_delete(&EntityKind::Earmarks.item_path(id)).await
}

impl Earmark {
    fn base_body(&self) -> Map<String, Value> {
        let mut map = body();
        put_text(&mut map, "chapterId", &self.chapter_id);
        put_opt_string(&mut map, "type", Some(self.earmark_type.as_str()));
        put_opt_text(&mut map, "foreshadowId", &self.foreshadow_id);
        put_opt_text(&mut map, "description", &self.description);
        put_opt_text(&mut map, "outcome", &self.outcome);
        put_opt_f64(&mut map, "probability", self.probability);
        put_list(&mut map, "relatedCharacters", &self.related_characters);
        put_list(&mut map, "relatedItems", &self.related_items);
        put_list(&mut map, "tags", &self.tags);
        map
    }
}

impl EntityModel for Earmark {
    fn kind(&self) -> EntityKind {
        EntityKind::Earmarks
    }

    fn id(&self) -> &str {
        &self.id
    }

    fn project_id(&self) -> &str {
        &self.project_id
    }

    fn display_name(&self) -> String {
        self.description
            .clone()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| {
                TYPE_OPTIONS
                    .iter()
                    .find(|(value, _)| *value == self.earmark_type)
                    .map(|(_, label)| label.to_string())
                    .unwrap_or_else(|| "书角标记".to_string())
            })
    }

    fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        format!(
            "{} {} {} {}",
            self.description.clone().unwrap_or_default(),
            self.outcome.clone().unwrap_or_default(),
            self.chapter_id,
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
            text("chapterId", "章节 ID", &self.chapter_id),
            select(
                "type",
                "标记类型",
                Some(self.earmark_type.as_str()),
                TYPE_OPTIONS,
            ),
            opt_text("foreshadowId", "关联伏笔", &self.foreshadow_id),
            textarea(
                "description",
                "备注说明",
                self.description.clone().unwrap_or_default(),
            ),
            textarea(
                "outcome",
                "预期结局",
                self.outcome.clone().unwrap_or_default(),
            ),
            opt_number("probability", "发生可能性（0-100）", &self.probability),
            list_field("relatedCharacters", "相关角色 ID", &self.related_characters),
            list_field("relatedItems", "相关物品 ID", &self.related_items),
            list_field("tags", "标签", &self.tags),
        ]
    }

    fn with_fields(&self, fields: &[FieldDef]) -> EntityHandle {
        let mut next = self.clone();
        for field in fields {
            match field.key {
                "chapterId" => next.chapter_id = field.value.clone(),
                "type" => {
                    if let Some(value) = non_empty(&field.value) {
                        next.earmark_type = value;
                    }
                }
                "foreshadowId" => next.foreshadow_id = Some(field.value.clone()),
                "description" => next.description = Some(field.value.clone()),
                "outcome" => next.outcome = Some(field.value.clone()),
                "probability" => next.probability = field.value.trim().parse::<f64>().ok(),
                "relatedCharacters" => next.related_characters = split_list(&field.value),
                "relatedItems" => next.related_items = split_list(&field.value),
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
