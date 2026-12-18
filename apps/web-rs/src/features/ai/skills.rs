//! AI 对话技能：列表拉取 + 技能上下文（extraContext）收集。
//!
//! 对应 React 版 `@novel-plugins/data-core` 的 `useSkillRegistry` +
//! `buildSkillContext`：
//! - 技能元数据来自 `GET /api/ai/skills`（裸 `{ skills: [...] }`，**不是** `{data}`
//!   包装，所以这里不走 `services::api_get` 的自动解包）；
//! - 激活技能后，请求体带 `skillId`（服务端叠加该技能的 system prompt）与
//!   `extraContext`（按技能的 `contextKeys` 从实体接口收集的设定资料文本）。
//!
//! 收集器的输出格式与 React 版 `skillContextBuilder.ts` 对齐（同类标题、
//! 每类最多 30 条、字段截断），便于模型在两端看到一致的上下文。

use serde::Deserialize;

/// 单类上下文最大条数（与 React 版 `MAX_ITEMS_PER_TYPE` 一致）
const MAX_ITEMS_PER_TYPE: usize = 30;
/// 服务端 `extraContext` 的 zod 上限（超出会被拒）
const MAX_EXTRA_CONTEXT_CHARS: usize = 10_000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillMeta {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub context_keys: Vec<String>,
    #[serde(default)]
    pub source: String,
}

impl SkillMeta {
    pub fn color_or_default(&self) -> &str {
        if self.color.trim().is_empty() {
            "#94a3b8"
        } else {
            &self.color
        }
    }
}

#[derive(Debug, Deserialize)]
struct SkillsResponse {
    #[serde(default)]
    skills: Vec<SkillMeta>,
}

/// 拉取可用技能列表（插件在 sidecar 注册的技能经服务端透传）。
///
/// 失败返回空列表 —— 技能选择器降级为「暂无可用技能」，不影响普通对话。
pub async fn fetch_skills() -> Vec<SkillMeta> {
    let response = match gloo_net::http::Request::get("/api/ai/skills")
        .header("Accept", "application/json")
        .send()
        .await
    {
        Ok(response) => response,
        Err(error) => {
            web_sys::console::warn_1(
                &format!("[ai/skills] 技能列表请求失败：{error}").into(),
            );
            return Vec::new();
        }
    };
    if !response.ok() {
        return Vec::new();
    }
    match response.json::<SkillsResponse>().await {
        Ok(body) => body.skills,
        Err(error) => {
            web_sys::console::warn_1(
                &format!("[ai/skills] 技能列表解析失败：{error}").into(),
            );
            Vec::new()
        }
    }
}

/// 技能声明需要的上下文类型（与后端 `SkillContextKey` 一致）。
fn wants(keys: &[String], key: &str) -> bool {
    keys.iter().any(|k| k == key)
}

fn truncate(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        value.to_string()
    } else {
        let mut out: String = value.chars().take(max).collect();
        out.push('…');
        out
    }
}

/// 把实体句柄列表格式化为 `- 名称 | 标签:值 | …` 的行。
async fn collect_entities(
    kind: crate::features::entities::model::EntityKind,
    project_id: &str,
    title: &str,
) -> String {
    let list = match crate::features::entities::repository::list(kind, project_id).await {
        Ok(list) => list,
        Err(_) => return String::new(),
    };
    if list.is_empty() {
        return String::new();
    }
    let total = list.len();
    let limited: Vec<_> = list.into_iter().take(MAX_ITEMS_PER_TYPE).collect();
    let shown = limited.len();
    let lines: Vec<String> = limited
        .iter()
        .map(|entity| {
            let mut parts = vec![format!("- {}", entity.display_name())];
            for (label, value) in entity.detail_rows().into_iter().take(4) {
                if value.trim().is_empty() {
                    continue;
                }
                parts.push(format!("{label}:{}", truncate(value.trim(), 60)));
            }
            parts.join(" | ")
        })
        .collect();
    format!("【{title}】（共 {total} 个，显示 {shown} 个）\n{}", lines.join("\n"))
}

async fn collect_outline(project_id: &str) -> String {
    let nodes = match crate::features::writing::api::list_outline(project_id).await {
        Ok(nodes) => nodes,
        Err(_) => return String::new(),
    };
    if nodes.is_empty() {
        return String::new();
    }
    let total = nodes.len();
    let limited: Vec<_> = nodes.into_iter().take(MAX_ITEMS_PER_TYPE).collect();
    let shown = limited.len();
    let lines: Vec<String> = limited
        .iter()
        .map(|node| {
            let mut parts = vec![format!("- [{}] {}", node.node_type, node.title)];
            if let Some(desc) = node.description.as_deref().filter(|d| !d.trim().is_empty()) {
                parts.push(format!("描述:{}", truncate(desc.trim(), 80)));
            }
            parts.join(" | ")
        })
        .collect();
    format!("【大纲节点】（共 {total} 个，显示 {shown} 个）\n{}", lines.join("\n"))
}

async fn collect_events(project_id: &str) -> String {
    let mut sections: Vec<String> = Vec::new();
    let timeline = crate::features::writing::api::list_timeline(project_id)
        .await
        .unwrap_or_default();
    if !timeline.is_empty() {
        let total = timeline.len();
        let limited: Vec<_> = timeline.iter().take(MAX_ITEMS_PER_TYPE).collect();
        let lines: Vec<String> = limited
            .iter()
            .map(|event| {
                let label = if !event.title.trim().is_empty() {
                    truncate(event.title.trim(), 40)
                } else {
                    event
                        .description
                        .as_deref()
                        .map(|d| truncate(d.trim(), 40))
                        .filter(|d| !d.is_empty())
                        .unwrap_or_else(|| "未命名事件".to_string())
                };
                let chapter = event.chapter.map(|c| format!("第{c}章")).unwrap_or_default();
                format!("  - {chapter}: {label}")
            })
            .collect();
        sections.push(format!(
            "时间线事件（共 {total} 条，显示 {} 条）:\n{}",
            limited.len(),
            lines.join("\n")
        ));
    }
    let story = collect_entities(
        crate::features::entities::model::EntityKind::Events,
        project_id,
        "故事事件",
    )
    .await;
    if !story.is_empty() {
        sections.push(story);
    }
    if sections.is_empty() {
        String::new()
    } else {
        format!("【事件列表】\n{}", sections.join("\n"))
    }
}

/// 按技能的 `contextKeys` 收集上下文文本（无数据 / 无键时返回空串）。
pub async fn build_skill_context(project_id: &str, keys: &[String]) -> String {
    use crate::features::entities::model::EntityKind;

    if project_id.is_empty() || keys.is_empty() {
        return String::new();
    }
    let mut parts: Vec<String> = Vec::new();
    if wants(keys, "characters") {
        parts.push(collect_entities(EntityKind::Characters, project_id, "角色库").await);
    }
    if wants(keys, "foreshadows") {
        parts.push(collect_entities(EntityKind::Foreshadows, project_id, "伏笔列表").await);
    }
    if wants(keys, "outline") {
        parts.push(collect_outline(project_id).await);
    }
    if wants(keys, "locations") {
        parts.push(collect_entities(EntityKind::Locations, project_id, "地点库").await);
    }
    if wants(keys, "items") {
        parts.push(collect_entities(EntityKind::Items, project_id, "物品库").await);
    }
    if wants(keys, "events") {
        parts.push(collect_events(project_id).await);
    }
    let joined = parts
        .into_iter()
        .filter(|part| !part.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    if joined.chars().count() > MAX_EXTRA_CONTEXT_CHARS {
        joined.chars().take(MAX_EXTRA_CONTEXT_CHARS).collect()
    } else {
        joined
    }
}
