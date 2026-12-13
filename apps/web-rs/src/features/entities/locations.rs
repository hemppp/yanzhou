//! 地点模型与接口。
//!
//! 对应后端 `domain/src/locations.rs`：列表 / 创建 / 更新（PUT upsert）/ 删除，
//! 以及 `POST /api/locations/assign-coords` 自动分配地图坐标。

use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::fields::{
    body, detail_from_fields, finish, list_field, opt_number, opt_text, put_list, put_opt_f64,
    put_opt_i64, put_opt_text, put_text, put_value_list, split_list, text, textarea,
};
use super::model::{EntityHandle, EntityKind, EntityModel, FieldDef};
use crate::services::{api_delete, api_get, api_post, api_put, set_current_project_id, ApiError};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Location {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub thumbnail: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub latitude: Option<f64>,
    #[serde(default)]
    pub longitude: Option<f64>,
    #[serde(default)]
    pub map_zoom: Option<i64>,
    #[serde(default)]
    pub world: Option<String>,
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

pub async fn list(project_id: &str) -> Result<Vec<Location>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_get(&EntityKind::Locations.list_path(project_id)).await
}

pub async fn create(project_id: &str, body: &Value) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_post(EntityKind::Locations.create_path(), body).await
}

pub async fn update(project_id: &str, id: &str, body: &Value) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_put(&EntityKind::Locations.item_path(id), body).await
}

pub async fn delete(project_id: &str, id: &str) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_delete(&EntityKind::Locations.item_path(id)).await
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssignCoordsResult {
    #[serde(default)]
    pub assigned_count: usize,
    #[serde(default)]
    pub locations: Vec<Location>,
}

/// `POST /api/locations/assign-coords`
pub async fn assign_coords(project_id: &str) -> Result<AssignCoordsResult, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_post("/locations/assign-coords", &json!({})).await
}

impl Location {
    fn base_body(&self) -> Map<String, Value> {
        let mut map = body();
        put_text(&mut map, "name", &self.name);
        put_opt_text(&mut map, "description", &self.description);
        put_opt_text(&mut map, "thumbnail", &self.thumbnail);
        put_opt_text(&mut map, "color", &self.color);
        put_opt_f64(&mut map, "latitude", self.latitude);
        put_opt_f64(&mut map, "longitude", self.longitude);
        put_opt_i64(&mut map, "mapZoom", self.map_zoom);
        put_opt_text(&mut map, "world", &self.world);
        put_value_list(&mut map, "states", &self.states);
        put_value_list(&mut map, "relations", &self.relations);
        put_value_list(&mut map, "chapters", &self.chapters);
        put_list(&mut map, "tags", &self.tags);
        map
    }
}

impl EntityModel for Location {
    fn kind(&self) -> EntityKind {
        EntityKind::Locations
    }

    fn id(&self) -> &str {
        &self.id
    }

    fn project_id(&self) -> &str {
        &self.project_id
    }

    fn display_name(&self) -> String {
        if self.name.trim().is_empty() {
            "未命名地点".to_string()
        } else {
            self.name.clone()
        }
    }

    fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        let mut haystack = format!(
            "{} {} {} {}",
            self.name,
            self.description.clone().unwrap_or_default(),
            self.world.clone().unwrap_or_default(),
            self.tags.join(" ")
        )
        .to_lowercase();
        haystack.push(' ');
        haystack.contains(&query)
    }

    fn detail_rows(&self) -> Vec<(String, String)> {
        detail_from_fields(&self.fields())
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            text("name", "名称", &self.name),
            textarea(
                "description",
                "描述",
                self.description.clone().unwrap_or_default(),
            ),
            opt_text("world", "所属世界", &self.world),
            opt_number("latitude", "纬度", &self.latitude),
            opt_number("longitude", "经度", &self.longitude),
            opt_number("mapZoom", "地图缩放", &self.map_zoom),
            list_field("tags", "标签", &self.tags),
        ]
    }

    fn with_fields(&self, fields: &[FieldDef]) -> EntityHandle {
        let mut next = self.clone();
        for field in fields {
            match field.key {
                "name" => next.name = field.value.clone(),
                "description" => next.description = Some(field.value.clone()),
                "world" => next.world = Some(field.value.clone()),
                "latitude" => next.latitude = field.value.trim().parse::<f64>().ok(),
                "longitude" => next.longitude = field.value.trim().parse::<f64>().ok(),
                "mapZoom" => next.map_zoom = field.value.trim().parse::<i64>().ok(),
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
