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

/// 物品详情里的「章节关联」行（关联章节 / 状态变化 / 流转记录）。
///
/// 章节引用按新契约优先读 `chapterId`，旧数据退回数字 `chapter`；
/// 展示层用 `ChapterTitleIndex` 解析徽标，找不到章节时不显示徽标。
#[derive(Clone, Debug, PartialEq)]
pub struct ItemChapterLine {
    /// 行类型：`关联章节` / `状态变化` / `流转记录`。
    pub kind: &'static str,
    pub text: String,
    pub chapter_id: Option<String>,
    pub legacy_chapter: Option<i64>,
}

impl Item {
    /// 章节关联行。`character_name` 用于把流转记录里的 `characterId` 换成角色名。
    pub fn chapter_lines(
        &self,
        character_name: impl Fn(&str) -> Option<String>,
    ) -> Vec<ItemChapterLine> {
        let mut lines = Vec::new();
        for value in &self.chapters {
            match value {
                Value::String(id) if !id.trim().is_empty() => lines.push(ItemChapterLine {
                    kind: "关联章节",
                    text: String::new(),
                    chapter_id: Some(id.trim().to_string()),
                    legacy_chapter: None,
                }),
                Value::Number(_) | Value::String(_) => {
                    if let Some(order) = super::characters::chapter_number(Some(value)) {
                        lines.push(ItemChapterLine {
                            kind: "关联章节",
                            text: String::new(),
                            chapter_id: None,
                            legacy_chapter: Some(order),
                        });
                    }
                }
                _ => {}
            }
        }
        for value in &self.states {
            let Some(obj) = value.as_object() else { continue };
            let (chapter_id, legacy_chapter) =
                crate::features::writing::api::chapter_ref_from_object(obj);
            let field = obj
                .get("field")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .unwrap_or("状态");
            let old_value = obj
                .get("oldValue")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .unwrap_or("—");
            let new_value = obj
                .get("newValue")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .unwrap_or("—");
            let mut text = format!("{field}：{old_value} → {new_value}");
            if let Some(description) = obj
                .get("description")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
            {
                text.push_str(&format!("（{description}）"));
            }
            lines.push(ItemChapterLine {
                kind: "状态变化",
                text,
                chapter_id,
                legacy_chapter,
            });
        }
        for value in &self.holders {
            let Some(obj) = value.as_object() else { continue };
            let (chapter_id, legacy_chapter) =
                crate::features::writing::api::chapter_ref_from_object(obj);
            let character_id = obj
                .get("characterId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            let name = character_name(character_id).unwrap_or_else(|| "未知角色".to_string());
            let action = match obj.get("action").and_then(Value::as_str).unwrap_or_default() {
                "gained" => "获得",
                "lost" => "失去",
                "transferred" => "转移",
                "held" => "持有",
                "" => "流转",
                other => other,
            };
            lines.push(ItemChapterLine {
                kind: "流转记录",
                text: format!("{name} · {action}"),
                chapter_id,
                legacy_chapter,
            });
        }
        lines
    }

    /// 当前持有者显示名（`currentHolders` 存角色 id）。
    pub fn current_holder_names(
        &self,
        character_name: impl Fn(&str) -> Option<String>,
    ) -> Vec<String> {
        self.current_holders
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(|id| character_name(id).unwrap_or_else(|| "未知角色".to_string()))
            .collect()
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    fn item() -> Item {
        Item {
            id: "i1".into(),
            name: "玉佩".into(),
            chapters: vec![json!("c1"), json!(4)],
            states: vec![json!({
                "chapterId": "c2",
                "chapter": 2,
                "field": "光泽",
                "oldValue": "黯淡",
                "newValue": "温润",
                "description": "认主"
            })],
            holders: vec![json!({
                "characterId": "p1",
                "chapterId": "c3",
                "chapter": 3,
                "action": "gained"
            })],
            current_holders: vec![json!("p1")],
            ..Default::default()
        }
    }

    #[test]
    fn chapter_lines_use_chapter_id_and_fallback_to_legacy_number() {
        let lines = item().chapter_lines(|id| (id == "p1").then(|| "沈砚".to_string()));
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].kind, "关联章节");
        assert_eq!(lines[0].chapter_id.as_deref(), Some("c1"));
        assert_eq!(lines[1].legacy_chapter, Some(4));
        assert_eq!(lines[2].kind, "状态变化");
        assert_eq!(lines[2].chapter_id.as_deref(), Some("c2"));
        assert_eq!(lines[2].text, "光泽：黯淡 → 温润（认主）");
        assert_eq!(lines[3].kind, "流转记录");
        assert_eq!(lines[3].chapter_id.as_deref(), Some("c3"));
        assert_eq!(lines[3].text, "沈砚 · 获得");
    }

    #[test]
    fn current_holders_resolve_names() {
        let names = item().current_holder_names(|id| (id == "p1").then(|| "沈砚".to_string()));
        assert_eq!(names, vec!["沈砚".to_string()]);
        let unknown = item().current_holder_names(|_| None);
        assert_eq!(unknown, vec!["未知角色".to_string()]);
    }
}
