//! 工具实现共用的小工具。
//!
//! 这里的函数刻意贴合 TS 版 `read-tools.ts` / `*-tools.ts` 里用到的
//! JavaScript 语义（字符串截断、`Number()` 强制转换、JSON 数组默认值等），
//! 以便两套实现的返回文本尽量一致。

use novel_ai::{ToolEntity, ToolEntityAction, ToolEntityType, ToolResult};
use serde_json::{json, Map, Value};

/// 列表类工具默认返回条数上限（对应 TS `LIST_LIMIT`）。
pub const LIST_LIMIT: usize = 60;
/// 单次返回的总字数上限（对应 TS `MAX_RESULT_CHARS`）。
pub const MAX_RESULT_CHARS: usize = 6000;
/// 单个条目的截断长度（对应 TS `MAX_ITEM_CHARS`）。
pub const MAX_ITEM_CHARS: usize = 2000;

/// 统一截断：超长时明确标注（对应 TS `clip`）。
pub fn clip(text: &str, limit: usize) -> String {
    let total = text.chars().count();
    if total <= limit {
        return text.to_string();
    }
    let head: String = text.chars().take(limit).collect();
    format!("{head}\n\n…（已截断，原文共 {total} 字，仅返回前 {limit} 字）")
}

/// 多行文本压成一行并 trim（对应 TS `oneLine`）。
pub fn one_line(value: Option<&str>) -> String {
    let Some(value) = value else {
        return String::new();
    };
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 把「有值才输出」的字段拼成一行（对应 TS `fields`）。
pub fn fields(pairs: &[(&str, Option<String>)]) -> String {
    pairs
        .iter()
        .filter_map(|(key, value)| {
            let text = one_line(value.as_deref());
            if text.is_empty() {
                None
            } else {
                Some(format!("{key}={text}"))
            }
        })
        .collect::<Vec<_>>()
        .join("；")
}

/// UTF-16 风格的长度近似：对中文等 BMP 字符与 TS `.length` 一致。
///
/// Rust 的 `chars().count()` 对基本平面字符与 JS 相同；扩展平面 emoji 会
/// 少算一半，但工具输出里极少出现，且不影响截断安全上限。
pub fn text_len(text: &str) -> usize {
    text.chars().count()
}

/// 取前 n 个字符（对应 JS `.slice(0, n)`）。
pub fn slice_chars(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// HTML → 纯文本的最小实现（对应 TS `htmlToText`）。
///
/// - `<br>` 与 `</p|div|h1-6|li>` 转成换行；
/// - 其余标签直接去掉；
/// - 常见 HTML 实体还原；
/// - 连续 3 个以上换行折叠成 2 个，最后 trim。
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;

    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let Some(end) = tail.find('>') else {
            // 没有闭合的 '<'：原样保留剩余内容。
            out.push_str(tail);
            rest = "";
            break;
        };
        let tag = &tail[1..end];
        if is_line_break_tag(tag) {
            out.push('\n');
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);

    // 实体还原（顺序与 TS 一致）。
    let out = out
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'");

    // 实体还原后可能重新拼出标签（如 `&lt;img src=x onerror=…&gt;`），再剥一次。
    let out = strip_decoded_tags(&out);

    // 折叠 3 个以上换行。
    let mut collapsed = String::with_capacity(out.len());
    let mut newlines = 0usize;
    for ch in out.chars() {
        if ch == '\n' {
            newlines += 1;
            if newlines <= 2 {
                collapsed.push(ch);
            }
        } else {
            newlines = 0;
            collapsed.push(ch);
        }
    }
    collapsed.trim().to_string()
}

fn is_line_break_tag(tag: &str) -> bool {
    let lower = tag.trim().to_ascii_lowercase();
    let name = lower
        .trim_start_matches('/')
        .trim_end_matches('/')
        .split_whitespace()
        .next()
        .unwrap_or("");
    if name == "br" {
        return true;
    }
    lower.starts_with('/')
        && (name == "p" || name == "div" || name == "li" || is_heading(name))
}

fn is_heading(name: &str) -> bool {
    matches!(name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
}

/// 去掉实体解码后重新出现的 `<tag ...>` / `</tag>`；不像标签的 `<`（如 `a < b`）或
/// 没有闭合 `>` 的 `<`（如 `x <y 则继续`）原样保留，不吞掉后续正文。
fn strip_decoded_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        let tail = &rest[start..];
        let next = tail[1..].chars().next();
        let looks_like_tag = matches!(next, Some('/') | Some('!') | Some('?'))
            || next.is_some_and(|character| character.is_ascii_alphabetic());
        if !looks_like_tag {
            out.push_str(&rest[..start + 1]);
            rest = &rest[start + 1..];
            continue;
        }
        let Some(end) = tail.find('>') else {
            out.push_str(&rest[..start + 1]);
            rest = &rest[start + 1..];
            continue;
        };
        out.push_str(&rest[..start]);
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

/// 去掉所有 HTML 标签（对应 `content.replace(/<[^>]+>/g, '')`）。
pub fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

/// 取 JSON 参数中的原始值。
pub fn arg<'a>(args: &'a Value, key: &str) -> Option<&'a Value> {
    args.as_object().and_then(|map| map.get(key))
}

/// `String(args[key] ?? '')` 的等价物（null/缺失 → 空串）。
pub fn string_arg(args: &Value, key: &str) -> String {
    match arg(args, key) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => js_string(other),
    }
}

/// `String(args[key] ?? '').trim()` 的等价物。
pub fn trimmed_arg(args: &Value, key: &str) -> String {
    string_arg(args, key).trim().to_string()
}

/// 仅在参数为字符串时取 trim 后的值（对应 TS `typeof x === 'string'`）。
pub fn trimmed_string_arg(args: &Value, key: &str) -> String {
    arg(args, key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string()
}

/// 可选文本参数：缺失/null → `None`，其余按 JS 强转成字符串。
///
/// 对应 TS 写入工具里的 `args.desire as string | undefined`。
pub fn opt_string_arg(args: &Value, key: &str) -> Option<String> {
    match arg(args, key) {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.clone()),
        Some(other) => Some(js_string(other)),
    }
}

/// JS `String(value)` 的近似实现。
pub fn js_string(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.clone(),
        Value::Array(_) | Value::Object(_) => {
            serde_json::to_string(value).unwrap_or_else(|_| String::new())
        }
    }
}

/// JSON 数组参数：非数组 → `[]`（对应 `Array.isArray(x) ? x : []`）。
pub fn json_array_arg(args: &Value, key: &str) -> String {
    let value = arg(args, key)
        .filter(|value| value.is_array())
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));
    serde_json::to_string(&value).unwrap_or_else(|_| "[]".to_string())
}

/// JS `Number(value)`：无法转换时返回 `None`（代表 NaN）。
pub fn js_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                Some(0.0)
            } else {
                trimmed.parse::<f64>().ok()
            }
        }
        Value::Bool(true) => Some(1.0),
        Value::Bool(false) => Some(0.0),
        Value::Null => Some(0.0),
        Value::Array(_) | Value::Object(_) => None,
    }
}

/// `Math.floor(Number(x))`：缺失/null → `None`，非法数字 → `None`（NaN）。
pub fn floor_arg(args: &Value, key: &str) -> Option<i64> {
    match arg(args, key) {
        None | Some(Value::Null) => None,
        Some(value) => js_number(value).map(|number| number.floor() as i64),
    }
}

/// `Math.floor(Number(x)) || default` 的等价物（NaN 或 0 都回退默认值）。
pub fn floor_or_arg(args: &Value, key: &str, default: i64) -> i64 {
    match floor_arg(args, key) {
        Some(0) | None => default,
        Some(value) => value,
    }
}

/// 只接受布尔 `true`（对应 TS `args.merge === true`）。
pub fn is_true(args: &Value, key: &str) -> bool {
    matches!(arg(args, key), Some(Value::Bool(true)))
}

/// 成功结果。
pub fn success(name: &str, result: impl Into<String>) -> ToolResult {
    ToolResult::success(String::new(), name, result)
}

/// 业务失败结果（校验不通过等）。
pub fn failure(name: &str, result: impl Into<String>) -> ToolResult {
    ToolResult::failure(String::new(), name, result)
}

/// 未预期异常：与 TS `executeTool` 的 catch 分支措辞一致。
pub fn execution_failure(name: &str, error: impl std::fmt::Display) -> ToolResult {
    failure(name, format!("工具执行失败：{error}"))
}

/// 构造实体副作用。
pub fn entity(
    entity_type: ToolEntityType,
    action: ToolEntityAction,
    id: Option<String>,
    name: Option<String>,
    payload: Option<Value>,
) -> ToolEntity {
    ToolEntity {
        entity_type,
        action,
        id,
        name,
        payload,
    }
}

/// 不带 payload 的实体。
pub fn entity_basic(
    entity_type: ToolEntityType,
    action: ToolEntityAction,
    id: Option<String>,
    name: Option<String>,
) -> ToolEntity {
    entity(entity_type, action, id, name, None)
}

/// 数字 → JSON 值：整数写成 int，避免 `1.0` 出现在 payload 里。
pub fn number_value(number: f64) -> Value {
    if number.fract() == 0.0 && number >= i64::MIN as f64 && number <= i64::MAX as f64 {
        json!(number as i64)
    } else {
        json!(number)
    }
}

/// 往 payload 里放可选字段（`None` 时省略，对应 JS `undefined` 被 JSON 丢弃）。
pub fn insert_opt(map: &mut Map<String, Value>, key: &str, value: Option<Value>) {
    if let Some(value) = value {
        map.insert(key.to_string(), value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_marks_truncation() {
        let clipped = clip("abcdef", 3);
        assert!(clipped.starts_with("abc\n\n…（已截断，原文共 6 字，仅返回前 3 字）"));
        assert_eq!(clip("abc", 3), "abc");
    }

    #[test]
    fn html_to_text_keeps_paragraph_breaks() {
        let text = html_to_text("<p>第一段</p><p>第二段<br/>第三行</p>");
        assert_eq!(text, "第一段\n第二段\n第三行");
    }

    #[test]
    fn html_to_text_strips_tags_reintroduced_by_entities() {
        let text = html_to_text("<p>陈默&lt;img src=x onerror=alert(1)&gt;走进客栈。</p>");
        assert_eq!(text, "陈默走进客栈。");
        assert!(!text.contains('<') && !text.contains('>'));
        assert_eq!(html_to_text("1 &lt; 2"), "1 < 2");
    }

    #[test]
    fn html_to_text_keeps_unclosed_decoded_less_than() {
        // 实体解码后出现 `<字母` 但没有闭合 `>`：把 `<` 当普通字符保留，不吞掉后续正文。
        assert_eq!(html_to_text("若 x &lt;y 则继续"), "若 x <y 则继续");
        assert_eq!(html_to_text("若 x &lt;y 则继续，陈默说：“走。”"), "若 x <y 则继续，陈默说：“走。”");
        // 有闭合 `>` 的真正标签仍会被剥掉。
        assert_eq!(html_to_text("陈默&lt;b&gt;说&lt;/b&gt;"), "陈默说");
    }

    #[test]
    fn number_coercion_matches_js_defaults() {
        let args = json!({});
        assert_eq!(floor_or_arg(&args, "previewCount", 12), 12);
        assert_eq!(floor_or_arg(&json!({"previewCount": "0"}), "previewCount", 12), 12);
        assert_eq!(
            floor_or_arg(&json!({"previewCount": "40.9"}), "previewCount", 12),
            40
        );
        assert_eq!(floor_arg(&json!({"order": 2.9}), "order"), Some(2));
        assert_eq!(floor_arg(&json!({"order": null}), "order"), None);
    }

    #[test]
    fn strip_tags_removes_tags() {
        assert_eq!(strip_tags("<p>你好</p>世界"), "你好世界");
    }
}
