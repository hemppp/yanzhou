//! 对话工具运行时：进程内构建并复用 [`ToolRegistry`]。
//!
//! 对应 TS：
//!   - `ai/tools/index.ts::ensureToolsRegistered`（幂等注册）
//!   - `modules/ai.ts` 里的工具 allowlist：
//!     `[...READ_TOOL_NAMES, ...ENTITY_TOOL_NAMES, PROPOSE_CHAPTER_TOOL_NAME,
//!       ...getPluginToolNames(), ...PLUGIN_TOOL_NAMES]`
//!
//! Rust 侧没有插件运行时动态注册，`getPluginToolNames()` 视为空；
//! `PLUGIN_TOOL_NAMES` 中：
//!   - `list_local_plugins`：随 [`novel_ai_tools::register_builtin_tools`] 注册；
//!   - `create_plugin`：由 [`novel_ai_tools::register_plugin_tools`] 注册，需要
//!     `Config.plugins_root` 与 `Config.plugin_host_url`（Bun sidecar）。
//! 因此注册表最终包含 26 个工具。
//!
//! 注册表按 `Arc<Db>` 指针缓存：同一进程内只注册一次；值里同时持有 `Arc<Db>`，
//! 保证缓存键指向的分配不会被回收后复用。插件环境（Config）在同一进程内不变，
//! 因此缓存键无需包含它。

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use novel_ai::{ToolDefinition, ToolRegistry};
use novel_core::Config;
use novel_db::Db;

use novel_ai::{ENTITY_TOOL_NAMES, READ_TOOL_NAMES};

/// 章节提案工具（不写库）。
pub const PROPOSE_CHAPTER_TOOL_NAME: &str = "propose_chapter_edit";

/// 插件工具（`create_plugin` 需 sidecar 挂载；`list_local_plugins` 只读扫描）。
pub const PLUGIN_TOOL_NAMES: &[&str] = &["create_plugin", "list_local_plugins"];

struct Entry {
    _db: Arc<Db>,
    registry: Arc<ToolRegistry>,
}

static REGISTRIES: OnceLock<Mutex<HashMap<usize, Entry>>> = OnceLock::new();

/// 取得与当前 Db 绑定的工具注册表（首次调用时注册全部内置工具 + `create_plugin`）。
///
/// `config` 提供插件根目录与 sidecar 地址；同一进程内应保持稳定。
pub fn registry_for(db: &Arc<Db>, config: &Config) -> Arc<ToolRegistry> {
    let key = Arc::as_ptr(db) as usize;
    let registries = REGISTRIES.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = registries
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(entry) = guard.get(&key) {
        return entry.registry.clone();
    }

    let registry = Arc::new(ToolRegistry::new());
    novel_ai_tools::register_builtin_tools(&registry, db.clone());
    novel_ai_tools::register_plugin_tools(
        &registry,
        novel_ai_tools::PluginToolEnv::from_config(config),
    );
    guard.insert(
        key,
        Entry {
            _db: db.clone(),
            registry: registry.clone(),
        },
    );
    registry
}

/// 本轮会话传给 LLM 的工具 allowlist 名称（顺序与 TS 一致）。
pub fn chat_tool_names() -> Vec<String> {
    let mut names: Vec<String> = READ_TOOL_NAMES
        .iter()
        .chain(ENTITY_TOOL_NAMES.iter())
        .map(|name| (*name).to_string())
        .collect();
    names.push(PROPOSE_CHAPTER_TOOL_NAME.to_string());
    // getPluginToolNames() 在 Rust 宿主为空。
    names.extend(PLUGIN_TOOL_NAMES.iter().map(|name| (*name).to_string()));
    names
}

/// 取本轮可用工具定义（未知名称直接跳过，与 TS `getToolDefinitions` 一致）。
pub fn chat_tool_definitions(registry: &ToolRegistry) -> Vec<ToolDefinition> {
    registry.definitions_for(&chat_tool_names())
}

/// Agent 模式（对应 TS `getAllSdkTools` 默认集合）：
/// 实体写入工具 + `read_chapter` / `list_chapters` + `web_search`。
///
/// TS 刻意把 `create_plugin` / `list_local_plugins` 与只读 `list_*` 工具排除在
/// 通用 Agent 工具面之外；`write_chapter` 在安全模式下也不暴露。
///
/// 注意：Agent 的章节工具来自 SDK 适配层（`ai/agents/sdk/tools.ts`），
/// 参数名是 snake_case 且输出格式与普通工具注册表不同，因此这里单独定义。
pub const AGENT_READ_CHAPTER_TOOL_NAME: &str = "read_chapter";
pub const AGENT_LIST_CHAPTERS_TOOL_NAME: &str = "list_chapters";

/// SDK 专属的网页搜索工具名（不在普通工具模式 allowlist 中）。
pub const WEB_SEARCH_TOOL_NAME: &str = "web_search";

fn web_search_definition() -> ToolDefinition {
    ToolDefinition::new(
        WEB_SEARCH_TOOL_NAME,
        "搜索互联网获取信息。用于查证写作素材、历史背景、科学知识、地名考证等。返回搜索结果摘要。",
        serde_json::json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "搜索关键词" }
            },
            "required": ["query"]
        }),
    )
}

fn agent_read_chapter_definition() -> ToolDefinition {
    ToolDefinition::new(
        AGENT_READ_CHAPTER_TOOL_NAME,
        "读取项目中某一章的完整内容。通过 chapter_title（章节标题）或 chapter_order（章节序号，从1开始）指定目标章节。",
        serde_json::json!({
            "type": "object",
            "properties": {
                "chapter_title": { "type": ["string", "null"], "description": "章节标题（精确匹配）" },
                "chapter_order": { "type": ["number", "null"], "description": "章节序号（从1开始）" }
            },
            "required": ["chapter_title", "chapter_order"]
        }),
    )
}

fn agent_list_chapters_definition() -> ToolDefinition {
    ToolDefinition::new(
        AGENT_LIST_CHAPTERS_TOOL_NAME,
        "列出当前项目的所有章节（标题、序号、字数），不返回正文内容。用于了解项目结构。",
        serde_json::json!({ "type": "object", "properties": {} }),
    )
}

/// Agent 模式的工具定义：`ENTITY_TOOL_NAMES` + SDK 章节工具 + `web_search`。
pub fn agent_tool_definitions(registry: &ToolRegistry) -> Vec<ToolDefinition> {
    let names: Vec<String> = ENTITY_TOOL_NAMES
        .iter()
        .map(|name| (*name).to_string())
        .collect();
    let mut definitions = registry.definitions_for(&names);
    definitions.push(web_search_definition());
    definitions.push(agent_read_chapter_definition());
    definitions.push(agent_list_chapters_definition());
    definitions
}

/// 本轮会话允许执行的工具名集合。
pub(crate) fn allowed_names(definitions: &[ToolDefinition]) -> HashSet<String> {
    definitions
        .iter()
        .map(|definition| definition.function.name.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_allowlist_matches_ts_order_and_membership() {
        let names = chat_tool_names();
        assert_eq!(names.len(), 12 + 11 + 1 + 2);
        assert_eq!(names[0], "list_project_assets");
        assert_eq!(names[11], "list_notes");
        assert_eq!(names[12], "create_character");
        assert_eq!(names[23], "propose_chapter_edit");
        assert_eq!(names[24], "create_plugin");
        assert_eq!(names[25], "list_local_plugins");

        let defs = vec![
            ToolDefinition::new("list_chapters", "d", serde_json::json!({})),
            ToolDefinition::new("create_character", "d", serde_json::json!({})),
        ];
        let allowed = allowed_names(&defs);
        assert!(allowed.contains("list_chapters"));
        assert!(!allowed.contains("create_plugin"));
    }
}
