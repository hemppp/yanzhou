//! 分析 / 生成类 Agent 的提示词、JSON 解析与结果后处理。
//!
//! 逐字移植自：
//!   - `apps/server/src/ai/agents/consistency-agent.ts`
//!   - `apps/server/src/ai/agents/style-agent.ts`（完整 + simplified）
//!   - `apps/server/src/ai/agents/rhythm-agent.ts`
//!   - `apps/server/src/ai/agents/timeline-analysis-agent.ts`
//!   - `apps/server/src/ai/agents/quick-phrase-agent.ts`
//!   - `apps/server/src/ai/agents/entity-extract-agent.ts`
//!
//! 结果组装严格保持 TS 的 `(x as T) || default` 语义：任何 **truthy** 值原样保留，
//! 只有 falsy（null / false / 0 / "" / 缺失）才回落到默认值。

use novel_ai::{AiClient, ChatMessage, ChatOptions};
use novel_core::AppResult;
use serde::Deserialize;
use serde_json::{json, Value};

// ============================================================
// JS 语义辅助
// ============================================================

/// JavaScript 真值语义（空数组 / 空对象为真）。
pub(crate) fn js_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64().map(|value| value != 0.0).unwrap_or(false),
        Value::String(value) => !value.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// `value || default`
pub(crate) fn js_or(value: Option<&Value>, default: Value) -> Value {
    match value {
        Some(value) if js_truthy(value) => value.clone(),
        _ => default,
    }
}

pub(crate) fn js_string_value(value: &str) -> Value {
    Value::String(value.to_string())
}

/// JS `String.prototype.length`（UTF-16 code unit count）。
fn js_len(text: &str) -> usize {
    text.encode_utf16().count()
}

// ============================================================
// 一致性检查
// ============================================================

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ConsistencyInput {
    pub project_name: String,
    pub characters_json: Option<String>,
    pub items_json: Option<String>,
    pub locations_json: Option<String>,
    pub events_json: Option<String>,
    pub foreshadows_json: Option<String>,
    pub timeline_json: Option<String>,
    pub outline_json: Option<String>,
    pub chapters_summary: Option<String>,
}

const CONSISTENCY_SYSTEM_PROMPT: &str = r#"你是一个小说世界一致性检查专家，专门用于检测小说创作中的逻辑矛盾和不一致之处。你的任务是仔细检查项目中的所有元素，找出潜在的不一致问题，并提供修复建议。

检查范围：
1. 角色一致性：性格、背景、能力是否前后一致
2. 物品一致性：物品的描述、属性、所有权是否前后一致
3. 地点一致性：地点的描述、特征、位置是否前后一致
4. 时间线一致性：事件发生顺序、时间跨度是否合理
5. 伏笔一致性：伏笔的铺设与呼应是否合理
6. 世界观一致性：规则、文化、科技水平是否统一

请只报告实际存在的不一致，不要虚构问题。"#;

const CONSISTENCY_OUTPUT_FORMAT: &str = r#"
请按以下 JSON 格式输出检查结果（只输出 JSON，不要包含其他文字）：

{
  "inconsistencies": [
    {
      "type": "character|item|location|timeline|foreshadow|worldbuilding",
      "description": "string",
      "affectedElements": [
        { "type": "character|item|location|event|foreshadow", "id": "string", "name": "string" }
      ],
      "evidence": ["string"],
      "severity": "low|medium|high",
      "suggestions": ["string"]
    }
  ],
  "overallConsistencyScore": 0.0-1.0,
  "recommendations": ["string"]
}"#;

pub(crate) fn build_consistency_user_prompt(input: &ConsistencyInput) -> String {
    let optional = |value: &Option<String>, label: &str| -> String {
        match value.as_deref().filter(|value| !value.is_empty()) {
            Some(value) => format!("{label}\n{value}\n"),
            None => String::new(),
        }
    };
    let chapters = input
        .chapters_summary
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(|value| format!("章节摘要：\n{value}"))
        .unwrap_or_default();
    [
        "请检查以下项目的整体一致性：".to_string(),
        String::new(),
        format!("项目名称：{}", input.project_name),
        String::new(),
        optional(&input.characters_json, "角色列表："),
        optional(&input.items_json, "物品列表："),
        optional(&input.locations_json, "地点列表："),
        optional(&input.events_json, "事件列表："),
        optional(&input.foreshadows_json, "伏笔列表："),
        optional(&input.timeline_json, "时间线："),
        optional(&input.outline_json, "大纲结构："),
        chapters,
    ]
    .join("\n")
}

fn consistency_messages(input: &ConsistencyInput) -> Vec<ChatMessage> {
    vec![
        ChatMessage::system(CONSISTENCY_SYSTEM_PROMPT),
        ChatMessage::user(format!(
            "{}\n\n{}",
            build_consistency_user_prompt(input),
            CONSISTENCY_OUTPUT_FORMAT
        )),
    ]
}

/// `runConsistencyCheck` 的返回组装。
pub(crate) fn consistency_result(parsed: &Value) -> Value {
    let score = parsed
        .get("overallConsistencyScore")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    json!({
        "inconsistencies": js_or(parsed.get("inconsistencies"), json!([])),
        "overallConsistencyScore": score,
        "recommendations": js_or(parsed.get("recommendations"), json!([])),
    })
}

pub async fn run_consistency_check(
    client: &AiClient,
    input: &ConsistencyInput,
) -> AppResult<Value> {
    let response = client
        .complete_chat(
            consistency_messages(input),
            ChatOptions {
                temperature: Some(0.2),
                max_tokens: Some(8192),
                ..ChatOptions::default()
            },
        )
        .await?;
    let parsed = crate::prompts::parse_agent_json(
        &response.content.unwrap_or_default(),
        "ConsistencyAgent",
    )?;
    Ok(consistency_result(&parsed))
}

// ============================================================
// 风格分析
// ============================================================

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StyleInput {
    pub reference_text: String,
    pub source: Option<String>,
    pub author: Option<String>,
    pub genre: Option<String>,
    pub era: Option<String>,
}

const STYLE_SYSTEM_PROMPT: &str = r#"你是一个文学风格分析专家，专门用于识别和锁定写作风格。你的任务是分析提供的参考文本，提取其独特的写作风格特征，并为后续创作提供风格指导。

分析维度：
1. 句式结构：句子长度、复杂度、节奏
2. 词汇选择：用词偏好、专业术语、方言使用
3. 修辞手法：比喻、拟人、排比等的使用频率和类型
4. 叙事视角：第一人称、第三人称、全知视角等
5. 节奏控制：描述与对话的比例、场景转换速度
6. 情感表达：情感浓度、表达方式（直接/间接）
7. 对话风格：对话的自然度、长度、内容特点
8. 描写风格：细节密度、感官描写、抽象与具象的平衡

请提取这些特征，并为后续创作提供明确的风格指导。"#;

const STYLE_OUTPUT_FORMAT: &str = r#"
请按以下 JSON 格式输出分析结果（只输出 JSON，不要包含其他文字）：

{
  "style": {
    "sentenceStructure": {
      "averageLength": 数字,
      "complexity": "low|medium|high",
      "rhythm": "string",
      "patterns": ["string"]
    },
    "vocabulary": {
      "preferredWords": ["string"],
      "avoidedWords": ["string"],
      "technicalTerms": ["string"],
      "dialectFeatures": ["string"],
      "formalityLevel": "veryFormal|formal|neutral|informal|veryInformal"
    },
    "rhetoric": {
      "metaphors": "rare|common|frequent",
      "similes": "rare|common|frequent",
      "personification": "rare|common|frequent",
      "alliteration": "rare|common|frequent",
      "other": ["string"]
    },
    "narrativePerspective": {
      "type": "firstPerson|thirdPersonLimited|thirdPersonOmniscient|secondPerson",
      "distance": "close|medium|distant",
      "voice": "string"
    },
    "pacing": {
      "descriptionToDialogueRatio": 数字,
      "sceneTransitionSpeed": "slow|medium|fast",
      "actionSequenceLength": "short|medium|long"
    },
    "emotionalExpression": {
      "intensity": "low|medium|high",
      "expressionStyle": "direct|indirect|subtle",
      "emotionalRange": "narrow|medium|wide"
    },
    "dialogue": {
      "naturalness": "low|medium|high",
      "length": "short|medium|long",
      "content": "string",
      "tags": ["string"]
    },
    "description": {
      "detailDensity": "low|medium|high",
      "sensoryFocus": ["visual|auditory|tactile|olfactory|gustatory"],
      "abstractToConcreteRatio": 数字,
      "focus": "string"
    }
  },
  "styleSignature": "string",
  "guidelines": ["string"],
  "warnings": ["string"]
}"#;

pub(crate) fn build_style_user_prompt(input: &StyleInput) -> String {
    [
        "请分析以下参考文本的写作风格：".to_string(),
        String::new(),
        input.reference_text.clone(),
        String::new(),
        "参考文本信息：".to_string(),
        input
            .source
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(|value| format!("- 来源：{value}"))
            .unwrap_or_default(),
        input
            .author
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(|value| format!("- 作者：{value}"))
            .unwrap_or_default(),
        input
            .genre
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(|value| format!("- 体裁：{value}"))
            .unwrap_or_default(),
        input
            .era
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(|value| format!("- 时代背景：{value}"))
            .unwrap_or_default(),
        String::new(),
        "请分析并锁定该文本的写作风格，为后续创作提供指导。".to_string(),
    ]
    .into_iter()
    // TS `.filter(Boolean)`：空字符串（含刻意的空行）全部移除。
    .filter(|line| !line.is_empty())
    .collect::<Vec<_>>()
    .join("\n")
}

fn default_style_profile() -> Value {
    json!({
        "sentenceStructure": {
            "averageLength": 0,
            "complexity": "medium",
            "rhythm": "",
            "patterns": [],
        },
        "vocabulary": {
            "preferredWords": [],
            "avoidedWords": [],
            "technicalTerms": [],
            "dialectFeatures": [],
            "formalityLevel": "neutral",
        },
        "rhetoric": {
            "metaphors": "rare",
            "similes": "rare",
            "personification": "rare",
            "alliteration": "rare",
            "other": [],
        },
        "narrativePerspective": {
            "type": "thirdPersonOmniscient",
            "distance": "medium",
            "voice": "",
        },
        "pacing": {
            "descriptionToDialogueRatio": 0,
            "sceneTransitionSpeed": "medium",
            "actionSequenceLength": "medium",
        },
        "emotionalExpression": {
            "intensity": "medium",
            "expressionStyle": "direct",
            "emotionalRange": "medium",
        },
        "dialogue": {
            "naturalness": "medium",
            "length": "medium",
            "content": "",
            "tags": [],
        },
        "description": {
            "detailDensity": "medium",
            "sensoryFocus": [],
            "abstractToConcreteRatio": 0,
            "focus": "",
        },
    })
}

/// `runStyleAnalysis` 的返回组装（逐字段回落默认值）。
pub(crate) fn style_result(parsed: &Value) -> Value {
    let defaults = default_style_profile();
    let style = parsed
        .get("style")
        .filter(|value| js_truthy(value))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let mut out = serde_json::Map::new();
    if let Some(default_object) = defaults.as_object() {
        for (key, default) in default_object {
            out.insert(key.clone(), js_or(style.get(key), default.clone()));
        }
    }
    json!({
        "style": Value::Object(out),
        "styleSignature": js_or(parsed.get("styleSignature"), js_string_value("")),
        "guidelines": js_or(parsed.get("guidelines"), json!([])),
        "warnings": js_or(parsed.get("warnings"), json!([])),
    })
}

pub async fn run_style_analysis(client: &AiClient, input: &StyleInput) -> AppResult<Value> {
    let response = client
        .complete_chat(
            vec![
                ChatMessage::system(STYLE_SYSTEM_PROMPT),
                ChatMessage::user(format!(
                    "{}\n\n{}",
                    build_style_user_prompt(input),
                    STYLE_OUTPUT_FORMAT
                )),
            ],
            ChatOptions {
                temperature: Some(0.3),
                max_tokens: Some(8192),
                ..ChatOptions::default()
            },
        )
        .await?;
    let parsed =
        crate::prompts::parse_agent_json(&response.content.unwrap_or_default(), "StyleAgent")?;
    Ok(style_result(&parsed))
}

const SIMPLIFIED_STYLE_SYSTEM_PROMPT: &str =
    "你是一个文学风格分析专家。请分析以下文本的写作风格特征。只输出 JSON，不要其他文字。";

pub(crate) fn build_simplified_style_user_prompt(reference_text: &str) -> String {
    format!(
        "{reference_text}\n\n请分析并输出 JSON：\n{{\n  \"sentenceLength\": {{ \"average\": 数字, \"complexity\": \"low|medium|high\", \"rhythm\": \"string\" }},\n  \"perspective\": {{ \"type\": \"string\", \"person\": \"第一人称|第二人称|第三人称有限|第三人称全知\" }},\n  \"dialogueStyle\": {{ \"frequency\": \"low|medium|high\", \"avgLength\": \"short|medium|long\", \"naturalness\": \"string\" }},\n  \"paragraphLength\": {{ \"average\": 数字, \"pattern\": \"short|medium|long|mixed\" }}\n}}"
    )
}

/// `runSimplifiedStyleAnalysis` 的返回组装。
pub(crate) fn simplified_style_result(parsed: &Value) -> Value {
    json!({
        "sentenceLength": js_or(
            parsed.get("sentenceLength"),
            json!({ "average": 0, "complexity": "medium", "rhythm": "" })
        ),
        "perspective": js_or(
            parsed.get("perspective"),
            json!({ "type": "", "person": "第三人称有限" })
        ),
        "dialogueStyle": js_or(
            parsed.get("dialogueStyle"),
            json!({ "frequency": "medium", "avgLength": "medium", "naturalness": "" })
        ),
        "paragraphLength": js_or(
            parsed.get("paragraphLength"),
            json!({ "average": 0, "pattern": "mixed" })
        ),
    })
}

pub async fn run_simplified_style_analysis(
    client: &AiClient,
    reference_text: &str,
) -> AppResult<Value> {
    let response = client
        .complete_chat(
            vec![
                ChatMessage::system(SIMPLIFIED_STYLE_SYSTEM_PROMPT),
                ChatMessage::user(build_simplified_style_user_prompt(reference_text)),
            ],
            ChatOptions {
                temperature: Some(0.3),
                // 推理模型需要思维链预算；2048 会造成正文空串（假绿）。
                max_tokens: Some(8192),
                ..ChatOptions::default()
            },
        )
        .await?;
    let parsed =
        crate::prompts::parse_agent_json(&response.content.unwrap_or_default(), "StyleAgent")?;
    Ok(simplified_style_result(&parsed))
}

// ============================================================
// 节奏分析
// ============================================================

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RhythmInput {
    pub text: String,
    pub chapter_title: Option<String>,
}

const RHYTHM_SYSTEM_PROMPT: &str = r#"你是一个小说节奏分析专家。你的任务是分析给定章节文本的节奏特征，识别以下四类节奏标记：

- breath（呼吸点）：长句结束后的换气位置，通常出现在句号、问号、感叹号之后，且前句较长（>40字）。
- pause（停顿）：省略号、破折号、密集逗号造成的留白或转折。
- dip（情绪低谷）：出现否定、消极、绝望、悲伤等情绪词的段落起点。
- surge（情绪高涨）：出现希望、胜利、爆发、觉醒等积极或激烈词的段落起点。

请严格按 JSON 输出，不要包含其他文字。position 字段必须是该标记在原文中的字符偏移（从 0 开始）。intensity 取 0-1 之间的小数。summary 字段返回一句话整体节奏点评。"#;

pub(crate) fn build_rhythm_user_prompt(input: &RhythmInput) -> String {
    [
        input
            .chapter_title
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(|value| format!("章节标题：{value}"))
            .unwrap_or_default(),
        "章节正文：".to_string(),
        input.text.clone(),
        String::new(),
        "请分析并输出 JSON：".to_string(),
        "{".to_string(),
        "  \"marks\": [".to_string(),
        "    { \"type\": \"breath|pause|dip|surge\", \"position\": 数字, \"label\": \"string\", \"intensity\": 0.0-1.0 }"
            .to_string(),
        "  ],".to_string(),
        "  \"summary\": \"string\"".to_string(),
        "}".to_string(),
    ]
    .into_iter()
    .filter(|line| !line.is_empty())
    .collect::<Vec<_>>()
    .join("\n")
}

/// `runRhythmAnalysis` 的返回组装（逐条过滤非法 mark）。
pub(crate) fn rhythm_result(parsed: &Value) -> Value {
    let mut marks = Vec::new();
    if let Some(items) = parsed.get("marks").and_then(Value::as_array) {
        for item in items {
            let Some(obj) = item.as_object() else {
                continue;
            };
            let Some(mark_type) = obj.get("type").and_then(Value::as_str) else {
                continue;
            };
            if !matches!(mark_type, "breath" | "pause" | "dip" | "surge") {
                continue;
            }
            let position = obj
                .get("position")
                .and_then(Value::as_f64)
                .map(|value| value.floor().max(0.0) as i64)
                .unwrap_or(0);
            let label = obj
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let intensity = obj
                .get("intensity")
                .and_then(Value::as_f64)
                .map(|value| value.clamp(0.0, 1.0))
                .unwrap_or(0.0);
            marks.push(json!({
                "type": mark_type,
                "position": position,
                "label": label,
                "intensity": intensity,
            }));
        }
    }
    let summary = parsed
        .get("summary")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    json!({ "marks": marks, "summary": summary })
}

pub async fn run_rhythm_analysis(client: &AiClient, input: &RhythmInput) -> AppResult<Value> {
    let response = client
        .complete_chat(
            vec![
                ChatMessage::system(RHYTHM_SYSTEM_PROMPT),
                ChatMessage::user(build_rhythm_user_prompt(input)),
            ],
            ChatOptions {
                temperature: Some(0.3),
                max_tokens: Some(8192),
                ..ChatOptions::default()
            },
        )
        .await?;
    let parsed =
        crate::prompts::parse_agent_json(&response.content.unwrap_or_default(), "RhythmAgent")?;
    Ok(rhythm_result(&parsed))
}

// ============================================================
// 时间线分析
// ============================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimelineEventType {
    Event,
    Foreshadow,
    StateChange,
}

// `id` / `description` / `color` 是 TS 输入形状的一部分，prompt 不消费但它们必须可反序列化。
#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineEventInput {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub chapter: Option<i64>,
    #[serde(rename = "type")]
    pub event_type: TimelineEventType,
    #[serde(default)]
    pub character_ids: Option<Vec<String>>,
    pub order: i64,
    #[serde(default)]
    pub color: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
pub struct TimelineCharacterInput {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub color: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TimelineAnalysisInput {
    pub events: Vec<TimelineEventInput>,
    pub characters: Option<Vec<TimelineCharacterInput>>,
    pub project_name: Option<String>,
}

const TIMELINE_SYSTEM_PROMPT: &str = r#"你是一个专业的小说情节分析助手。你的任务是分析时间线事件，识别事件之间的因果关系、时间顺序和伏笔关联，生成结构化的流程图数据。

分析原则：
1. 识别事件之间的因果关系（A导致B）
2. 识别时间顺序关系（A发生在B之前）
3. 识别伏笔与回收的关系（foreshadow类型的事件与后续事件的关联）
4. 识别状态变化事件的触发条件和结果
5. 保持分析的逻辑清晰和合理性

输出格式要求：
- 返回 JSON 格式数据
- nodes 数组包含所有事件节点
- edges 数组包含节点之间的关系
- summary 提供整体情节分析摘要
- insights 提供深入的情节洞察

请仔细分析以下时间线事件，生成完整的流程图数据。"#;

const TIMELINE_OUTPUT_FORMAT: &str = r#"
请按以下 JSON 格式输出（只输出 JSON，不要包含其他文字）：

{
  "nodes": [
    {
      "id": "事件ID",
      "title": "事件标题",
      "type": "event|foreshadow|state_change|chapter",
      "chapter": 章节号（如果有关联）,
      "description": "事件描述（可选）",
      "characterNames": ["涉及角色名"],
      "color": "颜色代码",
      "x": 水平位置（0-1000）,
      "y": 垂直位置（0-800）
    }
  ],
  "edges": [
    {
      "id": "边ID",
      "source": "源节点ID",
      "target": "目标节点ID",
      "label": "关系标签（可选）",
      "type": "causal|sequence|foreshadow"
    }
  ],
  "summary": "整体情节分析摘要（100字以内）",
  "insights": ["洞察1", "洞察2", "洞察3"]
}"#;

pub(crate) fn build_timeline_user_message(input: &TimelineAnalysisInput) -> String {
    let events_desc = input
        .events
        .iter()
        .map(|event| {
            let chapter_part = event
                .chapter
                .map(|chapter| format!("（第{chapter}章）"))
                .unwrap_or_default();
            let type_part = match event.event_type {
                TimelineEventType::Foreshadow => "[伏笔]",
                TimelineEventType::StateChange => "[状态变化]",
                TimelineEventType::Event => "[事件]",
            };
            let chars_part = match &event.character_ids {
                Some(ids) if !ids.is_empty() => {
                    format!(" | 涉及角色: {}", ids.join(", "))
                }
                _ => String::new(),
            };
            format!("{type_part} {}{chapter_part}{chars_part}", event.title)
        })
        .collect::<Vec<_>>()
        .join("\n");

    let chars_desc = match &input.characters {
        Some(characters) if !characters.is_empty() => format!(
            "\n\n【角色列表】\n{}",
            characters
                .iter()
                .map(|character| format!("{}: {}", character.id, character.name))
                .collect::<Vec<_>>()
                .join("\n")
        ),
        _ => String::new(),
    };

    ["【时间线事件】", events_desc.as_str(), chars_desc.as_str(), TIMELINE_OUTPUT_FORMAT]
        .join("\n")
}

/// `runTimelineAnalysis` 的返回组装。
pub(crate) fn timeline_result(parsed: &Value) -> Value {
    json!({
        "nodes": js_or(parsed.get("nodes"), json!([])),
        "edges": js_or(parsed.get("edges"), json!([])),
        "summary": js_or(parsed.get("summary"), js_string_value("")),
        "insights": js_or(parsed.get("insights"), json!([])),
    })
}

pub async fn run_timeline_analysis(
    client: &AiClient,
    input: &TimelineAnalysisInput,
) -> AppResult<Value> {
    let response = client
        .complete_chat(
            vec![
                ChatMessage::system(TIMELINE_SYSTEM_PROMPT),
                ChatMessage::user(build_timeline_user_message(input)),
            ],
            ChatOptions {
                temperature: Some(0.6),
                max_tokens: Some(8192),
                ..ChatOptions::default()
            },
        )
        .await?;
    let parsed = crate::prompts::parse_agent_json(
        &response.content.unwrap_or_default(),
        "TimelineAnalysisAgent",
    )?;
    Ok(timeline_result(&parsed))
}

// ============================================================
// 快捷短语提取
// ============================================================

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QuickPhraseInput {
    pub content: String,
    pub characters: Option<String>,
}

const QUICK_PHRASE_SYSTEM_PROMPT: &str = r#"你是一个网文写作助手，负责从小说章节内容中提取最常用的快捷短语，方便作者快速插入到正文中。

你需要提取以下类型的常用短语：
1. 主角名字及其别名（最重要，出现频率最高的角色名）
2. 重要配角名字
3. 常用地点名
4. 高频出现的标志性物品/法宝名
5. 反复出现的动作/神态描写短语（如"微微一笑"、"眉头微皱"等）
6. 标志性的口头禅/对话短句

要求：
- 短语要简洁实用，长度控制在2-15个字
- 优先提取出现频率高的
- 提取6-10个最常用的
- 按重要程度排序（最重要的放前面）
- 只返回短语本身，不要解释或说明"#;

const QUICK_PHRASE_OUTPUT_FORMAT: &str = r#"
输出格式要求：返回纯JSON数组，不要任何额外文字、不要Markdown代码块包裹。
示例输出：
["周粥", "粥粥", "林墨", "青云宗", "微微一笑", "眉头微皱", "传音道"]"#;

pub(crate) fn build_quick_phrase_user_prompt(input: &QuickPhraseInput) -> String {
    let characters = input
        .characters
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(|value| format!("已知角色（供参考）：{value}\n\n"))
        .unwrap_or_default();
    // JS `content.slice(0, 4000)` 按 UTF-16 code unit；这里按字符近似。
    let content: String = input.content.chars().take(4000).collect();
    format!(
        "请从以下小说章节内容中提取最常用的快捷短语：\n\n{characters}章节内容：\n---\n{content}\n---\n\n请提取6-10个最常用的快捷短语，按重要程度排序。"
    )
}

/// `runQuickPhraseExtract` 的返回组装。
pub(crate) fn quick_phrase_result(parsed: &Value) -> Value {
    let mut suggestions: Vec<String> = Vec::new();
    if let Some(items) = parsed.as_array() {
        suggestions = items
            .iter()
            .filter_map(Value::as_str)
            .filter(|value| {
                let length = js_len(value);
                (2..=20).contains(&length)
            })
            .map(ToString::to_string)
            .collect();
    } else if let Some(items) = parsed.get("suggestions").and_then(Value::as_array) {
        // TS 这里直接 `as string[]`，不做元素过滤。
        let mut values = items.clone();
        values.truncate(10);
        return json!({ "suggestions": values });
    }
    suggestions.truncate(10);
    json!({ "suggestions": suggestions })
}

pub async fn run_quick_phrase_extract(
    client: &AiClient,
    input: &QuickPhraseInput,
) -> AppResult<Value> {
    let messages = vec![
        ChatMessage::system(QUICK_PHRASE_SYSTEM_PROMPT),
        ChatMessage::user(format!(
            "{}\n\n{}",
            build_quick_phrase_user_prompt(input),
            QUICK_PHRASE_OUTPUT_FORMAT
        )),
    ];
    // TS 在 Agent 内部吞掉调用 / 解析失败，返回空结果。
    let response = match client
        .complete_chat(
            messages,
            ChatOptions {
                temperature: Some(0.3),
                max_tokens: Some(2048),
                ..ChatOptions::default()
            },
        )
        .await
    {
        Ok(response) => response,
        Err(error) => {
            tracing::debug!(error = %error, "[QuickPhraseAgent] AI 调用失败，返回空结果");
            return Ok(json!({ "suggestions": [] }));
        }
    };
    match crate::prompts::parse_agent_json(
        &response.content.unwrap_or_default(),
        "QuickPhraseAgent",
    ) {
        Ok(parsed) => Ok(quick_phrase_result(&parsed)),
        Err(error) => {
            tracing::debug!(error = %error, "[QuickPhraseAgent] JSON 解析失败，返回空结果");
            Ok(json!({ "suggestions": [] }))
        }
    }
}

// ============================================================
// 实体提取
// ============================================================

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ExtractInput {
    pub text: String,
    pub entity_type: Option<String>,
    pub existing_entities: Option<String>,
}

const EXTRACT_SYSTEM_PROMPT: &str = r#"你是一个专业的文学分析助手，擅长从小说文本中识别和提取实体（角色、物品、地点）。
你的任务是从给定的文本中准确提取所有提及到的实体，并给出简要描述。

规则：
- 只提取明确在文本中出现或有强烈暗示的实体
- 为每个实体提供简短描述（一句话）
- 置信度 0.0-1.0，表示该实体在文本中的确定性
- 不要凭空创造文本中不存在的实体
- 如果某个实体的类型不确定，选择最可能的一个
- 严格遵循 JSON 格式输出"#;

pub(crate) fn build_extract_user_prompt(input: &ExtractInput) -> String {
    let type_hint = match input.entity_type.as_deref().filter(|value| !value.is_empty()) {
        Some(entity_type) => format!("\n只提取类型为 \"{entity_type}\" 的实体。"),
        None => "\n提取所有类型的实体（角色、物品、地点）。".to_string(),
    };
    let existing_hint = input
        .existing_entities
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(|value| format!("\n\n已有的实体列表（用于参考和避免重复）：\n{value}"))
        .unwrap_or_default();

    [
        "请从以下文本中提取实体：".to_string(),
        String::new(),
        type_hint,
        String::new(),
        "=== 待分析文本 ===".to_string(),
        input.text.clone(),
        "=== 文本结束 ===".to_string(),
        existing_hint,
        String::new(),
        "请按以下 JSON 格式输出（只输出 JSON）：".to_string(),
        "{ \"entities\": [".to_string(),
        "  { \"name\": \"实体名\", \"type\": \"character|item|location\", \"description\": \"简短描述\", \"confidence\": 0.9 },"
            .to_string(),
        "  ...".to_string(),
        "] }".to_string(),
    ]
    .into_iter()
    .filter(|line| !line.is_empty())
    .collect::<Vec<_>>()
    .join("\n")
}

/// 复刻 `Number(value) || 0.5` 后再 clamp 到 [0,1]。
fn extract_confidence(value: Option<&Value>) -> f64 {
    let number = match value {
        Some(Value::Number(number)) => number.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(text)) => text.trim().parse::<f64>().unwrap_or(f64::NAN),
        Some(Value::Bool(value)) => {
            if *value {
                1.0
            } else {
                0.0
            }
        }
        Some(Value::Null) => 0.0,
        _ => f64::NAN,
    };
    // JS: NaN || 0.5 → 0.5；0 || 0.5 → 0.5。
    let number = if number.is_nan() || number == 0.0 {
        0.5
    } else {
        number
    };
    number.clamp(0.0, 1.0)
}

/// `runExtract` 的返回组装（过滤非法实体）。
pub(crate) fn extract_result(parsed: &Value) -> Value {
    let mut entities = Vec::new();
    if let Some(items) = parsed.get("entities").and_then(Value::as_array) {
        for item in items {
            let Some(obj) = item.as_object() else {
                continue;
            };
            let Some(name) = obj.get("name").and_then(Value::as_str) else {
                continue;
            };
            let Some(entity_type) = obj.get("type").and_then(Value::as_str) else {
                continue;
            };
            if !matches!(entity_type, "character" | "item" | "location") {
                continue;
            }
            entities.push(json!({
                "name": name,
                "type": entity_type,
                "description": js_or(obj.get("description"), js_string_value("")),
                "confidence": extract_confidence(obj.get("confidence")),
            }));
        }
    }
    json!({ "entities": entities })
}

pub async fn run_extract(client: &AiClient, input: &ExtractInput) -> AppResult<Value> {
    let response = client
        .complete_chat(
            vec![
                ChatMessage::system(EXTRACT_SYSTEM_PROMPT),
                ChatMessage::user(build_extract_user_prompt(input)),
            ],
            ChatOptions {
                temperature: Some(0.2),
                max_tokens: Some(8192),
                ..ChatOptions::default()
            },
        )
        .await?;
    let parsed =
        crate::prompts::parse_agent_json(&response.content.unwrap_or_default(), "ExtractAgent")?;
    Ok(extract_result(&parsed))
}

// ============================================================
// 单元测试
// ============================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consistency_prompt_matches_ts_lines() {
        let input = ConsistencyInput {
            project_name: "测试".to_string(),
            characters_json: Some("[{\"name\":\"A\"}]".to_string()),
            ..ConsistencyInput::default()
        };
        let prompt = build_consistency_user_prompt(&input);
        assert!(prompt.starts_with("请检查以下项目的整体一致性：\n\n项目名称：测试\n\n角色列表：\n"));
        // 未提供的小节不出现。
        assert!(!prompt.contains("物品列表："));
        assert!(!prompt.contains("章节摘要："));

        // 空字符串在 TS 中为 falsy，不应产生空小节。
        let input = ConsistencyInput {
            project_name: "p".to_string(),
            characters_json: Some(String::new()),
            chapters_summary: Some(String::new()),
            ..ConsistencyInput::default()
        };
        let prompt = build_consistency_user_prompt(&input);
        assert!(!prompt.contains("角色列表："));
        assert!(!prompt.contains("章节摘要："));
    }

    #[test]
    fn consistency_degrades_on_bad_payload() {
        let result = consistency_result(&json!({}));
        assert_eq!(result["inconsistencies"], json!([]));
        assert_eq!(result["recommendations"], json!([]));
        assert_eq!(result["overallConsistencyScore"], json!(0.0));
    }

    #[test]
    fn consistency_keeps_truthy_values() {
        let result = consistency_result(&json!({
            "inconsistencies": [{"type":"character"}],
            "overallConsistencyScore": 0.75,
            "recommendations": ["a"],
        }));
        assert_eq!(result["inconsistencies"][0]["type"], "character");
        assert_eq!(result["overallConsistencyScore"], 0.75);
    }

    #[test]
    fn style_prompt_filters_blank_lines_like_js_filter() {
        let prompt = build_style_user_prompt(&StyleInput {
            reference_text: "正文".to_string(),
            ..StyleInput::default()
        });
        assert_eq!(
            prompt,
            "请分析以下参考文本的写作风格：\n正文\n参考文本信息：\n请分析并锁定该文本的写作风格，为后续创作提供指导。"
        );

        // 空字符串来源等同未提供。
        let prompt = build_style_user_prompt(&StyleInput {
            reference_text: "正文".to_string(),
            source: Some(String::new()),
            ..StyleInput::default()
        });
        assert!(!prompt.contains("来源："));
    }

    #[test]
    fn style_result_fills_nested_defaults() {
        let result = style_result(&json!({ "style": {}, "styleSignature": "" }));
        assert_eq!(result["style"]["sentenceStructure"]["complexity"], "medium");
        assert_eq!(result["style"]["vocabulary"]["formalityLevel"], "neutral");
        assert_eq!(result["style"]["narrativePerspective"]["type"], "thirdPersonOmniscient");
        assert_eq!(result["styleSignature"], "");
        assert_eq!(result["guidelines"], json!([]));
    }

    #[test]
    fn style_result_keeps_partial_sections() {
        let result = style_result(&json!({
            "style": { "pacing": { "sceneTransitionSpeed": "fast" } },
            "styleSignature": "签名",
            "guidelines": ["g"],
            "warnings": ["w"],
        }));
        assert_eq!(result["style"]["pacing"]["sceneTransitionSpeed"], "fast");
        // TS 对已存在的 section 原样保留，不再补内部字段。
        assert!(result["style"]["pacing"]["descriptionToDialogueRatio"].is_null());
        assert_eq!(result["styleSignature"], "签名");
    }

    #[test]
    fn simplified_style_result_defaults() {
        let result = simplified_style_result(&json!({}));
        assert_eq!(result["sentenceLength"]["average"], 0);
        assert_eq!(result["perspective"]["person"], "第三人称有限");
        assert_eq!(result["dialogueStyle"]["frequency"], "medium");
        assert_eq!(result["paragraphLength"]["pattern"], "mixed");
    }

    #[test]
    fn rhythm_prompt_omits_missing_title() {
        let prompt = build_rhythm_user_prompt(&RhythmInput {
            text: "正文".to_string(),
            chapter_title: None,
        });
        assert!(prompt.starts_with("章节正文：\n正文\n请分析并输出 JSON："));
        assert!(!prompt.contains("章节标题："));
    }

    #[test]
    fn rhythm_filters_and_clamps_marks() {
        let result = rhythm_result(&json!({
            "marks": [
                { "type": "breath", "position": 12.9, "label": "换气", "intensity": 1.5 },
                { "type": "unknown", "position": 1 },
                { "type": "pause", "position": -3, "intensity": -1 },
                "bad",
            ],
            "summary": "平稳",
        }));
        assert_eq!(result["marks"].as_array().unwrap().len(), 2);
        assert_eq!(result["marks"][0]["position"], 12);
        assert_eq!(result["marks"][0]["intensity"], 1.0);
        assert_eq!(result["marks"][1]["position"], 0);
        assert_eq!(result["marks"][1]["intensity"], 0.0);
        assert_eq!(result["summary"], "平稳");
    }

    #[test]
    fn timeline_prompt_formats_events() {
        let input = TimelineAnalysisInput {
            events: vec![TimelineEventInput {
                id: "e1".to_string(),
                title: "开局".to_string(),
                description: None,
                chapter: Some(3),
                event_type: TimelineEventType::Foreshadow,
                character_ids: Some(vec!["c1".to_string(), "c2".to_string()]),
                order: 0,
                color: None,
            }],
            characters: Some(vec![TimelineCharacterInput {
                id: "c1".to_string(),
                name: "林墨".to_string(),
                color: None,
            }]),
            project_name: None,
        };
        let message = build_timeline_user_message(&input);
        assert!(message.starts_with("【时间线事件】\n[伏笔] 开局（第3章） | 涉及角色: c1, c2\n"));
        assert!(message.contains("【角色列表】\nc1: 林墨"));
        assert!(message.contains("\"nodes\": ["));
    }

    #[test]
    fn timeline_result_defaults() {
        let result = timeline_result(&json!({}));
        assert_eq!(result["nodes"], json!([]));
        assert_eq!(result["edges"], json!([]));
        assert_eq!(result["summary"], "");
        assert_eq!(result["insights"], json!([]));
    }

    #[test]
    fn quick_phrase_filters_and_caps() {
        let result = quick_phrase_result(&json!([
            "林墨", "a", "青云宗", "这是一个超过二十个字符的短语用来测试过滤逻辑",
            "微微一笑", "眉头微皱", "传音道", "周粥", "粥粥", "地点", "物品", "口头禅"
        ]));
        let suggestions = result["suggestions"].as_array().unwrap();
        assert_eq!(suggestions.len(), 10);
        assert_eq!(suggestions[0], "林墨");
        assert!(!suggestions.iter().any(|item| item == "a"));
    }

    #[test]
    fn quick_phrase_accepts_object_shape() {
        let result = quick_phrase_result(&json!({ "suggestions": ["甲", "乙"] }));
        assert_eq!(result["suggestions"], json!(["甲", "乙"]));
    }

    #[test]
    fn extract_filters_and_normalizes_confidence() {
        let result = extract_result(&json!({
            "entities": [
                { "name": "林墨", "type": "character", "description": "主角", "confidence": 1.7 },
                { "name": "剑", "type": "item", "confidence": "0.9" },
                { "name": "坏", "type": "weapon" },
                { "type": "character" },
                "bad",
            ],
        }));
        let entities = result["entities"].as_array().unwrap();
        assert_eq!(entities.len(), 2);
        assert_eq!(entities[0]["confidence"], 1.0);
        assert_eq!(entities[1]["confidence"], 0.9);
        assert_eq!(entities[1]["description"], "");
    }

    #[test]
    fn extract_confidence_matches_number_or_half() {
        assert_eq!(extract_confidence(Some(&json!(0))), 0.5);
        assert_eq!(extract_confidence(Some(&json!(null))), 0.5);
        assert_eq!(extract_confidence(Some(&json!("abc"))), 0.5);
        assert_eq!(extract_confidence(Some(&json!(-2))), 0.0);
    }

    #[test]
    fn js_or_keeps_arrays_and_drops_falsy() {
        assert_eq!(js_or(Some(&json!([])), json!("x")), json!([]));
        assert_eq!(js_or(Some(&json!("")), json!("x")), json!("x"));
        assert_eq!(js_or(Some(&json!(0)), json!("x")), json!("x"));
    }
}
