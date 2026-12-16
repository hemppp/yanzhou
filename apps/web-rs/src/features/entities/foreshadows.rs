//! 伏笔模型与接口。
//!
//! 对应后端 `domain/src/foreshadows.rs`：列表 / 活跃 / 逾期 / 创建 / 更新 / 删除。
//! 面板目前用列表接口；活跃、逾期接口保留给后续接线。

use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::fields::{
    body, detail_from_fields, finish, list_field, non_empty, number, opt_number, put_i64,
    put_list, put_opt_i64, put_opt_string, put_opt_text, put_text, put_value_list, select,
    split_list, textarea,
};
use super::model::{EntityHandle, EntityKind, EntityModel, FieldDef};
use crate::services::{api_delete, api_get, api_post, api_put, set_current_project_id, ApiError};

pub(crate) const TYPE_OPTIONS: &[(&str, &str)] = &[
    ("identity", "身份"),
    ("motivation", "动机"),
    ("relation", "关系"),
    ("trauma", "创伤"),
    ("turning", "转折"),
    ("fate", "命运"),
];

const STATUS_OPTIONS: &[(&str, &str)] = &[
    ("planted", "已播种"),
    ("hinted", "已暗示"),
    ("payed_off", "已回收"),
    ("abandoned", "已废弃"),
];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Foreshadow {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub description: String,
    #[serde(rename = "type", default)]
    pub foreshadow_type: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub seed_chapter: i64,
    #[serde(default)]
    pub seed_text: Option<String>,
    #[serde(default)]
    pub seed_annotation_id: Option<String>,
    #[serde(default)]
    pub hints: Vec<Value>,
    #[serde(default)]
    pub payoff_chapter: Option<i64>,
    #[serde(default)]
    pub payoff_text: Option<String>,
    #[serde(default)]
    pub payoff_annotation_id: Option<String>,
    #[serde(default)]
    pub related_characters: Vec<String>,
    #[serde(default)]
    pub related_items: Vec<String>,
    #[serde(default)]
    pub related_events: Vec<String>,
    #[serde(default)]
    pub earmarks: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

pub async fn list(project_id: &str) -> Result<Vec<Foreshadow>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_get(&EntityKind::Foreshadows.list_path(project_id)).await
}

pub async fn list_active(project_id: &str) -> Result<Vec<Foreshadow>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_get(&format!("/foreshadows/projects/{project_id}/active")).await
}

pub async fn list_overdue(project_id: &str) -> Result<Vec<Foreshadow>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_get(&format!("/foreshadows/projects/{project_id}/overdue")).await
}

pub async fn create(project_id: &str, body: &Value) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_post(EntityKind::Foreshadows.create_path(), body).await
}

pub async fn update(project_id: &str, id: &str, body: &Value) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_put(&EntityKind::Foreshadows.item_path(id), body).await
}

pub async fn delete(project_id: &str, id: &str) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_delete(&EntityKind::Foreshadows.item_path(id)).await
}

impl Foreshadow {
    fn base_body(&self) -> Map<String, Value> {
        let mut map = body();
        put_text(&mut map, "description", &self.description);
        put_opt_string(&mut map, "type", Some(self.foreshadow_type.as_str()));
        put_opt_string(&mut map, "status", Some(self.status.as_str()));
        put_i64(&mut map, "seedChapter", self.seed_chapter);
        put_opt_text(&mut map, "seedText", &self.seed_text);
        put_opt_text(&mut map, "seedAnnotationId", &self.seed_annotation_id);
        put_value_list(&mut map, "hints", &self.hints);
        put_opt_i64(&mut map, "payoffChapter", self.payoff_chapter);
        put_opt_text(&mut map, "payoffText", &self.payoff_text);
        put_opt_text(
            &mut map,
            "payoffAnnotationId",
            &self.payoff_annotation_id,
        );
        put_list(&mut map, "relatedCharacters", &self.related_characters);
        put_list(&mut map, "relatedItems", &self.related_items);
        put_list(&mut map, "relatedEvents", &self.related_events);
        put_list(&mut map, "earmarks", &self.earmarks);
        put_list(&mut map, "tags", &self.tags);
        map
    }
}

impl EntityModel for Foreshadow {
    fn kind(&self) -> EntityKind {
        EntityKind::Foreshadows
    }

    fn id(&self) -> &str {
        &self.id
    }

    fn project_id(&self) -> &str {
        &self.project_id
    }

    fn display_name(&self) -> String {
        if self.description.trim().is_empty() {
            "未命名伏笔".to_string()
        } else {
            self.description.clone()
        }
    }

    fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        format!(
            "{} {} {} {}",
            self.description,
            self.seed_text.clone().unwrap_or_default(),
            self.payoff_text.clone().unwrap_or_default(),
            self.tags.join(" ")
        )
        .to_lowercase()
        .contains(&query)
    }

    fn detail_rows(&self) -> Vec<(String, String)> {
        let mut rows = detail_from_fields(&self.fields());
        if !self.hints.is_empty() {
            rows.push(("暗示次数".to_string(), self.hints.len().to_string()));
        }
        rows
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            textarea("description", "伏笔描述", &self.description),
            select(
                "type",
                "伏笔类型",
                Some(self.foreshadow_type.as_str()),
                TYPE_OPTIONS,
            ),
            select(
                "status",
                "状态",
                Some(self.status.as_str()),
                STATUS_OPTIONS,
            ),
            number("seedChapter", "播种章节", self.seed_chapter),
            textarea(
                "seedText",
                "播种文字",
                self.seed_text.clone().unwrap_or_default(),
            ),
            opt_number("payoffChapter", "回收章节", &self.payoff_chapter),
            textarea(
                "payoffText",
                "回收文字",
                self.payoff_text.clone().unwrap_or_default(),
            ),
            list_field("relatedCharacters", "相关角色 ID", &self.related_characters),
            list_field("relatedItems", "相关物品 ID", &self.related_items),
            list_field("relatedEvents", "相关事件 ID", &self.related_events),
            list_field("earmarks", "关联书角标记 ID", &self.earmarks),
            list_field("tags", "标签", &self.tags),
        ]
    }

    fn with_fields(&self, fields: &[FieldDef]) -> EntityHandle {
        let mut next = self.clone();
        for field in fields {
            match field.key {
                "description" => next.description = field.value.clone(),
                "type" => {
                    if let Some(value) = non_empty(&field.value) {
                        next.foreshadow_type = value;
                    }
                }
                "status" => {
                    if let Some(value) = non_empty(&field.value) {
                        next.status = value;
                    }
                }
                "seedChapter" => {
                    if let Ok(value) = field.value.trim().parse::<i64>() {
                        next.seed_chapter = value;
                    }
                }
                "seedText" => next.seed_text = Some(field.value.clone()),
                "payoffChapter" => next.payoff_chapter = field.value.trim().parse::<i64>().ok(),
                "payoffText" => next.payoff_text = Some(field.value.clone()),
                "relatedCharacters" => next.related_characters = split_list(&field.value),
                "relatedItems" => next.related_items = split_list(&field.value),
                "relatedEvents" => next.related_events = split_list(&field.value),
                "earmarks" => next.earmarks = split_list(&field.value),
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
