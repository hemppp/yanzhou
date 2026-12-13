//! 字段构造与请求体拼装的小工具。
//!
//! 所有实体共用，避免七份重复的「空串 → None / 逗号列表 → JSON 数组」逻辑。

use serde_json::{json, Map, Value};

use super::model::{FieldDef, FieldKind};

pub fn text(key: &'static str, label: &'static str, value: impl Into<String>) -> FieldDef {
    FieldDef { key, label, kind: FieldKind::Text, value: value.into() }
}

pub fn textarea(key: &'static str, label: &'static str, value: impl Into<String>) -> FieldDef {
    FieldDef { key, label, kind: FieldKind::TextArea, value: value.into() }
}

pub fn number(key: &'static str, label: &'static str, value: impl ToString) -> FieldDef {
    FieldDef { key, label, kind: FieldKind::Number, value: value.to_string() }
}

pub fn opt_text(key: &'static str, label: &'static str, value: &Option<String>) -> FieldDef {
    text(key, label, value.clone().unwrap_or_default())
}

pub fn opt_number<T: ToString>(
    key: &'static str,
    label: &'static str,
    value: &Option<T>,
) -> FieldDef {
    number(
        key,
        label,
        value.as_ref().map(ToString::to_string).unwrap_or_default(),
    )
}

pub fn list_field(key: &'static str, label: &'static str, values: &[String]) -> FieldDef {
    FieldDef {
        key,
        label,
        kind: FieldKind::List,
        value: values.join(", "),
    }
}

pub fn select(
    key: &'static str,
    label: &'static str,
    value: Option<&str>,
    options: &'static [(&'static str, &'static str)],
) -> FieldDef {
    FieldDef {
        key,
        label,
        kind: FieldKind::Select(options),
        value: value.unwrap_or_default().to_string(),
    }
}

/// 只有非空字符串才变成 `Some`（用于枚举 / 可空数字）。
pub fn non_empty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// 逗号（中英文）分隔，去空白、去空项。
pub fn split_list(value: &str) -> Vec<String> {
    value
        .split([',', '，'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

/// 把 `FieldDef` 列表转成详情行；空值跳过，枚举值换成中文标签。
pub fn detail_from_fields(fields: &[FieldDef]) -> Vec<(String, String)> {
    fields
        .iter()
        .filter_map(|field| {
            let value = match field.kind {
                FieldKind::Select(options) => options
                    .iter()
                    .find(|(value, _)| *value == field.value)
                    .map(|(_, label)| (*label).to_string())
                    .unwrap_or_else(|| field.value.clone()),
                _ => field.value.clone(),
            };
            let value = value.trim();
            if value.is_empty() {
                None
            } else {
                Some((field.label.to_string(), value.to_string()))
            }
        })
        .collect()
}

/// 空的请求体。
pub fn body() -> Map<String, Value> {
    Map::new()
}

/// 无条件写入字符串（允许空串，用于清空可选文本）。
pub fn put_text(map: &mut Map<String, Value>, key: &'static str, value: &str) {
    map.insert(key.to_string(), json!(value));
}

pub fn put_opt_text(map: &mut Map<String, Value>, key: &'static str, value: &Option<String>) {
    map.insert(key.to_string(), json!(value));
}

/// 枚举 / 可选字符串：空值写 null，后端会按「未提供」处理。
pub fn put_opt_string(map: &mut Map<String, Value>, key: &'static str, value: Option<&str>) {
    match non_empty(value.unwrap_or_default()) {
        Some(value) => map.insert(key.to_string(), json!(value)),
        None => map.insert(key.to_string(), Value::Null),
    };
}

pub fn put_list(map: &mut Map<String, Value>, key: &'static str, values: &[String]) {
    map.insert(key.to_string(), json!(values));
}

pub fn put_value_list(map: &mut Map<String, Value>, key: &'static str, values: &[Value]) {
    map.insert(key.to_string(), json!(values));
}

pub fn put_i64(map: &mut Map<String, Value>, key: &'static str, value: i64) {
    map.insert(key.to_string(), json!(value));
}

pub fn put_f64(map: &mut Map<String, Value>, key: &'static str, value: f64) {
    map.insert(key.to_string(), json!(value));
}

pub fn put_opt_i64(map: &mut Map<String, Value>, key: &'static str, value: Option<i64>) {
    map.insert(key.to_string(), json!(value));
}

pub fn put_opt_f64(map: &mut Map<String, Value>, key: &'static str, value: Option<f64>) {
    map.insert(key.to_string(), json!(value));
}

pub fn finish(map: Map<String, Value>) -> Value {
    Value::Object(map)
}
