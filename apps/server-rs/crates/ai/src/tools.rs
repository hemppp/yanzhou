//! 工具注册表。
//!
//! 对应 TS：`apps/server/src/ai/tools/registry.ts`。
//!
//! 与 TS 版的差异：
//!   - 用 `RwLock` 提供内部可变性，注册/注销可走 `&self`（方便 `Arc<ToolRegistry>`
//!     在多个请求间共享）；
//!   - 异步 handler 用 `BoxFuture` 表达（本 crate 不引入 `async-trait` 依赖）；
//!   - 「内置只读工具」抽象成 [`ReadOnlyTool`] trait：34 个具体工具文件的移植
//!     留给业务 crate，这里只保证接入形状与 TS 的 `ToolHandlerResult` 一致。
//!
//! 安全边界（沿用 TS 注释）：
//!   - 只暴露 create/update，不暴露 delete；
//!   - handler 必须使用 `ToolContext.project_id` 做项目隔离；
//!   - 是否执行某工具由调用方的 allowlist（传给 LLM 的 tools 数组）决定，
//!     注册表里存在 ≠ 当前会话允许。

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, RwLock};

use futures_util::future::BoxFuture;
use serde_json::Value;

use crate::message::{ToolDefinition, ToolResult};

/// 工具执行上下文。对应 TS `tools/registry.ts::ToolContext`。
#[derive(Debug, Clone, Default)]
pub struct ToolContext {
    /// 当前项目 ID（所有读写必须绑定它，防止跨项目越权）。
    pub project_id: String,
    /// 发起调用的用户 ID（用于数据归属与审计）。
    pub user_id: Option<String>,
}

impl ToolContext {
    pub fn new(project_id: impl Into<String>) -> Self {
        Self {
            project_id: project_id.into(),
            user_id: None,
        }
    }

    pub fn with_user(mut self, user_id: impl Into<String>) -> Self {
        self.user_id = Some(user_id.into());
        self
    }
}

/// 异步 handler 的返回类型。
pub type ToolFuture = BoxFuture<'static, ToolResult>;

/// 工具 handler：接收已解析的 JSON 参数与上下文，返回执行结果。
pub type ToolHandlerFn = dyn Fn(Value, ToolContext) -> ToolFuture + Send + Sync;

/// 一条已注册工具。
#[derive(Clone)]
pub struct RegisteredTool {
    pub definition: ToolDefinition,
    pub handler: Arc<ToolHandlerFn>,
}

/// 工具注册表。
#[derive(Default)]
pub struct ToolRegistry {
    inner: RwLock<HashMap<String, RegisteredTool>>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    fn read_map(&self) -> std::sync::RwLockReadGuard<'_, HashMap<String, RegisteredTool>> {
        self.inner.read().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn write_map(&self) -> std::sync::RwLockWriteGuard<'_, HashMap<String, RegisteredTool>> {
        self.inner.write().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 注册（同名覆盖，与 TS 版 `registerTool` 行为一致）。
    pub fn register(&self, definition: ToolDefinition, handler: Arc<ToolHandlerFn>) {
        let name = definition.function.name.clone();
        if self.read_map().contains_key(&name) {
            tracing::warn!(tool = %name, "工具已注册，将被覆盖");
        }
        self.write_map()
            .insert(name, RegisteredTool { definition, handler });
    }

    /// 便捷注册一个异步闭包。
    pub fn register_fn<F, Fut>(&self, definition: ToolDefinition, handler: F)
    where
        F: Fn(Value, ToolContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ToolResult> + Send + 'static,
    {
        let handler: Arc<ToolHandlerFn> = Arc::new(move |args, ctx| Box::pin(handler(args, ctx)));
        self.register(definition, handler);
    }

    /// 便捷注册一个同步闭包（只读查询等轻量工具常用）。
    pub fn register_sync<F>(&self, definition: ToolDefinition, handler: F)
    where
        F: Fn(Value, ToolContext) -> ToolResult + Send + Sync + 'static,
    {
        self.register_fn(definition, move |args, ctx| {
            let result = handler(args, ctx);
            async move { result }
        });
    }

    /// 注册一个实现 [`ReadOnlyTool`] 的内置工具。
    pub fn register_read_only(&self, tool: Arc<dyn ReadOnlyTool>) {
        let definition = tool.definition();
        let handler: Arc<ToolHandlerFn> = Arc::new(move |args, ctx| {
            let tool = Arc::clone(&tool);
            Box::pin(async move { tool.execute(args, ctx).await })
        });
        self.register(definition, handler);
    }

    /// 注销（插件卸载时调用）。
    pub fn unregister(&self, name: &str) -> bool {
        self.write_map().remove(name).is_some()
    }

    pub fn contains(&self, name: &str) -> bool {
        self.read_map().contains_key(name)
    }

    pub fn len(&self) -> usize {
        self.read_map().len()
    }

    pub fn is_empty(&self) -> bool {
        self.read_map().is_empty()
    }

    /// 全部工具定义（传给 LLM 的 `tools` 数组）。
    pub fn definitions(&self) -> Vec<ToolDefinition> {
        self.read_map()
            .values()
            .map(|tool| tool.definition.clone())
            .collect()
    }

    /// 按名称集合取定义（保持传入顺序；未知名称直接跳过，与 TS 版一致）。
    pub fn definitions_for(&self, names: &[String]) -> Vec<ToolDefinition> {
        let map = self.read_map();
        names
            .iter()
            .filter_map(|name| map.get(name).map(|tool| tool.definition.clone()))
            .collect()
    }

    pub fn definition(&self, name: &str) -> Option<ToolDefinition> {
        self.read_map()
            .get(name)
            .map(|tool| tool.definition.clone())
    }

    /// 按名称执行。未知工具返回失败结果（不 panic），
    /// 对应 TS `executeTool` 的 `{ success:false, result:'错误：未知工具' }`。
    pub async fn execute(&self, name: &str, args: Value, ctx: &ToolContext) -> ToolResult {
        // 先在锁内克隆 handler，再释放锁，避免跨 await 持有读写锁。
        let registered = self.read_map().get(name).cloned();
        match registered {
            Some(tool) => (tool.handler)(args, ctx.clone()).await,
            None => ToolResult::failure(
                String::new(),
                name,
                format!("错误：未知工具 \"{name}\""),
            ),
        }
    }

    /// 带调用 ID 的执行入口：结果里保留 tool_call_id，便于直接回填消息。
    pub async fn execute_for_call(
        &self,
        name: &str,
        tool_call_id: &str,
        args: Value,
        ctx: &ToolContext,
    ) -> ToolResult {
        let mut result = self.execute(name, args, ctx).await;
        if result.tool_call_id.is_empty() {
            result.tool_call_id = tool_call_id.to_string();
        }
        result
    }
}

/// 内置只读工具接口。
///
/// 对应 TS `tools/read-tools.ts` 里的 `RegisteredTool` 形状：
/// 每个实现只提供 `definition()` 与 `execute()`，注册时由
/// [`ToolRegistry::register_read_only`] 自动适配成异步 handler。
pub trait ReadOnlyTool: Send + Sync {
    fn definition(&self) -> ToolDefinition;

    /// 执行只读查询。`args` 是模型返回的已解析 JSON 参数。
    fn execute<'a>(&'a self, args: Value, ctx: ToolContext) -> BoxFuture<'a, ToolResult>;
}

/// 只读工具白名单名（对应 TS `tools/index.ts::READ_TOOL_NAMES`）。
///
/// 具体实现未移植；这里只固定名单，供业务 crate 注册/校验时引用。
pub const READ_TOOL_NAMES: &[&str] = &[
    "list_project_assets",
    "list_chapters",
    "read_chapter",
    "list_characters",
    "list_locations",
    "list_items",
    "list_foreshadows",
    "list_events",
    "list_outline",
    "list_reference_books",
    "read_reference_book",
    "list_notes",
];

/// 实体写工具白名单（对应 TS `ENTITY_TOOL_NAMES`，只有 create/update，没有 delete）。
pub const ENTITY_TOOL_NAMES: &[&str] = &[
    "create_character",
    "update_character",
    "create_foreshadow",
    "update_foreshadow",
    "create_location",
    "update_location",
    "create_item",
    "update_item",
    "set_outline_core_conflict",
    "set_chapter_outline",
    "set_outline_section",
];
