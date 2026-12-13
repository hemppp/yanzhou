//! 标注（annotations）模型与接口。
//!
//! 对应后端 `domain/src/annotations.rs`：列表 / 创建 / 更新（PUT upsert）/ 删除。

use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::fields::{
    body, detail_from_fields, finish, non_empty, number, opt_text, put_i64, put_opt_string,
    put_opt_text, put_text, select, text, textarea,
};
use super::model::{EntityHandle, EntityKind, EntityModel, FieldDef};
use crate::services::{api_delete, api_get, api_post, api_put, set_current_project_id, ApiError};

const ANNOTATION_TYPE_OPTIONS: &[(&str, &str)] = &[
    ("character", "角色"),
    ("item", "物品"),
    ("location", "地点"),
    ("foreshadow", "伏笔"),
    ("event", "事件"),
    ("relation", "关系"),
    ("custom", "自定义"),
];

const TARGET_TYPE_OPTIONS: &[(&str, &str)] = &[
    ("", "未关联"),
    ("character", "角色"),
    ("item", "物品"),
    ("location", "地点"),
    ("event", "事件"),
    ("foreshadow", "伏笔"),
];

const FORESHADOW_TYPE_OPTIONS: &[(&str, &str)] = &[
    ("", "非伏笔"),
    ("identity", "身份"),
    ("motivation", "动机"),
    ("relation", "关系"),
    ("trauma", "创伤"),
    ("turning", "转折"),
    ("fate", "命运"),
];

const FORESHADOW_STATUS_OPTIONS: &[(&str, &str)] = &[
    ("", "未设定"),
    ("planted", "已播种"),
    ("hinted", "已暗示"),
    ("payed_off", "已回收"),
    ("abandoned", "已废弃"),
];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Annotation {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub chapter_id: String,
    #[serde(rename = "type", default)]
    pub annotation_type: String,
    #[serde(default)]
    pub start_offset: i64,
    #[serde(default)]
    pub end_offset: i64,
    #[serde(default)]
    pub selected_text: String,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default)]
    pub target_type: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub foreshadow_type: Option<String>,
    #[serde(default)]
    pub foreshadow_status: Option<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

pub async fn list(project_id: &str) -> Result<Vec<Annotation>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_get(&EntityKind::Annotations.list_path(project_id)).await
}

/// 批注高亮层用的列表入口（语义与 [`list`] 相同）。
///
/// 返回项目下全部批注；调用方自行按 `chapter_id` 过滤。
pub async fn list_annotations(project_id: &str) -> Result<Vec<Annotation>, ApiError> {
    list(project_id).await
}

pub async fn create(project_id: &str, body: &Value) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_post(EntityKind::Annotations.create_path(), body).await
}

/// 从请求体自取 `projectId` 的创建入口（供编辑器批注对话框等无项目上下文的调用方使用）。
///
/// 等价于 `create(projectId, body)`：先把 `projectId` 写到全局（`X-Project-Id`
/// 请求头），再 `POST /api/annotations`。`projectId` 缺失 / 为空时直接返回错误，
/// 不发请求。
pub async fn create_annotation(body: Value) -> Result<Value, ApiError> {
    let project_id = body
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError {
            status: 0,
            code: "MISSING_PROJECT".to_string(),
            message: "缺少 projectId".to_string(),
        })?;
    create(project_id, &body).await
}

pub async fn update(project_id: &str, id: &str, body: &Value) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_put(&EntityKind::Annotations.item_path(id), body).await
}

pub async fn delete(project_id: &str, id: &str) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_delete(&EntityKind::Annotations.item_path(id)).await
}

impl Annotation {
    fn base_body(&self) -> Map<String, Value> {
        let mut map = body();
        put_text(&mut map, "chapterId", &self.chapter_id);
        put_opt_string(
            &mut map,
            "type",
            Some(self.annotation_type.as_str()),
        );
        put_i64(&mut map, "startOffset", self.start_offset);
        put_i64(&mut map, "endOffset", self.end_offset);
        put_text(&mut map, "selectedText", &self.selected_text);
        put_opt_text(&mut map, "color", &self.color);
        put_opt_text(&mut map, "targetId", &self.target_id);
        put_opt_string(&mut map, "targetType", self.target_type.as_deref());
        put_opt_text(&mut map, "description", &self.description);
        put_opt_string(
            &mut map,
            "foreshadowType",
            self.foreshadow_type.as_deref(),
        );
        put_opt_string(
            &mut map,
            "foreshadowStatus",
            self.foreshadow_status.as_deref(),
        );
        map
    }
}

impl EntityModel for Annotation {
    fn kind(&self) -> EntityKind {
        EntityKind::Annotations
    }

    fn id(&self) -> &str {
        &self.id
    }

    fn project_id(&self) -> &str {
        &self.project_id
    }

    fn display_name(&self) -> String {
        if self.selected_text.trim().is_empty() {
            "未选区标注".to_string()
        } else {
            self.selected_text.clone()
        }
    }

    fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        format!(
            "{} {} {}",
            self.selected_text,
            self.description.clone().unwrap_or_default(),
            self.chapter_id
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
                "标注类型",
                Some(self.annotation_type.as_str()),
                ANNOTATION_TYPE_OPTIONS,
            ),
            number("startOffset", "起始偏移", self.start_offset),
            number("endOffset", "结束偏移", self.end_offset),
            textarea("selectedText", "选中文字", &self.selected_text),
            opt_text("color", "颜色", &self.color),
            opt_text("targetId", "关联对象 ID", &self.target_id),
            select(
                "targetType",
                "关联对象类型",
                self.target_type.as_deref(),
                TARGET_TYPE_OPTIONS,
            ),
            textarea(
                "description",
                "标注描述",
                self.description.clone().unwrap_or_default(),
            ),
            select(
                "foreshadowType",
                "伏笔类型",
                self.foreshadow_type.as_deref(),
                FORESHADOW_TYPE_OPTIONS,
            ),
            select(
                "foreshadowStatus",
                "伏笔状态",
                self.foreshadow_status.as_deref(),
                FORESHADOW_STATUS_OPTIONS,
            ),
        ]
    }

    fn with_fields(&self, fields: &[FieldDef]) -> EntityHandle {
        let mut next = self.clone();
        for field in fields {
            match field.key {
                "chapterId" => next.chapter_id = field.value.clone(),
                "type" => {
                    if let Some(value) = non_empty(&field.value) {
                        next.annotation_type = value;
                    }
                }
                "startOffset" => {
                    if let Ok(value) = field.value.trim().parse::<i64>() {
                        next.start_offset = value;
                    }
                }
                "endOffset" => {
                    if let Ok(value) = field.value.trim().parse::<i64>() {
                        next.end_offset = value;
                    }
                }
                "selectedText" => next.selected_text = field.value.clone(),
                "color" => next.color = Some(field.value.clone()),
                "targetId" => next.target_id = Some(field.value.clone()),
                "targetType" => next.target_type = non_empty(&field.value),
                "description" => next.description = Some(field.value.clone()),
                "foreshadowType" => next.foreshadow_type = non_empty(&field.value),
                "foreshadowStatus" => next.foreshadow_status = non_empty(&field.value),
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
