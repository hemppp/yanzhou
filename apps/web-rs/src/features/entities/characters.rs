//! 角色模型与接口。
//!
//! 对应后端 `apps/server-rs/crates/domain/src/characters.rs`：
//! 列表 / 创建 / 更新（PUT upsert）/ 删除，以及相似角色自动合并与手动合并。

use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::fields::{
    body, detail_from_fields, finish, list_field, non_empty, opt_text, put_list,
    put_opt_string, put_opt_text, put_text, put_value_list, select, split_list, text, textarea,
};
use super::model::{EntityHandle, EntityKind, EntityModel, FieldDef};
use crate::services::{api_delete, api_get, api_post, api_put, set_current_project_id, ApiError};

const ROLE_OPTIONS: &[(&str, &str)] = &[
    ("", "未设定"),
    ("protagonist", "主角"),
    ("femaleLead", "女主"),
    ("supporting", "配角"),
    ("minor", "路人甲"),
];

/// 与后端 `Character` JSON 合同一致（camelCase）。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Character {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub thumbnail: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub desire: Option<String>,
    #[serde(default)]
    pub fear: Option<String>,
    #[serde(default)]
    pub belief: Option<String>,
    #[serde(default)]
    pub weakness: Option<String>,
    #[serde(default)]
    pub appearance: Option<String>,
    #[serde(default)]
    pub personality: Option<String>,
    #[serde(default)]
    pub backstory: Option<String>,
    #[serde(default)]
    pub speech_style: Option<String>,
    #[serde(default)]
    pub states: Vec<Value>,
    #[serde(default)]
    pub relations: Vec<Value>,
    #[serde(default)]
    pub chapters: Vec<Value>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

pub async fn list(project_id: &str) -> Result<Vec<Character>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_get(&EntityKind::Characters.list_path(project_id)).await
}

pub async fn create(project_id: &str, body: &Value) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_post(EntityKind::Characters.create_path(), body).await
}

pub async fn update(project_id: &str, id: &str, body: &Value) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_put(&EntityKind::Characters.item_path(id), body).await
}

pub async fn delete(project_id: &str, id: &str) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_delete(&EntityKind::Characters.item_path(id)).await
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeSimilarResult {
    #[serde(default)]
    pub merge_count: usize,
    #[serde(default)]
    pub merge_log: Vec<Value>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeIntoResult {
    #[serde(default)]
    pub primary_id: String,
    #[serde(default)]
    pub deleted_id: Option<String>,
}

/// `POST /api/characters/merge-similar`：自动合并名字相似的角色。
pub async fn merge_similar(project_id: &str) -> Result<MergeSimilarResult, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_post("/characters/merge-similar", &json!({})).await
}

/// `POST /api/characters/{id}/merge/{target_id}`：手动把当前角色并入目标角色。
pub async fn merge_into(
    project_id: &str,
    id: &str,
    target_id: &str,
    delete_merged: bool,
) -> Result<MergeIntoResult, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    let path = format!("/characters/{id}/merge/{target_id}");
    api_post(&path, &json!({ "deleteMerged": delete_merged })).await
}

impl Character {
    fn base_body(&self) -> Map<String, Value> {
        let mut map = body();
        put_text(&mut map, "name", &self.name);
        put_list(&mut map, "aliases", &self.aliases);
        put_opt_text(&mut map, "thumbnail", &self.thumbnail);
        put_opt_text(&mut map, "color", &self.color);
        put_opt_string(&mut map, "role", self.role.as_deref());
        put_opt_text(&mut map, "desire", &self.desire);
        put_opt_text(&mut map, "fear", &self.fear);
        put_opt_text(&mut map, "belief", &self.belief);
        put_opt_text(&mut map, "weakness", &self.weakness);
        put_opt_text(&mut map, "appearance", &self.appearance);
        put_opt_text(&mut map, "personality", &self.personality);
        put_opt_text(&mut map, "backstory", &self.backstory);
        put_opt_text(&mut map, "speechStyle", &self.speech_style);
        put_value_list(&mut map, "states", &self.states);
        put_value_list(&mut map, "relations", &self.relations);
        put_value_list(&mut map, "chapters", &self.chapters);
        put_list(&mut map, "tags", &self.tags);
        map
    }
}

impl EntityModel for Character {
    fn kind(&self) -> EntityKind {
        EntityKind::Characters
    }

    fn id(&self) -> &str {
        &self.id
    }

    fn project_id(&self) -> &str {
        &self.project_id
    }

    fn display_name(&self) -> String {
        if self.name.trim().is_empty() {
            "未命名角色".to_string()
        } else {
            self.name.clone()
        }
    }

    fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        let haystack = [
            self.name.as_str(),
            self.aliases.join(" ").as_str(),
            self.tags.join(" ").as_str(),
            self.backstory.as_deref().unwrap_or_default(),
            self.personality.as_deref().unwrap_or_default(),
        ]
        .join(" ")
        .to_lowercase();
        haystack.contains(&query)
    }

    fn detail_rows(&self) -> Vec<(String, String)> {
        detail_from_fields(&self.fields())
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            text("name", "姓名", &self.name),
            select("role", "角色定位", self.role.as_deref(), ROLE_OPTIONS),
            list_field("aliases", "别名", &self.aliases),
            opt_text("appearance", "外貌", &self.appearance),
            opt_text("personality", "性格", &self.personality),
            opt_text("desire", "欲望", &self.desire),
            opt_text("fear", "恐惧", &self.fear),
            opt_text("belief", "信念", &self.belief),
            opt_text("weakness", "致命弱点", &self.weakness),
            opt_text("speechStyle", "说话风格", &self.speech_style),
            textarea(
                "backstory",
                "背景故事",
                self.backstory.clone().unwrap_or_default(),
            ),
            list_field("tags", "标签", &self.tags),
        ]
    }

    fn with_fields(&self, fields: &[FieldDef]) -> EntityHandle {
        let mut next = self.clone();
        for field in fields {
            match field.key {
                "name" => next.name = field.value.clone(),
                "role" => next.role = non_empty(&field.value),
                "aliases" => next.aliases = split_list(&field.value),
                "appearance" => next.appearance = Some(field.value.clone()),
                "personality" => next.personality = Some(field.value.clone()),
                "desire" => next.desire = Some(field.value.clone()),
                "fear" => next.fear = Some(field.value.clone()),
                "belief" => next.belief = Some(field.value.clone()),
                "weakness" => next.weakness = Some(field.value.clone()),
                "speechStyle" => next.speech_style = Some(field.value.clone()),
                "backstory" => next.backstory = Some(field.value.clone()),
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
