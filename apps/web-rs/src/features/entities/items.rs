//! 物品模型与接口。
//!
//! 对应后端 `domain/src/items.rs`：列表 / 创建 / 更新（PUT upsert）/ 删除。

use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::fields::{
    body, detail_from_fields, finish, list_field, non_empty, opt_number, put_list,
    put_opt_f64, put_opt_string, put_opt_text, put_text, put_value_list, select, split_list, text,
    textarea,
};
use super::model::{EntityHandle, EntityKind, EntityModel, FieldDef};
use crate::services::{api_delete, api_get, api_post, api_put, set_current_project_id, ApiError};

const TYPE_OPTIONS: &[(&str, &str)] = &[
    ("", "未分类"),
    ("weapon", "武器"),
    ("armor", "防具"),
    ("clothing", "衣物"),
    ("treasure", "宝物"),
    ("token", "信物"),
    ("artifact", "法器"),
    ("medicine", "药物"),
    ("potion", "丹药"),
    ("book", "书籍"),
    ("scroll", "卷轴"),
    ("document", "文书"),
    ("key", "钥匙"),
    ("gem", "宝石"),
    ("vehicle", "载具"),
    ("tool", "工具"),
    ("food", "食物"),
    ("plant", "植物"),
    ("animal", "动物"),
    ("prop", "道具"),
    ("other", "其他"),
];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "type", default)]
    pub item_type: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub thumbnail: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub credit_price: Option<f64>,
    #[serde(default)]
    pub states: Vec<Value>,
    #[serde(default)]
    pub holders: Vec<Value>,
    #[serde(default)]
    pub current_holders: Vec<Value>,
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

pub async fn list(project_id: &str) -> Result<Vec<Item>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_get(&EntityKind::Items.list_path(project_id)).await
}

pub async fn create(project_id: &str, body: &Value) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_post(EntityKind::Items.create_path(), body).await
}

pub async fn update(project_id: &str, id: &str, body: &Value) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_put(&EntityKind::Items.item_path(id), body).await
}

pub async fn delete(project_id: &str, id: &str) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_delete(&EntityKind::Items.item_path(id)).await
}

impl Item {
    fn base_body(&self) -> Map<String, Value> {
        let mut map = body();
        put_text(&mut map, "name", &self.name);
        put_opt_string(&mut map, "type", self.item_type.as_deref());
        put_opt_text(&mut map, "description", &self.description);
        put_opt_text(&mut map, "thumbnail", &self.thumbnail);
        put_opt_text(&mut map, "color", &self.color);
        put_opt_f64(&mut map, "creditPrice", self.credit_price);
        put_value_list(&mut map, "states", &self.states);
        put_value_list(&mut map, "holders", &self.holders);
        put_value_list(&mut map, "currentHolders", &self.current_holders);
        put_value_list(&mut map, "relations", &self.relations);
        put_value_list(&mut map, "chapters", &self.chapters);
        put_list(&mut map, "tags", &self.tags);
        map
    }
}

impl EntityModel for Item {
    fn kind(&self) -> EntityKind {
        EntityKind::Items
    }

    fn id(&self) -> &str {
        &self.id
    }

    fn project_id(&self) -> &str {
        &self.project_id
    }

    fn display_name(&self) -> String {
        if self.name.trim().is_empty() {
            "未命名物品".to_string()
        } else {
            self.name.clone()
        }
    }

    fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        format!(
            "{} {} {} {}",
            self.name,
            self.item_type.clone().unwrap_or_default(),
            self.description.clone().unwrap_or_default(),
            self.tags.join(" ")
        )
        .to_lowercase()
        .contains(&query)
    }

    fn detail_rows(&self) -> Vec<(String, String)> {
        let mut rows = detail_from_fields(&self.fields());
        if !self.holders.is_empty() {
            rows.push(("流转记录".to_string(), format!("{} 条", self.holders.len())));
        }
        if !self.current_holders.is_empty() {
            rows.push((
                "当前持有者".to_string(),
                format!("{} 人", self.current_holders.len()),
            ));
        }
        rows
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            text("name", "名称", &self.name),
            select("type", "类型", self.item_type.as_deref(), TYPE_OPTIONS),
            textarea(
                "description",
                "描述",
                self.description.clone().unwrap_or_default(),
            ),
            opt_number("creditPrice", "积分定价", &self.credit_price),
            list_field("tags", "标签", &self.tags),
        ]
    }

    fn with_fields(&self, fields: &[FieldDef]) -> EntityHandle {
        let mut next = self.clone();
        for field in fields {
            match field.key {
                "name" => next.name = field.value.clone(),
                "type" => next.item_type = non_empty(&field.value),
                "description" => next.description = Some(field.value.clone()),
                "creditPrice" => next.credit_price = field.value.trim().parse::<f64>().ok(),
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
