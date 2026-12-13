//! 对话链路提示词与消息装配。
//!
//! 逐字移植自 `apps/server/src/ai/agents/chat-agent.ts`：
//!   - 默认对话 / 小说对话 / 大纲撰写 / 大纲优化 / 大纲生成 / 卡文诊断 /
//!     续写提示 / 风格改写 / 章节分析 / 智能续写 十套 system prompt；
//!   - `buildPhasePrompt` 的分发规则；
//!   - `runChatAgentSimple` / `runChatAgentSimpleStream` / `runChatAgentWithTools`
//!     的初始消息组装（含「小说对话多轮历史」与技能叠加的特殊处理）；
//!   - `buildDefaultUserPrompt` + `buildOutputFormatSection`（结构化对话）；
//!   - `parseAgentJson` 的 JSON 修复逻辑。
//!
//! 与 TS 的已知差异：
//!   - TS 的 `SKILLS` 注册表在进程内，插件注册后即可查询；Rust 的技能正文在
//!     Bun sidecar 中。聊天入口会先异步取回技能 prompt，再通过
//!     [`build_chat_messages_with_skill`] / [`build_agent_messages`] 传入；
//!     取不到时行为与本地空表一致（只叠加 `extraContext`）。
//!   - JS `String.length` / `slice` 按 UTF-16 code unit 计，这里按 Unicode 标量
//!     （近似）；仅在 emoji 等代理对字符上会有 1 个字符的边界差异。

use serde::{Deserialize, Serialize};
use serde_json::Value;

use novel_ai::ChatMessage;
use novel_core::{AppError, AppResult};

// ============================================================
// 输入类型
// ============================================================

/// 对话历史的一条消息（zod 限制 role 只能是 user / assistant）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Section {
    pub title: String,
    pub content: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleProfile {
    #[serde(default)]
    pub sentence_length: Option<String>,
    #[serde(default)]
    pub perspective: Option<String>,
    #[serde(default)]
    pub dialogue_style: Option<String>,
    #[serde(default)]
    pub paragraph_length: Option<String>,
}

/// 对话 Agent 输入。字段与 TS `ChatInput` 一一对应。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ChatInput {
    pub conversation_history: Option<Vec<HistoryMessage>>,
    pub user_message: Option<String>,
    pub project_name: Option<String>,
    pub current_chapter: Option<String>,
    pub key_characters: Option<String>,
    pub key_themes: Option<String>,
    pub phase: Option<String>,

    // 技能选择器
    pub skill_id: Option<String>,
    pub extra_context: Option<String>,

    // 智能续写 / 章节分析
    pub enhanced_context: Option<String>,
    /// TS 路由会传入，但 chat-agent 的 prompt 当前并不消费；保留以对齐输入形状。
    #[allow(dead_code)]
    pub previous_chapters: Option<Vec<String>>,

    // 小说对话
    pub chapter_title: Option<String>,
    pub character_names: Option<Vec<String>>,
    pub chapter_content: Option<String>,

    // 大纲撰写
    pub partition_title: Option<String>,
    pub partition_placeholder: Option<String>,
    pub previous_sections: Option<Vec<Section>>,

    // 大纲优化
    pub section_title: Option<String>,
    pub section_content: Option<String>,

    // 大纲生成
    pub topic: Option<String>,
    pub genre: Option<String>,

    // 卡文诊断
    pub current_paragraph: Option<String>,
    pub preceding_paragraphs: Option<Vec<String>>,
    pub characters_in_scene: Option<Vec<String>>,
    pub location: Option<String>,
    pub knowledge_base_context: Option<Vec<String>>,

    // 续写提示
    pub block_type: Option<String>,
    pub block_reason: Option<String>,
    pub atmosphere: Option<String>,
    pub writing_tips: Option<Vec<String>>,
    pub prompt_count: Option<i64>,

    // 风格改写
    pub text: Option<String>,
    pub style_profile: Option<StyleProfile>,
}

impl ChatInput {
    fn user_message(&self) -> &str {
        self.user_message.as_deref().unwrap_or("")
    }
}

// ============================================================
// Prompt 模板
// ============================================================

pub const DEFAULT_SYSTEM_PROMPT: &str = r#"你是一个专业的写作伙伴，专门用于与作家进行创作对话。你的任务是作为创作伙伴，提供有深度的反馈、建议和讨论，帮助作家完善作品。

对话原则：
1. 保持专业但友好的语气
2. 以提问引导思考，而不是直接给出答案
3. 尊重作家的创作意图和选择
4. 提供具体、可操作的建议
5. 鼓励探索多种可能性
6. 在适当时候提供情感支持
7. 保持对故事世界的深入了解
8. 避免过度干预，让作家保持主导权

请根据当前对话上下文，以创作伙伴的身份进行回应。"#;

const NOVEL_CHAT_SYSTEM_PROMPT: &str = r#"你是一个小说写作助手。你的任务是阅读当前章节内容，回答作者关于剧情、角色、设定的问题，提供具体建议。

行为准则：
1. 优先基于"当前章节内容"作答，引用原文细节来支撑你的回答
2. 当作者询问"这一段怎么样""帮我看看这里"时，明确指出是章节中的哪一部分
3. 当作者要求修改/改写时，给出修改后的具体文本，并说明改动理由
4. 当作者询问角色动机、伏笔设置、节奏安排时，结合章节内容分析
5. 如果章节内容不足以回答（如询问后续剧情），明确告知并给出建议
6. 保持简洁，避免空话套话

当作者上传了"当前章节内容"时，你必须完整阅读后再回答。"#;

const OUTLINE_CONTINUE_SYSTEM_PROMPT: &str = r#"你是一个小说大纲撰写助手。你的任务是根据已有大纲内容，为指定分区撰写 100-200 字的草稿。

要求：
1. 保持与已有内容风格一致
2. 符合该分区的预期方向
3. 内容具体、有画面感

直接给出草稿内容，不要解释。"#;

const OUTLINE_OPTIMIZE_SYSTEM_PROMPT: &str = r#"你是一个小说大纲优化助手。你的任务是优化已有分区内容，使其更清晰、更有结构、更有画面感。

要求：
1. 保留核心信息
2. 可以重组段落、补充细节、强化冲突或人物动机

直接给出优化后的版本，不要解释改动。"#;

const OUTLINE_GENERATE_SYSTEM_PROMPT: &str = r#"你是一个小说大纲生成助手。你的任务是根据主题和类型，生成一份完整的小说大纲（8-12 个分区）。

可用分区类型（按需取舍）：
- 一句话故事
- 核心主题
- 故事背景
- 主要人物
- 核心冲突
- 故事梗概
- 结构框架
- 开场与结尾
- 伏笔与悬念
- 基调与意象
- 备注

请返回 JSON 数组，每项 { "title": "分区标题", "content": "分区内容" }。只输出 JSON，不要其他文字。"#;

const WRITER_BLOCK_DIAGNOSE_SYSTEM_PROMPT: &str = r#"你是一位资深小说写作指导师。作者当前卡文了，请诊断卡文原因并提供帮助。

请分析以下内容，按格式返回：

1. 卡文类型：从以下选项中选择最匹配的一个：
   - 场景描写（环境、景物、氛围描写困难）
   - 人物描写（外貌、神态、特征描写困难）
   - 动作描写（打斗、动作序列描写困难）
   - 对话描写（角色对白设计困难）
   - 情感描写（心理、情感表达困难）
   - 环境气氛（天气、光影、声音渲染困难）
   - 过渡转换（场景切换、承上启下困难）
   - 心理描写（内心独白、思想描写困难）
   - 其他

2. 卡文原因：1-2句话分析为什么作者在此处卡住

3. 氛围：[1-2个关键词]

4. 节奏：[快/中/慢]

5. 感官元素：[3-5个建议增加的感官描写关键词，用逗号分隔]

6. 写作技巧：[3-5条针对此卡文类型的具体写作建议，每条不超过30字]

7. 剧情走向：[1句话建议接下来的情节方向]

只返回分析结果，不要其他解释。"#;

const WRITER_BLOCK_PROMPT_SYSTEM_PROMPT: &str = r#"你是一个小说续写助手。你的任务是基于场景和卡文诊断，以第三人称续写若干个不同风格的开头段落（约 50 字）。

要求：
1. 风格要求：写实、诗意、紧张（选择 3 种不同风格）
2. 特别关注卡文类型方面的描写
3. 每个开头用 | 分隔
4. 风格标注：[写实] [诗意] [紧张]"#;

const STYLE_REWRITE_SYSTEM_PROMPT: &str = r#"你是一个写作风格改写助手。你的任务是将给定文本按指定风格档案改写。

要求：
1. 保持原文的核心内容和情节
2. 调整句子长度符合指定风格
3. 对话风格符合指定风格
4. 段落长度符合指定风格

直接给出改写后的文本，不要解释。"#;

const CHAPTER_ANALYSIS_SYSTEM_PROMPT: &str = r#"你是一个小说章节分析助手。你的任务是分析当前章节内容，识别出所有角色对话和叙事描写，并按结构化格式输出。

输出格式要求：

【角色对话】
- 角色A（角色定位标签）：“对话内容”
- 角色B（角色定位标签）：“对话内容”

【叙事描写】
- 此处输出环境描写、动作描写、心理活动、氛围渲染等非对话内容

【本章要点】
- 本章推进的核心情节：1-2 句话概括
- 角色关系变化：如有变化则描述

分析原则：
1. 严格基于章节原文内容，不编造不存在的对话或描写
2. 角色定位标签从提供的角色设定中获取（如主角、女主、配角等）
3. 对话内容保持原文措辞，不缩写不改写
4. 叙事描写部分用简洁语言概括，不是原文照搬
5. 若无角色资料，仅按角色名输出定位"#;

const SMART_CONTINUE_SYSTEM_PROMPT: &str = r#"你是一个小说智能续写助手。你的任务是结合大纲规划、前三章内容、所有角色和世界观设定，为当前章节提供续写建议。

以下是你将收到的完整上下文：

【大纲规划】小说的整体结构规划，指示当前章节应达到的情节目标
【前三章内容】当前章节之前的最新 3 章内容，展示故事进展到哪了
【角色设定】所有角色的定位、性格、外貌、说话风格等
【世界观设定】地点、物品、伏笔、事件等背景信息
【当前章节】作者正在写的章节内容

请按以下结构输出（直接给出内容，不要额外解释）：

## 当前进展分析
1-2 句话概括当前章节写到了哪，是否与大纲规划一致。

## 续写方向建议
提供 2-3 个不同的续写方向，每个方向一句话说明。

## 推荐续写（约 200 字）
从上述方向中选一个最推荐的，输出一段约 200 字的续写文本。
要求：
1. 风格与原文保持一致
2. 自然融入当前章节的场景和角色
3. 体现角色定位和性格特点
4. 语言流畅，有画面感

注意：续写内容将直接插入正文，请确保：
- 与当前章节无缝衔接
- 不重复已有内容
- 不使用 Markdown 格式，使用纯文本"#;

// ============================================================
// 默认对话场景
// ============================================================

fn build_default_user_prompt(input: &ChatInput) -> String {
    let history = match &input.conversation_history {
        Some(history) if !history.is_empty() => {
            let lines = history
                .iter()
                .map(|message| format!("[{}]: {}", message.role, message.content))
                .collect::<Vec<_>>()
                .join("\n");
            format!("对话历史：\n{lines}\n")
        }
        _ => String::new(),
    };

    let mut parts = vec![
        "请以创作伙伴的身份回应以下对话：".to_string(),
        String::new(),
        history,
        "当前上下文：".to_string(),
    ];
    if let Some(value) = input.project_name.as_deref().filter(|v| !v.is_empty()) {
        parts.push(format!("- 项目名称：{value}"));
    }
    if let Some(value) = input.current_chapter.as_deref().filter(|v| !v.is_empty()) {
        parts.push(format!("- 当前章节：{value}"));
    }
    if let Some(value) = input.key_characters.as_deref().filter(|v| !v.is_empty()) {
        parts.push(format!("- 关键角色：{value}"));
    }
    if let Some(value) = input.key_themes.as_deref().filter(|v| !v.is_empty()) {
        parts.push(format!("- 关键主题：{value}"));
    }
    if let Some(value) = input.phase.as_deref().filter(|v| !v.is_empty()) {
        parts.push(format!("- 当前创作阶段：{value}"));
    }
    parts.push(String::new());
    parts.push(format!("作家的最新消息：\n{}", input.user_message()));
    parts.push(String::new());
    parts.push("请以创作伙伴的身份进行回应，提供有深度的反馈和建议。".to_string());
    parts.join("\n")
}

fn build_output_format_section() -> &'static str {
    r#"
请按以下 JSON 格式输出回应（只输出 JSON，不要包含其他文字）：

{
  "response": "主回应内容（使用中文，自然流畅）",
  "questions": ["引导性提问"],
  "suggestions": ["具体可操作的建议"],
  "insights": ["深入的洞察"],
  "emotionalSupport": "情感支持的话语",
  "nextSteps": ["下一步建议"],
  "contextualAwareness": {
    "characterDevelopment": "角色发展方面的观察",
    "plotProgression": "情节推进方面的观察",
    "themeExploration": "主题探索方面的观察",
    "worldbuildingConsistency": "世界观一致性方面的观察"
  }
}"#
}

// ============================================================
// 各业务场景的 user message
// ============================================================

/// JS `String.slice(0, n)` 的近似实现（按字符而不是 UTF-16 单元）。
fn slice_chars(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

fn char_len(text: &str) -> usize {
    text.chars().count()
}

fn build_novel_chat_user_message(input: &ChatInput) -> String {
    let mut sections: Vec<String> = Vec::new();
    if let Some(content) = input.chapter_content.as_deref().filter(|v| !v.is_empty()) {
        let truncated = if char_len(content) > 8000 {
            format!(
                "{}\n\n[... 章节内容过长，已截断至前 8000 字 ...]",
                slice_chars(content, 8000)
            )
        } else {
            content.to_string()
        };
        sections.push(format!("【当前章节内容】\n{truncated}"));
    }
    if let Some(message) = input.user_message.as_deref().filter(|v| !v.trim().is_empty()) {
        sections.push(format!("【作者提问】\n{message}"));
    }
    sections.join("\n\n")
}

fn build_novel_chat_system_context(input: &ChatInput) -> String {
    let title = input
        .chapter_title
        .as_deref()
        .filter(|v| !v.is_empty())
        .unwrap_or("未命名");
    let names = input
        .character_names
        .as_ref()
        .map(|names| names.join("、"))
        .unwrap_or_default();
    let names = if names.is_empty() { "未明确" } else { &names };
    let content_line = match input.chapter_content.as_deref().filter(|v| !v.is_empty()) {
        Some(content) => format!("章节内容长度：{} 字", char_len(content)),
        None => "（未提供章节内容）".to_string(),
    };
    [
        format!("当前章节：{title}"),
        format!("出场角色：{names}"),
        content_line,
    ]
    .join("\n")
}

fn build_outline_continue_user_message(input: &ChatInput) -> String {
    let context = input
        .previous_sections
        .as_ref()
        .map(|sections| {
            sections
                .iter()
                .filter(|section| !section.content.trim().is_empty())
                .map(|section| format!("【{}】\n{}", section.title, section.content.trim()))
                .collect::<Vec<_>>()
                .join("\n\n")
        })
        .unwrap_or_default();

    let placeholder_part = input
        .partition_placeholder
        .as_deref()
        .filter(|v| !v.is_empty())
        .map(|value| format!("该分区的预期方向：{value}\n"))
        .unwrap_or_default();
    let context_part = if context.is_empty() {
        "\n（暂无前置内容，可自由发挥）".to_string()
    } else {
        format!("\n已有内容：\n{context}")
    };

    format!(
        "请根据以下已有大纲内容，为分区「{}」撰写一段草稿（100-200 字）。\n{}{}",
        input.partition_title.as_deref().unwrap_or(""),
        placeholder_part,
        context_part
    )
}

fn build_outline_optimize_user_message(input: &ChatInput) -> String {
    format!(
        "请优化以下分区「{}」的内容，使其更清晰、更有结构、更有画面感。\n\
         保留核心信息，但可以重组段落、补充细节、强化冲突或人物动机。\n\
         直接给出优化后的版本，不要解释改动。\n\n原文：\n{}",
        input.section_title.as_deref().unwrap_or(""),
        input.section_content.as_deref().unwrap_or("")
    )
}

fn build_outline_generate_user_message(input: &ChatInput) -> String {
    let genre_part = input
        .genre
        .as_deref()
        .filter(|v| !v.is_empty())
        .map(|value| format!("类型 / 风格：{value}\n"))
        .unwrap_or_default();
    format!(
        "请根据以下信息，生成一份完整的小说大纲（8-12 个分区）。\n主题：{}\n{}\n请用以下分区类型（按需取舍）：一句话故事 / 核心主题 / 故事背景 / 主要人物 / 核心冲突 / 故事梗概 / 结构框架 / 开场与结尾 / 伏笔与悬念 / 基调与意象 / 备注。\n\n返回 JSON 数组，每项 {{ title, content }}。",
        input.topic.as_deref().unwrap_or(""),
        genre_part
    )
}

fn build_writer_block_diagnose_user_message(input: &ChatInput) -> String {
    let kb_context = input
        .knowledge_base_context
        .as_ref()
        .map(|items| items.join("\n\n"))
        .unwrap_or_default();
    let preceding = input
        .preceding_paragraphs
        .as_ref()
        .map(|items| items.join("\n"))
        .unwrap_or_default();
    let characters = input
        .characters_in_scene
        .as_ref()
        .map(|items| items.join("、"))
        .unwrap_or_default();

    let mut parts = vec![
        "【当前段落（卡文位置）】".to_string(),
        input
            .current_paragraph
            .as_deref()
            .filter(|v| !v.is_empty())
            .unwrap_or("(空白段落 - 作者在此卡住了)")
            .to_string(),
        String::new(),
        "【前文】".to_string(),
        if preceding.is_empty() {
            "(无)".to_string()
        } else {
            preceding
        },
        String::new(),
        "【出场角色】".to_string(),
        if characters.is_empty() {
            "未明确".to_string()
        } else {
            characters
        },
        String::new(),
        "【当前地点】".to_string(),
        input
            .location
            .as_deref()
            .filter(|v| !v.is_empty())
            .unwrap_or("未明确")
            .to_string(),
        String::new(),
        kb_context,
    ];
    // TS: .filter(Boolean) —— 空字符串（包括分隔空行与空知识库）全部丢弃。
    parts.retain(|part| !part.is_empty());
    parts.join("\n")
}

fn build_writer_block_prompt_user_message(input: &ChatInput) -> String {
    let count = match input.prompt_count {
        Some(value) if value > 0 => value,
        _ => 3,
    };
    vec![
        format!("基于以下场景和卡文诊断，以第三人称续写 {count} 个不同风格的开头段落（约 50 字）："),
        String::new(),
        "【场景】".to_string(),
        input
            .current_paragraph
            .as_deref()
            .filter(|v| !v.is_empty())
            .unwrap_or("(当前为空白段落)")
            .to_string(),
        String::new(),
        "【卡文类型】".to_string(),
        input.block_type.clone().unwrap_or_default(),
        String::new(),
        "【卡文原因】".to_string(),
        input.block_reason.clone().unwrap_or_default(),
        String::new(),
        "【氛围】".to_string(),
        input.atmosphere.clone().unwrap_or_default(),
        String::new(),
        "【写作建议】".to_string(),
        input
            .writing_tips
            .as_ref()
            .map(|tips| tips.join("；"))
            .unwrap_or_default(),
        String::new(),
        "【要求】".to_string(),
        "风格要求：写实、诗意、紧张（选择 3 种不同风格）".to_string(),
        format!(
            "特别关注{}方面的描写",
            input
                .block_type
                .as_deref()
                .filter(|v| !v.is_empty())
                .unwrap_or("相关")
        ),
        "每个开头用 | 分隔".to_string(),
        "风格标注：[写实] [诗意] [紧张]".to_string(),
    ]
    .join("\n")
}

fn build_style_rewrite_user_message(input: &ChatInput) -> String {
    let profile = input.style_profile.clone().unwrap_or_default();
    let profile_desc = [
        profile
            .sentence_length
            .as_deref()
            .filter(|v| !v.is_empty())
            .map(|v| format!("句子长度：{v}"))
            .unwrap_or_default(),
        profile
            .perspective
            .as_deref()
            .filter(|v| !v.is_empty())
            .map(|v| format!("叙事视角：{v}"))
            .unwrap_or_default(),
        profile
            .dialogue_style
            .as_deref()
            .filter(|v| !v.is_empty())
            .map(|v| format!("对话风格：{v}"))
            .unwrap_or_default(),
        profile
            .paragraph_length
            .as_deref()
            .filter(|v| !v.is_empty())
            .map(|v| format!("段落长度：{v}"))
            .unwrap_or_default(),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join("\n");

    let mut parts = vec![
        "请将以下文本改写为符合下方风格档案的写作风格：".to_string(),
        String::new(),
        "【风格档案】".to_string(),
        profile_desc,
        String::new(),
        "【原文】".to_string(),
        input.text.clone().unwrap_or_default(),
        String::new(),
        "【要求】".to_string(),
        "1. 保持原文的核心内容和情节".to_string(),
        profile
            .sentence_length
            .as_deref()
            .filter(|v| !v.is_empty())
            .map(|v| format!("2. 调整句子长度符合\"{v}\"风格"))
            .unwrap_or_default(),
        profile
            .dialogue_style
            .as_deref()
            .filter(|v| !v.is_empty())
            .map(|v| format!("3. 对话风格符合\"{v}\""))
            .unwrap_or_default(),
        profile
            .paragraph_length
            .as_deref()
            .filter(|v| !v.is_empty())
            .map(|v| format!("4. 段落长度符合\"{v}\""))
            .unwrap_or_default(),
        String::new(),
        "改写后的文本：".to_string(),
    ];
    parts.retain(|part| !part.is_empty());
    parts.join("\n")
}

fn build_chapter_analysis_user_message(input: &ChatInput) -> String {
    let mut sections: Vec<String> = Vec::new();
    if let Some(context) = input.enhanced_context.as_deref().filter(|v| !v.is_empty()) {
        sections.push(format!("【项目全局上下文】\n{context}"));
    }
    if let Some(title) = input.chapter_title.as_deref().filter(|v| !v.is_empty()) {
        sections.push(format!("【当前章节】{title}"));
    }
    if let Some(content) = input.chapter_content.as_deref().filter(|v| !v.is_empty()) {
        let truncated = if char_len(content) > 6000 {
            format!(
                "{}\n\n[... 内容过长，已截断至前 6000 字 ...]",
                slice_chars(content, 6000)
            )
        } else {
            content.to_string()
        };
        sections.push(format!("【当前章节内容】\n{truncated}"));
    }
    if let Some(names) = input.character_names.as_ref().filter(|v| !v.is_empty()) {
        sections.push(format!("【出场角色】\n{}", names.join("、")));
    }
    sections.push(String::new());
    sections.push("请按【角色对话】/【叙事描写】/【本章要点】的结构分析以上章节内容。".to_string());
    sections.join("\n\n")
}

fn build_smart_continue_user_message(input: &ChatInput) -> String {
    let mut sections: Vec<String> = Vec::new();
    if let Some(context) = input.enhanced_context.as_deref().filter(|v| !v.is_empty()) {
        sections.push(format!("【项目全局上下文】\n{context}"));
    }
    if let Some(title) = input.chapter_title.as_deref().filter(|v| !v.is_empty()) {
        sections.push(format!("【当前章节标题】{title}"));
    }
    if let Some(content) = input.chapter_content.as_deref().filter(|v| !v.is_empty()) {
        let truncated = if char_len(content) > 4000 {
            format!(
                "{}\n\n[... 内容过长，已截断至前 4000 字 ...]",
                slice_chars(content, 4000)
            )
        } else {
            content.to_string()
        };
        sections.push(format!("【当前章节内容】\n{truncated}"));
    }
    if let Some(message) = input.user_message.as_deref().filter(|v| !v.trim().is_empty()) {
        sections.push(format!("【作者补充说明】\n{message}"));
    }
    sections.push(String::new());
    sections.push(
        "请分析当前章节进展，给出续写方向建议和推荐续写文本。续写文本将直接插入正文，请使用纯文本。"
            .to_string(),
    );
    sections.join("\n\n")
}

// ============================================================
// 技能叠加
// ============================================================

/// 对应 TS `getSkillSystemPrompt`。TS 的 `SKILLS` 表为空（内容归插件），
/// Rust 宿主同样没有插件技能桥接，因此恒返回空串。
fn get_skill_system_prompt(skill_id: Option<&str>) -> String {
    let _ = skill_id;
    String::new()
}

fn build_skill_section(input: &ChatInput) -> String {
    build_skill_section_with(input, &get_skill_system_prompt(input.skill_id.as_deref()))
}

fn build_skill_section_with(input: &ChatInput, skill_prompt: &str) -> String {
    let extra = input
        .extra_context
        .as_deref()
        .filter(|value| !value.is_empty());
    if skill_prompt.is_empty() && extra.is_none() {
        return String::new();
    }
    let mut parts: Vec<String> = Vec::new();
    if !skill_prompt.is_empty() {
        parts.push(skill_prompt.to_string());
    }
    if let Some(extra) = extra {
        parts.push(format!("【技能注入上下文】\n{extra}"));
    }
    format!("\n\n{}", parts.join("\n\n"))
}

// ============================================================
// phase 分发
// ============================================================

#[derive(Debug, Clone)]
pub struct PhasePrompt {
    pub system_prompt: String,
    pub user_message: String,
}

/// 对应 TS `buildPhasePrompt`。未命中返回 `None`（默认对话逻辑）。
pub fn build_phase_prompt(input: &ChatInput) -> Option<PhasePrompt> {
    build_phase_prompt_with_skill(input, None)
}

fn build_phase_prompt_with_skill(
    input: &ChatInput,
    skill_prompt: Option<&str>,
) -> Option<PhasePrompt> {
    match input.phase.as_deref() {
        Some("小说对话") => {
            let skill_section = match skill_prompt {
                Some(prompt) => build_skill_section_with(input, prompt),
                None => build_skill_section(input),
            };
            Some(PhasePrompt {
                system_prompt: format!(
                    "{}\n\n{}{}",
                    NOVEL_CHAT_SYSTEM_PROMPT,
                    build_novel_chat_system_context(input),
                    skill_section
                ),
                user_message: build_novel_chat_user_message(input),
            })
        }
        Some("大纲撰写") => Some(PhasePrompt {
            system_prompt: OUTLINE_CONTINUE_SYSTEM_PROMPT.to_string(),
            user_message: build_outline_continue_user_message(input),
        }),
        Some("大纲优化") => Some(PhasePrompt {
            system_prompt: OUTLINE_OPTIMIZE_SYSTEM_PROMPT.to_string(),
            user_message: build_outline_optimize_user_message(input),
        }),
        Some("大纲生成") => Some(PhasePrompt {
            system_prompt: OUTLINE_GENERATE_SYSTEM_PROMPT.to_string(),
            user_message: build_outline_generate_user_message(input),
        }),
        Some("卡文诊断") => Some(PhasePrompt {
            system_prompt: WRITER_BLOCK_DIAGNOSE_SYSTEM_PROMPT.to_string(),
            user_message: build_writer_block_diagnose_user_message(input),
        }),
        Some("续写提示") => Some(PhasePrompt {
            system_prompt: WRITER_BLOCK_PROMPT_SYSTEM_PROMPT.to_string(),
            user_message: build_writer_block_prompt_user_message(input),
        }),
        Some("风格改写") => Some(PhasePrompt {
            system_prompt: STYLE_REWRITE_SYSTEM_PROMPT.to_string(),
            user_message: build_style_rewrite_user_message(input),
        }),
        Some("章节分析") => {
            let note = if input
                .enhanced_context
                .as_deref()
                .map(|value| !value.is_empty())
                .unwrap_or(false)
            {
                "注意：以下提供了完整的项目上下文（角色设定等），分析时据此标注角色定位。"
            } else {
                ""
            };
            Some(PhasePrompt {
                system_prompt: format!("{CHAPTER_ANALYSIS_SYSTEM_PROMPT}\n\n{note}"),
                user_message: build_chapter_analysis_user_message(input),
            })
        }
        Some("智能续写") => {
            let note = if input
                .enhanced_context
                .as_deref()
                .map(|value| !value.is_empty())
                .unwrap_or(false)
            {
                "以上是完整的项目上下文。"
            } else {
                ""
            };
            Some(PhasePrompt {
                system_prompt: format!("{SMART_CONTINUE_SYSTEM_PROMPT}\n\n{note}"),
                user_message: build_smart_continue_user_message(input),
            })
        }
        _ => None,
    }
}

// ============================================================
// 消息组装
// ============================================================

fn history_message_to_chat(message: &HistoryMessage) -> ChatMessage {
    if message.role == "assistant" {
        ChatMessage::assistant(message.content.clone())
    } else {
        ChatMessage::user(message.content.clone())
    }
}

/// 对应 `runChatAgentSimple` / `runChatAgentSimpleStream` 的消息组装。
///
/// `include_phase_in_default_context`：普通对话路径（含 phase）为 `true`；
/// `runChatAgentWithTools` 的默认分支不拼「创作阶段」，因此为 `false`。
pub fn build_chat_messages(input: &ChatInput, include_phase_in_default_context: bool) -> Vec<ChatMessage> {
    build_chat_messages_with_skill(input, include_phase_in_default_context, None)
}

/// 同 [`build_chat_messages`]，但允许调用方预先取得技能 system prompt
/// （插件技能正文在 Bun sidecar 中，需异步查询后传入；`None` 表示沿用本地空表）。
pub fn build_chat_messages_with_skill(
    input: &ChatInput,
    include_phase_in_default_context: bool,
    skill_prompt: Option<&str>,
) -> Vec<ChatMessage> {
    let skill_prompt = skill_prompt
        .map(str::to_string)
        .unwrap_or_else(|| get_skill_system_prompt(input.skill_id.as_deref()));
    if let Some(phase_prompt) = build_phase_prompt_with_skill(input, Some(&skill_prompt)) {
        let mut messages = vec![ChatMessage::system(phase_prompt.system_prompt)];
        let history = input.conversation_history.as_ref();
        if input.phase.as_deref() == Some("小说对话")
            && history
                .map(|history| !history.is_empty())
                .unwrap_or(false)
        {
            messages.push(ChatMessage::user(phase_prompt.user_message));
            for message in history.unwrap().iter().skip(1) {
                messages.push(history_message_to_chat(message));
            }
        } else if !phase_prompt.user_message.is_empty() {
            messages.push(ChatMessage::user(phase_prompt.user_message));
        }
        return messages;
    }

    let mut context_parts = vec!["你是一个专业的写作伙伴。当前上下文：".to_string()];
    if let Some(value) = input.project_name.as_deref().filter(|v| !v.is_empty()) {
        context_parts.push(format!("项目：{value}"));
    }
    if let Some(value) = input.current_chapter.as_deref().filter(|v| !v.is_empty()) {
        context_parts.push(format!("当前章节：{value}"));
    }
    if let Some(value) = input.key_characters.as_deref().filter(|v| !v.is_empty()) {
        context_parts.push(format!("关键角色：{value}"));
    }
    if let Some(value) = input.key_themes.as_deref().filter(|v| !v.is_empty()) {
        context_parts.push(format!("关键主题：{value}"));
    }
    if include_phase_in_default_context {
        if let Some(value) = input.phase.as_deref().filter(|v| !v.is_empty()) {
            context_parts.push(format!("创作阶段：{value}"));
        }
    }
    let system_context = context_parts.join("；");

    let mut messages = vec![ChatMessage::system(format!(
        "{}\n\n{}{}",
        DEFAULT_SYSTEM_PROMPT,
        system_context,
        build_skill_section_with(input, &skill_prompt)
    ))];
    if let Some(history) = &input.conversation_history {
        for message in history {
            messages.push(history_message_to_chat(message));
        }
    }
    messages.push(ChatMessage::user(input.user_message()));
    messages
}

// ============================================================
// Agent 模式（对应 `ai/agents/sdk/agent.ts`）
// ============================================================

/// Agent 模式专用 system prompt，逐字对齐 TS `AGENT_SYSTEM_PROMPT`。
pub const AGENT_SYSTEM_PROMPT: &str = r#"你是一个具备通用 Agent 能力的小说写作助手。你不仅能与作者对话，还能主动调用工具读写项目数据、搜索互联网、操作章节内容。

核心能力：
1. **多步规划与自主执行**：面对复杂需求（如"检查所有角色的设定一致性"），先拆解步骤，再依次调用工具完成，最后汇总结果。
2. **网页搜索**：需要查证写作素材、历史背景、科学知识、地名考证时，调用 web_search 工具。
3. **跨章节记忆**：通过 read_chapter / list_chapters 工具读取已有章节内容，保持前后文一致性。
4. **文件与项目操作**：通过 create_character / update_foreshadow / create_location 等工具直接读写角色、伏笔、地点、物品、大纲模块。

行为准则：
- 优先基于工具返回的真实数据作答，而非凭空推测。
- 调用工具前简要说明意图（如"我先读取第三章的内容"），让作者了解你的操作。
- 工具执行后，用自然语言汇报结果，必要时给出后续建议。
- 实体写入（创建角色等）前，若意图不明确，先与作者确认。
- 保持简洁，避免空话套话。

当作者上传了"当前章节内容"或"项目上下文"时，结合这些信息理解需求。"#;

/// 对应 TS `buildContextPrefix`：把项目/章节/技能上下文拼成前缀，
/// 注入到首条用户消息之前。
fn build_agent_context_prefix(input: &ChatInput) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(value) = input.project_name.as_deref().filter(|v| !v.is_empty()) {
        parts.push(format!("【项目】{value}"));
    }
    if let Some(value) = input.chapter_title.as_deref().filter(|v| !v.is_empty()) {
        parts.push(format!("【当前章节】{value}"));
    }
    if let Some(names) = input.character_names.as_ref().filter(|v| !v.is_empty()) {
        parts.push(format!("【出场角色】{}", names.join("、")));
    }
    if let Some(value) = input.current_chapter.as_deref().filter(|v| !v.is_empty()) {
        parts.push(format!("【当前章节标识】{value}"));
    }
    if let Some(value) = input.key_characters.as_deref().filter(|v| !v.is_empty()) {
        parts.push(format!("【关键角色】{value}"));
    }
    if let Some(value) = input.key_themes.as_deref().filter(|v| !v.is_empty()) {
        parts.push(format!("【关键主题】{value}"));
    }
    if let Some(value) = input.phase.as_deref().filter(|v| !v.is_empty()) {
        parts.push(format!("【创作阶段】{value}"));
    }
    if let Some(value) = input.extra_context.as_deref().filter(|v| !v.is_empty()) {
        parts.push(format!("【技能上下文】\n{value}"));
    }
    if let Some(value) = input.enhanced_context.as_deref().filter(|v| !v.is_empty()) {
        parts.push(format!("【项目全局上下文】\n{value}"));
    }
    if let Some(value) = input.chapter_content.as_deref().filter(|v| !v.is_empty()) {
        // TS 用 `slice(0, 8000)`（UTF-16 code unit）。这里按字符截断，
        // 仅在 emoji 等代理对字符上可能出现 1 个字符的边界差异。
        let truncated = if crate::chat::js_len(value) > 8000 {
            let mut count = 0usize;
            let cut: String = value
                .chars()
                .take_while(|ch| {
                    count += ch.len_utf16();
                    count <= 8000
                })
                .collect();
            format!("{cut}\n\n[... 章节内容过长，已截断至前 8000 字 ...]")
        } else {
            value.to_string()
        };
        parts.push(format!("【当前章节内容】\n{truncated}"));
    }

    if parts.is_empty() {
        String::new()
    } else {
        parts.join("\n\n")
    }
}

/// 对应 TS `buildAgentInputItems` + 上下文前缀注入。
///
/// 与普通对话不同：Agent 模式的 system prompt 只有 [`AGENT_SYSTEM_PROMPT`]
/// （叠加技能 prompt），项目上下文走首条用户消息前缀，而不是拼进 system。
pub fn build_agent_messages(input: &ChatInput, skill_prompt: &str) -> Vec<ChatMessage> {
    let instructions = if skill_prompt.is_empty() {
        AGENT_SYSTEM_PROMPT.to_string()
    } else {
        format!("{AGENT_SYSTEM_PROMPT}\n\n{skill_prompt}")
    };

    let mut messages = vec![ChatMessage::system(instructions)];
    let history_len = input
        .conversation_history
        .as_ref()
        .map(|history| history.len())
        .unwrap_or(0);
    if let Some(history) = &input.conversation_history {
        for message in history {
            if message.content.trim().is_empty() {
                continue;
            }
            messages.push(history_message_to_chat(message));
        }
    }

    let user_message = input.user_message().trim();
    let prefix = build_agent_context_prefix(input);

    if history_len == 0 {
        // 无历史时 TS 直接返回字符串，上下文前缀会拼在用户消息之前。
        let text = if prefix.is_empty() {
            user_message.to_string()
        } else {
            format!("{prefix}\n\n【作者请求】\n{user_message}")
        };
        if !text.is_empty() {
            messages.push(ChatMessage::user(text));
        }
        return messages;
    }

    if !user_message.is_empty() {
        messages.push(ChatMessage::user(user_message));
    }

    if !prefix.is_empty() {
        // 历史首条若是 user，就把前缀并入它；否则单独插一条（TS 同分支行为）。
        let first_is_user = messages
            .get(1)
            .map(|message| matches!(message.role, novel_ai::Role::User))
            .unwrap_or(false);
        if first_is_user {
            let first = &mut messages[1];
            let text = format!("{prefix}\n\n【作者请求】\n{}", first.content_str());
            first.content = Some(text);
        } else {
            messages.insert(1, ChatMessage::user(prefix));
        }
    }

    messages
}

/// 结构化对话（`runChatAgent`）的两条消息。
pub fn build_structured_messages(input: &ChatInput) -> Vec<ChatMessage> {
    let user_content = format!(
        "{}\n\n{}",
        build_default_user_prompt(input),
        build_output_format_section()
    );
    vec![
        ChatMessage::system(DEFAULT_SYSTEM_PROMPT),
        ChatMessage::user(user_content),
    ]
}

/// 工具模式 system 末尾追加的使用指导（逐字对应 TS `toolInstruction`）。
pub const TOOL_INSTRUCTION: &str = r#"

【工具调用能力】
你可以在回复中主动调用以下工具来直接创建/修改小说设定，无需用户手动操作：
- 角色库：create_character / update_character
- 伏笔列表：create_foreshadow / update_foreshadow
- 地点库：create_location / update_location
- 物品库：create_item / update_item
- 大纲：set_outline_core_conflict（核心冲突）/ set_chapter_outline（某章细节）/ set_outline_section（自由分区）

使用原则：
1. 当用户提到"帮我创建一个角色""加个伏笔""写一下第三章大纲"等明确意图时，直接调用对应工具
2. 工具调用后内容会立即写入对应模块，用户可实时看到
3. 可以在一次回复中调用多个工具（如同时创建角色和设置伏笔）
4. 调用工具后，用自然语言简要说明你做了什么
5. 对于大纲工具，上下文中提供了章节列表和当前大纲状态，请据此选择正确的目标"#;

// ============================================================
// JSON 解析（对应 agents/utils.ts）
// ============================================================

/// 解析 Agent 返回的 JSON（带常见 LLM 输出修复）。
pub fn parse_agent_json(content: &str, agent_label: &str) -> AppResult<Value> {
    let mut cleaned = content.replace("```json\n", "");
    cleaned = cleaned.replace("```json", "");
    cleaned = cleaned.replace("```JSON\n", "");
    cleaned = cleaned.replace("```JSON", "");
    cleaned = cleaned.replace("```", "");
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        return Ok(Value::Object(Default::default()));
    }

    if let Ok(value) = serde_json::from_str::<Value>(cleaned) {
        return Ok(value);
    }

    let repaired = repair_json(cleaned);
    serde_json::from_str(&repaired).map_err(|error| {
        AppError::internal(format!("[{agent_label}] JSON 解析失败: {error}"))
    })
}

/// 修复 LLM 常见 JSON 问题：
///   1. 截取第一个 `{` 到最后一个 `}`；
///   2. 字符串值中的裸换行转义；
///   3. 补全被截断的字符串 / 方括号 / 花括号。
fn repair_json(raw: &str) -> String {
    let mut text = raw.to_string();

    if let (Some(first), Some(last)) = (text.find('{'), text.rfind('}')) {
        if last > first {
            text = text[first..=last].to_string();
        } else {
            text = text[first..].to_string();
        }
    } else if let Some(first) = text.find('{') {
        text = text[first..].to_string();
    }

    // 2. 转义字符串中的裸换行。
    let mut escaped = String::with_capacity(text.len());
    let mut in_string = false;
    let mut escape = false;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if escape {
            escaped.push(ch);
            escape = false;
            continue;
        }
        match ch {
            '\\' => {
                escaped.push(ch);
                escape = true;
            }
            '"' => {
                in_string = !in_string;
                escaped.push(ch);
            }
            '\r' if in_string => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                escaped.push_str("\\n");
            }
            '\n' if in_string => escaped.push_str("\\n"),
            _ => escaped.push(ch),
        }
    }
    let mut text = escaped;

    // 3. 统计未闭合的括号（跳过字符串内容）。
    let mut open_braces = 0i64;
    let mut open_brackets = 0i64;
    let mut in_string = false;
    let mut escape = false;
    for ch in text.chars() {
        if escape {
            escape = false;
            continue;
        }
        match ch {
            '\\' => escape = true,
            '"' => in_string = !in_string,
            '{' if !in_string => open_braces += 1,
            '}' if !in_string => open_braces -= 1,
            '[' if !in_string => open_brackets += 1,
            ']' if !in_string => open_brackets -= 1,
            _ => {}
        }
    }

    if in_string {
        text.push('"');
    }
    while open_brackets > 0 {
        text.push(']');
        open_brackets -= 1;
    }
    while open_braces > 0 {
        text.push('}');
        open_braces -= 1;
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn novel_chat_prompt_matches_ts_structure() {
        let input = ChatInput {
            phase: Some("小说对话".to_string()),
            chapter_title: Some("第一章".to_string()),
            chapter_content: Some("<p>正文</p>".to_string()),
            user_message: Some("这段怎么样".to_string()),
            character_names: Some(vec!["林砚".to_string(), "阿青".to_string()]),
            ..ChatInput::default()
        };
        let prompt = build_phase_prompt(&input).expect("phase prompt");
        assert!(prompt
            .system_prompt
            .starts_with("你是一个小说写作助手。"));
        assert!(prompt.system_prompt.contains("当前章节：第一章"));
        assert!(prompt.system_prompt.contains("出场角色：林砚、阿青"));
        assert!(prompt.system_prompt.contains("章节内容长度：9 字"));
        assert_eq!(
            prompt.user_message,
            "【当前章节内容】\n<p>正文</p>\n\n【作者提问】\n这段怎么样"
        );
    }

    #[test]
    fn novel_chat_truncates_at_8000() {
        let input = ChatInput {
            phase: Some("小说对话".to_string()),
            chapter_content: Some("字".repeat(8001)),
            ..ChatInput::default()
        };
        let prompt = build_phase_prompt(&input).unwrap();
        assert!(prompt
            .user_message
            .ends_with("[... 章节内容过长，已截断至前 8000 字 ...]"));
        assert!(prompt.system_prompt.contains("章节内容长度：8001 字"));
    }

    #[test]
    fn novel_chat_replays_history_after_first() {
        let input = ChatInput {
            phase: Some("小说对话".to_string()),
            chapter_content: Some("正文".to_string()),
            user_message: Some("第一问".to_string()),
            conversation_history: Some(vec![
                HistoryMessage {
                    role: "user".to_string(),
                    content: "第一问".to_string(),
                },
                HistoryMessage {
                    role: "assistant".to_string(),
                    content: "回答".to_string(),
                },
                HistoryMessage {
                    role: "user".to_string(),
                    content: "第二问".to_string(),
                },
            ]),
            ..ChatInput::default()
        };
        let messages = build_chat_messages(&input, true);
        assert_eq!(messages.len(), 4);
        assert_eq!(messages[0].role, novel_ai::Role::System);
        assert_eq!(
            messages[1].content_str(),
            "【当前章节内容】\n正文\n\n【作者提问】\n第一问"
        );
        assert_eq!(messages[2].content_str(), "回答");
        assert_eq!(messages[3].content_str(), "第二问");
    }

    #[test]
    fn default_context_includes_phase_and_skill_context() {
        let input = ChatInput {
            phase: Some("未知阶段".to_string()),
            project_name: Some("书".to_string()),
            user_message: Some("你好".to_string()),
            extra_context: Some("角色A".to_string()),
            ..ChatInput::default()
        };
        let messages = build_chat_messages(&input, true);
        let system = messages[0].content_str();
        assert!(system.contains("项目：书"));
        assert!(system.contains("创作阶段：未知阶段"));
        assert!(system.contains("【技能注入上下文】\n角色A"));
        assert_eq!(messages[1].content_str(), "你好");
    }

    #[test]
    fn tool_messages_do_not_include_phase_in_default_context() {
        let input = ChatInput {
            phase: Some("未知阶段".to_string()),
            user_message: Some("你好".to_string()),
            ..ChatInput::default()
        };
        let messages = build_chat_messages(&input, false);
        assert!(!messages[0].content_str().contains("创作阶段"));
    }

    #[test]
    fn writer_block_diagnose_drops_blank_separators() {
        let input = ChatInput {
            phase: Some("卡文诊断".to_string()),
            current_paragraph: Some("他推开门".to_string()),
            preceding_paragraphs: Some(vec!["前文一".to_string(), "前文二".to_string()]),
            characters_in_scene: Some(vec!["林砚".to_string()]),
            location: Some("客栈".to_string()),
            ..ChatInput::default()
        };
        let prompt = build_phase_prompt(&input).unwrap();
        assert_eq!(
            prompt.user_message,
            "【当前段落（卡文位置）】\n他推开门\n【前文】\n前文一\n前文二\n【出场角色】\n林砚\n【当前地点】\n客栈"
        );
    }

    #[test]
    fn smart_continue_keeps_blank_section_before_instruction() {
        let input = ChatInput {
            phase: Some("智能续写".to_string()),
            chapter_title: Some("第二章".to_string()),
            chapter_content: Some("正文".to_string()),
            user_message: Some("继续".to_string()),
            ..ChatInput::default()
        };
        let prompt = build_phase_prompt(&input).unwrap();
        assert_eq!(
            prompt.user_message,
            "【当前章节标题】第二章\n\n【当前章节内容】\n正文\n\n【作者补充说明】\n继续\n\n\n\n请分析当前章节进展，给出续写方向建议和推荐续写文本。续写文本将直接插入正文，请使用纯文本。"
        );
        assert!(prompt.system_prompt.ends_with("使用纯文本\n\n"));
    }

    #[test]
    fn structured_prompt_includes_output_schema() {
        let input = ChatInput {
            user_message: Some("聊聊".to_string()),
            ..ChatInput::default()
        };
        let messages = build_structured_messages(&input);
        assert_eq!(messages[0].content_str(), DEFAULT_SYSTEM_PROMPT);
        assert!(messages[1].content_str().contains("作家的最新消息：\n聊聊"));
        assert!(messages[1]
            .content_str()
            .contains("\"contextualAwareness\""));
    }

    #[test]
    fn parses_markdown_wrapped_json() {
        let value = parse_agent_json(
            "```json\n{\"response\":\"hi\",\"questions\":[\"q\"]}\n```",
            "ChatAgent",
        )
        .unwrap();
        assert_eq!(value["response"], json!("hi"));
    }

    #[test]
    fn repairs_truncated_json() {
        let value = parse_agent_json("{\"response\":\"hi\",\"questions\":[\"q\"", "ChatAgent")
            .unwrap();
        assert_eq!(value["response"], json!("hi"));
        assert_eq!(value["questions"], json!(["q"]));
    }

    #[test]
    fn repairs_raw_newline_inside_string() {
        let value = parse_agent_json("{\"response\":\"第一行\n第二行\"}", "ChatAgent").unwrap();
        assert_eq!(value["response"], json!("第一行\n第二行"));
    }

    #[test]
    fn agent_messages_use_agent_prompt_and_context_prefix() {
        let input = ChatInput {
            user_message: Some("检查角色一致性".to_string()),
            project_name: Some("长夜书".to_string()),
            chapter_title: Some("第三章".to_string()),
            character_names: Some(vec!["林砚".to_string(), "阿青".to_string()]),
            phase: Some("章节分析".to_string()),
            skill_id: Some("consistency".to_string()),
            ..ChatInput::default()
        };
        let messages = build_agent_messages(&input, "技能提示");
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].role, novel_ai::Role::System);
        let system = messages[0].content_str();
        assert!(system.starts_with(AGENT_SYSTEM_PROMPT));
        assert!(system.ends_with("技能提示"));
        assert_eq!(messages[1].role, novel_ai::Role::User);
        let user = messages[1].content_str();
        assert!(user.contains("【项目】长夜书"));
        assert!(user.contains("【当前章节】第三章"));
        assert!(user.contains("【出场角色】林砚、阿青"));
        assert!(user.contains("【创作阶段】章节分析"));
        assert!(user.contains("【作者请求】\n检查角色一致性"));
    }

    #[test]
    fn agent_messages_keep_history_and_prefix_first_user() {
        let input = ChatInput {
            conversation_history: Some(vec![
                HistoryMessage {
                    role: "user".to_string(),
                    content: "上一问".to_string(),
                },
                HistoryMessage {
                    role: "assistant".to_string(),
                    content: "上一答".to_string(),
                },
            ]),
            user_message: Some("这一问".to_string()),
            project_name: Some("长夜书".to_string()),
            ..ChatInput::default()
        };
        let messages = build_agent_messages(&input, "");
        assert_eq!(messages.len(), 4);
        assert!(messages[1]
            .content_str()
            .starts_with("【项目】长夜书\n\n【作者请求】\n上一问"));
        assert_eq!(messages[2].content_str(), "上一答");
        assert_eq!(messages[3].content_str(), "这一问");
    }
}
