//! 插件管理工具 —— 对应 TS `apps/server/src/ai/tools/plugin-tools.ts`。
//!
//! 已移植：
//! - `list_local_plugins`：扫描本地插件目录，供 AI 查重；
//! - `create_plugin`：校验 id / manifest、生成内置模板、原子写入
//!   `<plugins_root>/local/<id>/`，再调用 Bun sidecar 的
//!   `POST /internal/plugins/mount` 即时挂载（对应 TS `host.addPluginEntry`）。
//!
//! 安全约束（与 TS 保持一致）：
//! - id 必须匹配 `^[a-z0-9]+(\.[a-z0-9]+)+$`，规划化后仍不合法直接拒绝；
//! - 写入目录固定为 `<plugins_root>/local/<id>`，词法校验防目录穿越；
//! - name / description / serverCode / webCode 有长度上限；
//! - manifest 校验语义对齐 `@novel/core` zod schema；
//! - 自定义源码默认禁用（`PLUGIN_ALLOW_CUSTOM_CODE=1` 才放行）；
//! - 不提供删除插件能力。

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use novel_ai::{ToolDefinition, ToolRegistry, ToolResult};
use novel_db::Db;
use serde_json::{json, Map, Value};

use crate::util::{failure, success};

/// 与 TS `PLUGIN_MODE_DIRS` 一致：四个模式目录都是插件来源。
const PLUGIN_MODE_DIRS: &[&str] = &["manual", "auto", "shared", "local"];

const MAX_PLUGIN_NAME_LENGTH: usize = 60;
const MAX_PLUGIN_DESCRIPTION_LENGTH: usize = 500;
const MAX_PLUGIN_CODE_LENGTH: usize = 200_000;

/// 权限白名单（对齐 `@novel/core` `PLUGIN_PERMISSIONS`）。
const PLUGIN_PERMISSIONS: &[&str] = &[
    "routes",
    "db:global",
    "db:project",
    "ai:tools",
    "ai:skills",
    "ai:agents",
    "ai:providers",
    "events",
    "settings",
    "scheduler",
];

/// Server 面 inject 白名单（对齐 `SERVER_SERVICES`）。
const SERVER_SERVICES: &[&str] = &[
    "routes", "services", "db", "ai", "events", "hooks", "settings", "scheduler", "prompt",
];

/// Web 面 inject 白名单（对齐 `WEB_SERVICES`）。
const WEB_SERVICES: &[&str] = &[
    "routes",
    "projectPanels",
    "commands",
    "settings",
    "editor",
    "toolbar",
    "selection",
    "skills",
    "chatRail",
    "workbench",
    "builtinBubble",
    "builtinPanel",
    "capability",
    "api",
];

/// 适用创作模式白名单（对齐 `PLUGIN_MODES`）。
const PLUGIN_MODES: &[&str] = &["manual", "auto", "shared"];

/// 插件工具运行环境。
///
/// `plugins_root` 与 `host_url` 来自 [`novel_core::Config`]；`allow_custom_code`
/// 来自 `PLUGIN_ALLOW_CUSTOM_CODE=1`（默认 false，对齐 TS 的自定义源码闸门）。
#[derive(Debug, Clone)]
pub struct PluginToolEnv {
    pub plugins_root: PathBuf,
    pub host_url: Option<String>,
    pub allow_custom_code: bool,
}

impl PluginToolEnv {
    /// 从进程环境构造（`PLUGIN_ALLOW_CUSTOM_CODE`）。
    pub fn new(plugins_root: impl Into<PathBuf>, host_url: Option<String>) -> Self {
        Self {
            plugins_root: plugins_root.into(),
            host_url,
            allow_custom_code: custom_code_allowed_from_env(),
        }
    }

    /// 从宿主配置构造。
    pub fn from_config(config: &novel_core::Config) -> Self {
        Self::new(config.plugins_root.clone(), config.plugin_host_url.clone())
    }
}

fn custom_code_allowed_from_env() -> bool {
    std::env::var("PLUGIN_ALLOW_CUSTOM_CODE")
        .map(|value| value == "1")
        .unwrap_or(false)
}

// ============================================================
// list_local_plugins
// ============================================================

fn list_definition() -> ToolDefinition {
    ToolDefinition::new(
        "list_local_plugins",
        "列出当前已安装的本地插件（apps/plugins/local/ 目录），创建新插件前可调用避免重复",
        json!({ "type": "object", "properties": {}, "required": [] }),
    )
}

pub(crate) fn register(registry: &ToolRegistry, _db: Arc<Db>) {
    registry.register_sync(list_definition(), |_args, _ctx| run());
}

fn run() -> ToolResult {
    let root = match plugins_root() {
        Some(root) => root,
        None => {
            return success(
                "list_local_plugins",
                "当前没有本地插件（apps/plugins/local/ 为空）",
            );
        }
    };

    let mut entries: Vec<Value> = Vec::new();
    for mode_dir in PLUGIN_MODE_DIRS {
        let mode_root = root.join(mode_dir);
        let Ok(read_dir) = std::fs::read_dir(&mode_root) else {
            continue;
        };
        let mut children: Vec<PathBuf> = read_dir
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.is_dir())
            .collect();
        children.sort();

        for dir in children {
            let manifest_path = dir.join("plugin.json");
            if !manifest_path.exists() {
                continue;
            }
            let Ok(raw_text) = std::fs::read_to_string(&manifest_path) else {
                continue;
            };
            let Ok(raw) = serde_json::from_str::<Value>(&raw_text) else {
                continue;
            };
            let Some(raw) = raw.as_object() else {
                continue;
            };

            let dir_name = dir
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_string();
            let server_entry = string_field(raw, "serverEntry")
                .unwrap_or_else(|| "./server/index.ts".to_string());
            let web_entry =
                string_field(raw, "webEntry").unwrap_or_else(|| "./web/index.tsx".to_string());
            if !is_safe_entry_path(&dir, &server_entry) || !is_safe_entry_path(&dir, &web_entry) {
                continue;
            }

            let id = string_field(raw, "id")
                .filter(|id| !id.is_empty())
                .unwrap_or(dir_name);
            let mut entry = Map::new();
            entry.insert("id".to_string(), json!(id));
            if let Some(name) = raw.get("name").filter(|value| !value.is_null()) {
                entry.insert("name".to_string(), name.clone());
            }
            if let Some(description) = raw.get("description").filter(|value| !value.is_null()) {
                entry.insert("description".to_string(), description.clone());
            }
            entries.push(Value::Object(entry));
        }
    }

    if entries.is_empty() {
        return success(
            "list_local_plugins",
            "当前没有本地插件（apps/plugins/local/ 为空）",
        );
    }

    match serde_json::to_string(&entries) {
        Ok(text) => success("list_local_plugins", text),
        Err(err) => crate::util::execution_failure("list_local_plugins", err),
    }
}

fn string_field(raw: &Map<String, Value>, key: &str) -> Option<String> {
    raw.get(key).and_then(Value::as_str).map(ToString::to_string)
}

/// 解析插件根目录（包含 manual/auto/shared/local 四个子目录）。
///
/// 顺序与 TS 一致：`PLUGINS_ROOT` → `PLUGINS_DIR` → 从当前目录/可执行文件
/// 向上查找 `apps/plugins`。
fn plugins_root() -> Option<PathBuf> {
    if let Ok(root) = std::env::var("PLUGINS_ROOT") {
        if !root.trim().is_empty() {
            return Some(PathBuf::from(root));
        }
    }
    if let Ok(root) = std::env::var("PLUGINS_DIR") {
        if !root.trim().is_empty() {
            return Some(PathBuf::from(root));
        }
    }

    let mut starts: Vec<PathBuf> = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        starts.push(cwd);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            starts.push(parent.to_path_buf());
        }
    }
    starts.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")));

    for start in starts {
        for ancestor in start.ancestors() {
            let candidate = ancestor.join("apps").join("plugins");
            if candidate.is_dir() {
                return Some(candidate);
            }
        }
    }
    None
}

/// 仅允许插件目录内的相对路径（拒绝绝对路径与 `..`）。
fn is_safe_entry_path(dir: &Path, entry: &str) -> bool {
    if entry.trim().is_empty() {
        return false;
    }
    let entry_path = Path::new(entry);
    if entry_path.is_absolute() {
        return false;
    }
    if entry_path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return false;
    }
    let normalized = entry.replace('\\', "/");
    if normalized.split('/').any(|segment| segment == "..") {
        return false;
    }
    let full = lexical_resolve(&dir.join(normalized));
    full.starts_with(lexical_resolve(dir))
}

/// 纯词法 resolve（不访问文件系统），用于路径包含判断。
fn lexical_resolve(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

// ============================================================
// create_plugin
// ============================================================

fn create_definition() -> ToolDefinition {
    ToolDefinition::new(
        "create_plugin",
        "创建/安装一个新的插件（模块化功能扩展）。AI 对话可直接创建插件：传入 id（反向域名风格）、name、可选描述/权限/依赖，以及可选的 serverCode/webCode（缺省用通用模板：KV CRUD 路由 + 项目面板 + 设置区）。创建后写入 apps/plugins/local/{id}/ 并尝试运行时挂载。",
        json!({
            "type": "object",
            "properties": {
                "id": { "type": "string", "description": "插件 id，反向域名风格，如 novel.worldbuilding（小写字母数字+点）" },
                "name": { "type": "string", "description": "插件展示名称，如「世界观建造师」" },
                "description": { "type": "string", "description": "插件描述" },
                "permissions": {
                    "type": "array",
                    "items": {
                        "type": "string",
                        "enum": ["routes", "db:global", "db:project", "ai:tools", "ai:skills", "ai:agents", "ai:providers", "events", "settings", "scheduler"]
                    },
                    "description": "权限声明（可选，默认 routes/db:project/ai:tools/events）"
                },
                "dependsOn": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "依赖的其他插件 id（可选）"
                },
                "serverCode": { "type": "string", "description": "自定义 Server 面源码（TS，export { name, inject, apply(ctx) }）。缺省用通用模板" },
                "webCode": { "type": "string", "description": "自定义 Web 面源码（TSX，export { name, apply(ctx) }）。缺省用通用模板" }
            },
            "required": ["id", "name"]
        }),
    )
}

/// 注册 `create_plugin`（不做删除类能力）。
pub(crate) fn register_create_plugin(registry: &ToolRegistry, env: PluginToolEnv) {
    let env = Arc::new(env);
    registry.register_fn(create_definition(), move |args, _ctx| {
        let env = Arc::clone(&env);
        async move { create_plugin(&args, env.as_ref()).await }
    });
}

/// `create_plugin` 实现。返回文本与 `success` 语义对齐 TS（TS 版无 entity）。
async fn create_plugin(args: &Value, env: &PluginToolEnv) -> ToolResult {
    const NAME: &str = "create_plugin";

    let server_code = opt_str(args, "serverCode");
    let web_code = opt_str(args, "webCode");

    // ★ 自定义源码闸门（与 TS 一致）：自定义源码会在宿主进程内 import 执行。
    let has_custom_code = server_code
        .as_deref()
        .map(|code| !code.is_empty())
        .unwrap_or(false)
        || web_code
            .as_deref()
            .map(|code| !code.is_empty())
            .unwrap_or(false);
    if has_custom_code && !env.allow_custom_code {
        return failure(
            NAME,
            "自定义插件源码创建已被安全策略禁用（省略 serverCode/webCode 可使用内置固定模板；如确需自定义，请设置环境变量 PLUGIN_ALLOW_CUSTOM_CODE=1 后重试）",
        );
    }

    // 1. 安全校验 + id 规范化（LLM 常生成带连字符/下划线的 id，自动归一化）。
    let raw_id = string_arg(args, "id").trim().to_lowercase();
    let id: String = raw_id
        .chars()
        .filter(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || *ch == '.')
        .collect();
    let name = string_arg(args, "name").trim().to_string();

    if name.is_empty() || utf16_len(&name) > MAX_PLUGIN_NAME_LENGTH {
        return failure(
            NAME,
            format!("插件名称长度必须在 1-{MAX_PLUGIN_NAME_LENGTH} 字符之间"),
        );
    }
    let description = opt_str(args, "description");
    if let Some(desc) = description.as_deref() {
        if !desc.is_empty() && utf16_len(desc) > MAX_PLUGIN_DESCRIPTION_LENGTH {
            return failure(
                NAME,
                format!("插件描述过长（上限 {MAX_PLUGIN_DESCRIPTION_LENGTH} 字符）"),
            );
        }
    }
    if server_code
        .as_deref()
        .map(|code| utf16_len(code) > MAX_PLUGIN_CODE_LENGTH)
        .unwrap_or(false)
        || web_code
            .as_deref()
            .map(|code| utf16_len(code) > MAX_PLUGIN_CODE_LENGTH)
            .unwrap_or(false)
    {
        return failure(
            NAME,
            format!("插件源码过长（单面上限 {MAX_PLUGIN_CODE_LENGTH} 字符）"),
        );
    }
    if !id_pattern_matches(&id) {
        let normalized_note = if id != raw_id {
            format!("（已尝试归一化为 \"{id}\" 仍不合法）")
        } else {
            String::new()
        };
        return failure(
            NAME,
            format!(
                "插件 id 非法：必须为反向域名风格（仅小写字母数字和点，如 novel.worldbuilding）。收到 \"{raw_id}\"{normalized_note}"
            ),
        );
    }
    let prefix_note = if id != raw_id {
        format!("（id 已自动归一化：{raw_id} → {id}）")
    } else {
        String::new()
    };
    if name.is_empty() {
        return failure(NAME, "缺少插件名称（name）");
    }

    let permissions = match arg(args, "permissions") {
        None | Some(Value::Null) => json!(["routes", "db:project", "ai:tools", "events"]),
        Some(value) => value.clone(),
    };
    let depends_on = match arg(args, "dependsOn") {
        None | Some(Value::Null) => json!([]),
        Some(value) => value.clone(),
    };

    create_plugin_internal(
        id,
        name,
        description,
        permissions,
        depends_on,
        server_code,
        web_code,
        env,
        prefix_note,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn create_plugin_internal(
    id: String,
    name: String,
    description: Option<String>,
    permissions: Value,
    depends_on: Value,
    server_code: Option<String>,
    web_code: Option<String>,
    env: &PluginToolEnv,
    prefix_note: String,
) -> ToolResult {
    const NAME: &str = "create_plugin";

    // ★ 目录使用完整规范化 id（含点号），杜绝短 id 目录碰撞覆盖。
    let local_dir = env.plugins_root.join("local");
    let dir = local_dir.join(&id);
    let local_root = lexical_resolve(&local_dir);
    let resolved_dir = lexical_resolve(&dir);
    if resolved_dir == local_root || !resolved_dir.starts_with(&local_root) {
        return failure(NAME, "插件路径非法（目录越界）");
    }
    if dir.exists() || plugin_id_exists(&env.plugins_root, &id) {
        return failure(
            NAME,
            format!(
                "插件 {id} 已存在（拒绝覆盖）。如需重建，请先删除 apps/plugins/local/{id}/ 后重试"
            ),
        );
    }

    // 2. manifest
    let manifest = json!({
        "id": id,
        "name": name,
        "description": description.clone().unwrap_or_else(|| "由 AI 对话创建的插件".to_string()),
        "version": "0.1.0",
        "permissions": permissions,
        "dependsOn": depends_on,
        "server": { "inject": ["routes", "db", "ai", "events"] },
        "web": { "inject": ["projectPanels", "commands", "settings"] },
        "serverEntry": "./server/index.ts",
        "webEntry": "./web/index.tsx",
    });
    if let Err(issues) = validate_manifest(&manifest) {
        return failure(
            NAME,
            format!("manifest 校验失败: 插件 manifest 校验失败: {issues}"),
        );
    }

    // 3. 原子写文件：先写临时目录，全部成功后 rename 到正式目录。
    let tmp_dir = local_dir.join(format!(
        ".tmp-{}-{}",
        id.replace('.', "-"),
        now_millis()
    ));
    if let Err(err) = write_plugin_files(
        &tmp_dir,
        &dir,
        &manifest,
        &id,
        &name,
        server_code.as_deref(),
        web_code.as_deref(),
    ) {
        let _ = fs::remove_dir_all(&tmp_dir);
        return failure(NAME, format!("写入插件文件失败: {err}"));
    }

    // 4. 运行时挂载（sidecar 已配置时）。
    let Some(base) = env
        .host_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return success(
            NAME,
            format!(
                "{prefix_note}插件「{name}」（{id}）已创建，文件位于 apps/plugins/local/{id}/。重启 server 后自动加载（Web 面板构建时自动收集）。"
            ),
        );
    };

    match mount_plugin(base, &id, &name, description.as_deref(), &dir).await {
        MountOutcome::Mounted => success(
            NAME,
            format!(
                "{prefix_note}✅ 插件「{name}」（{id}）已创建并挂载。文件位于 apps/plugins/local/{id}/。非路由扩展点（AI 工具/事件/面板/设置）已生效；若含新增路由，请重启 server 后完全生效（Hono 限制）。web 面板在 vite dev 下自动出现，刷新页面可见。"
            ),
        ),
        MountOutcome::NotMounted(error) => success(
            NAME,
            format!(
                "插件 {id} 已创建（文件已写入 apps/plugins/local/{id}/），但运行时挂载未生效: {error}。重启 server 后自动加载。"
            ),
        ),
        MountOutcome::RequestFailed(error) => success(
            NAME,
            format!(
                "{prefix_note}插件 {id} 已创建（文件已写入），运行时挂载失败: {error}。重启 server 后自动加载。"
            ),
        ),
    }
}

/// 写插件目录（临时目录 → rename）。对应 TS 的三次 writeFileSync + renameSync。
#[allow(clippy::too_many_arguments)]
fn write_plugin_files(
    tmp_dir: &Path,
    dir: &Path,
    manifest: &Value,
    id: &str,
    name: &str,
    server_code: Option<&str>,
    web_code: Option<&str>,
) -> std::io::Result<()> {
    fs::create_dir_all(tmp_dir.join("server"))?;
    fs::create_dir_all(tmp_dir.join("web"))?;

    let manifest_json = serde_json::to_string_pretty(manifest).map_err(std::io::Error::other)?;
    fs::write(tmp_dir.join("plugin.json"), manifest_json)?;

    // TS: args.serverCode ?? serverTemplate(id, name) —— 空串也按用户源码写入。
    let server_source = match server_code {
        Some(code) => code.to_string(),
        None => server_template(id, name),
    };
    fs::write(tmp_dir.join("server").join("index.ts"), server_source)?;

    let web_source = match web_code {
        Some(code) => code.to_string(),
        None => web_template(id, name),
    };
    fs::write(tmp_dir.join("web").join("index.tsx"), web_source)?;

    fs::rename(tmp_dir, dir)?;
    Ok(())
}

// ============================================================
// sidecar 挂载
// ============================================================

enum MountOutcome {
    /// 宿主返回 `{ ok: true }`。
    Mounted,
    /// 宿主返回 `{ ok: false, error }`（挂载门拒绝）。
    NotMounted(String),
    /// 网络 / 解析失败（sidecar 不可达等）。
    RequestFailed(String),
}

async fn mount_plugin(
    base: &str,
    id: &str,
    name: &str,
    description: Option<&str>,
    dir: &Path,
) -> MountOutcome {
    let url = format!("{}/internal/plugins/mount", base.trim_end_matches('/'));
    let body = json!({
        "id": id,
        "name": name,
        "description": description,
        "path": dir.to_string_lossy(),
    });

    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
    {
        Ok(client) => client,
        Err(err) => return MountOutcome::RequestFailed(err.to_string()),
    };
    let response = match client.post(&url).json(&body).send().await {
        Ok(response) => response,
        Err(err) => return MountOutcome::RequestFailed(err.to_string()),
    };
    let status = response.status();
    let text = match response.text().await {
        Ok(text) => text,
        Err(err) => return MountOutcome::RequestFailed(err.to_string()),
    };
    let parsed = serde_json::from_str::<Value>(&text).ok();
    let ok = parsed
        .as_ref()
        .and_then(|value| value.get("ok"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if ok {
        return MountOutcome::Mounted;
    }

    let error = parsed
        .as_ref()
        .and_then(|value| value.get("error"))
        .map(|error| match error {
            Value::String(text) => text.clone(),
            other => other
                .get("message")
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .unwrap_or_else(|| other.to_string()),
        })
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| format!("sidecar 返回 {status}"));
    MountOutcome::NotMounted(error)
}

// ============================================================
// 模板（逐字对齐 TS `serverTemplate` / `webTemplate`）
// ============================================================

/// 生成代码/注释用的安全文本：剥离引号、反引号、模板语法等字符，限长。
fn comment_safe(input: &str, max_len: usize) -> String {
    let cleaned: String = input
        .chars()
        .filter(|ch| !matches!(ch, '`' | '"' | '\'' | '\\' | '$' | '<' | '>' | '{' | '}'))
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let sliced: String = collapsed.chars().take(max_len).collect();
    if sliced.is_empty() {
        "AI 插件".to_string()
    } else {
        sliced
    }
}

/// 安全的 JS 字符串字面量：把任意输入嵌入生成代码的字符串位置。
fn js_string_literal(input: &str) -> String {
    serde_json::to_string(input)
        .unwrap_or_else(|_| "\"\"".to_string())
        .replace('\'', "\\u0027")
}

fn component_name(short_id: &str) -> String {
    let mut chars = short_id.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

/// 通用插件模板（server 面）：KV CRUD 路由 + AI 工具 + 事件示例。
fn server_template(id: &str, name: &str) -> String {
    let short_id = id.split('.').next_back().unwrap_or("item");
    let safe_name = comment_safe(name, MAX_PLUGIN_NAME_LENGTH);
    let name_lit = js_string_literal(name);
    r###"// @@SAFE_NAME@@ —— 由 AI 对话创建（create_plugin 工具）
import { Hono } from 'hono';
import type { ServerPluginContext } from '@novel/core';

export const name = '@@ID@@';
export const inject = ['routes', 'db', 'ai', 'events'];

export function apply(ctx: ServerPluginContext): void {
  const router = new Hono();

  // 列表：从插件 KV 读取（项目隔离）
  router.get('/', async (c) => {
    const projectId = c.req.header('x-project-id');
    const items = ctx.db.kv.list('@@ID@@', 'item:', { projectId });
    return c.json({ items: items.map((f) => f.value) });
  });

  // 创建：写入插件 KV
  router.post('/', async (c) => {
    const projectId = c.req.header('x-project-id');
    if (!projectId) return c.json({ error: '缺少 X-Project-Id 头' }, 400);
    const body = await c.req.json<{ name?: string; note?: string }>();
    if (!body.name) return c.json({ error: 'name 必填' }, 400);
    const id = `@@DOLLAR@@{Date.now()}-@@DOLLAR@@{Math.random().toString(36).slice(2, 8)}`;
    const item = { id, name: body.name, note: body.note ?? '', createdAt: Date.now() };
    await ctx.db.kv.set('@@ID@@', `item:@@DOLLAR@@{id}`, item, { projectId });
    return c.json({ item });
  });

  router.delete('/:id', async (c) => {
    const projectId = c.req.header('x-project-id');
    await ctx.db.kv.delete('@@ID@@', `item:@@DOLLAR@@{c.req.param('id')}`, { projectId });
    return c.json({ ok: true });
  });

  ctx.effect(() => ctx.routes.register('/api/plugins/@@SHORT_ID@@', router), '@@ID@@: routes');

  // AI 工具：创建条目
  ctx.ai.tools.register(
    { type: 'function', function: { name: 'create_@@SHORT_ID@@', description: '创建一条@@NAME_LIT@@记录', parameters: { type: 'object', properties: { name: { type: 'string', description: '名称' }, note: { type: 'string', description: '备注' } }, required: ['name'] } } },
    async (args, toolCtx) => {
      const itemId = `@@DOLLAR@@{Date.now()}-@@DOLLAR@@{Math.random().toString(36).slice(2, 8)}`;
      const item = { id: itemId, name: String(args.name ?? ''), note: String(args.note ?? ''), createdAt: Date.now() };
      await ctx.db.kv.set('@@ID@@', `item:@@DOLLAR@@{itemId}`, item, { projectId: toolCtx.projectId });
      return { success: true, result: JSON.stringify(item), entity: { type: 'outline' as never, action: 'create', id: itemId, name: item.name } };
    },
  );

  // 事件订阅示例：章节保存时计数
  ctx.events.on('chapter.saved', async (payload: { projectId: string }) => {
    const count = ctx.db.kv.get<number>('@@ID@@', 'stats.chapters', { projectId: payload.projectId }) ?? 0;
    await ctx.db.kv.set('@@ID@@', 'stats.chapters', count + 1, { projectId: payload.projectId });
  });

  ctx.logger.info(@@NAME_LIT@@ + ' Server 面已挂载');
}
"###
    // 先替换结构 token，再替换用户文案 token（避免文案里出现 @@ID@@ 之类被误替换）。
    .replace("@@ID@@", id)
    .replace("@@SHORT_ID@@", short_id)
    .replace("@@DOLLAR@@", "$")
    .replace("@@SAFE_NAME@@", &safe_name)
    .replace("@@NAME_LIT@@", &name_lit)
}

/// 通用插件模板（web 面）：项目面板 + 设置 section。
fn web_template(id: &str, name: &str) -> String {
    let short_id = id.split('.').next_back().unwrap_or("item");
    let safe_name = comment_safe(name, MAX_PLUGIN_NAME_LENGTH);
    let name_lit = js_string_literal(name);
    // 对齐 TS `${shortId[0].toUpperCase()}${shortId.slice(1)}Panel`。
    let component = format!("{}Panel", component_name(short_id));
    r###"// @@SAFE_NAME@@ —— 由 AI 对话创建（create_plugin 工具）
import React from 'react';
import { Sparkles } from 'lucide-react';
import type { WebPluginContext, WebApiFetch } from '@novel/core/web';

// ★ 带鉴权 API（C7）：服务端 /api/plugins/* 默认要求登录，必须经 ctx.api 访问
let apiFetch: WebApiFetch = (path, init) => fetch(path, init);

function @@COMPONENT@@() {
  const [items, setItems] = React.useState<Array<{ id: string; name: string; note: string }>>([]);
  const [loading, setLoading] = React.useState(true);
  const [name, setName] = React.useState('');

  const load = React.useCallback(() => {
    setLoading(true);
    apiFetch('/api/plugins/@@SHORT_ID@@')
      .then((r) => r.json())
      .then((data) => setItems(data.items ?? []))
      .catch((err) => console.warn('[@@ID@@] 加载失败', err))
      .finally(() => setLoading(false));
  }, []);

  React.useEffect(load, [load]);

  const create = async () => {
    if (!name.trim()) return;
    await apiFetch('/api/plugins/@@SHORT_ID@@', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ name: name.trim() }),
    });
    setName('');
    load();
  };

  return (
    <div className="p-4 space-y-3 overflow-y-auto">
      <div className="flex gap-2">
        <input value={name} onChange={(e) => setName(e.target.value)} placeholder="新条目..." className="flex-1 px-3 py-1.5 rounded-lg border text-sm" onKeyDown={(e) => e.key === 'Enter' && create()} />
        <button onClick={create} className="px-3 py-1.5 rounded-lg text-sm" style={{ background: 'hsl(var(--primary))', color: '#fff' }}>新增</button>
      </div>
      {loading && <div className="text-sm opacity-60">加载中...</div>}
      {!loading && items.length === 0 && <div className="text-sm opacity-60">暂无条目，输入名称创建一个</div>}
      {items.map((it) => (
        <div key={it.id} className="rounded-lg border p-3">
          <div className="font-medium">{it.name}</div>
          {it.note && <div className="text-xs opacity-60 mt-0.5">{it.note}</div>}
        </div>
      ))}
    </div>
  );
}

export const name = '@@ID@@';
export const inject = ['projectPanels', 'commands', 'settings'];

export function apply(ctx: WebPluginContext): void {
  apiFetch = ctx.api; // 注入带鉴权 fetch（C7）
  ctx.registerProjectPanel({ key: '@@SHORT_ID@@', label: @@NAME_LIT@@, icon: Sparkles, Component: @@COMPONENT@@, width: 480, height: 640 });
  ctx.registerSettingsSection({
    key: '@@ID@@.settings',
    title: @@NAME_LIT@@,
    description: '在设置页管理' + @@NAME_LIT@@ + '（与工作台面板共享同一份数据）',
    icon: Sparkles,
    category: 'plugins',
    Component: @@COMPONENT@@,
  });
  ctx.registerCommand({ id: '@@ID@@.add', title: '打开' + @@NAME_LIT@@, keywords: [@@NAME_LIT@@], run: () => { window.dispatchEvent(new CustomEvent('nm:open-panel', { detail: { key: '@@SHORT_ID@@' } })); } });
  ctx.logger.info(@@NAME_LIT@@ + ' Web 面已挂载');
}
"###
    .replace("@@ID@@", id)
    .replace("@@SHORT_ID@@", short_id)
    .replace("@@COMPONENT@@", &component)
    .replace("@@SAFE_NAME@@", &safe_name)
    .replace("@@NAME_LIT@@", &name_lit)
}

// ============================================================
// 参数 / 校验辅助
// ============================================================

fn arg<'a>(args: &'a Value, key: &str) -> Option<&'a Value> {
    args.as_object().and_then(|map| map.get(key))
}

/// `String(args[key] ?? '')` 的等价物（null/缺失 → 空串）。
fn string_arg(args: &Value, key: &str) -> String {
    match arg(args, key) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => match other {
            Value::Bool(flag) => flag.to_string(),
            Value::Number(number) => number.to_string(),
            Value::Array(_) | Value::Object(_) => {
                serde_json::to_string(other).unwrap_or_else(|_| String::new())
            }
            _ => String::new(),
        },
    }
}

/// 仅取字符串参数（缺失 / null / 非字符串 → None）。
fn opt_str(args: &Value, key: &str) -> Option<String> {
    arg(args, key)
        .and_then(Value::as_str)
        .map(ToString::to_string)
}

/// TS `.length` 是 UTF-16 码元数；用 encode_utf16 对齐。
fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `^[a-z0-9]+(\.[a-z0-9]+)+$`
fn id_pattern_matches(id: &str) -> bool {
    if id.is_empty() {
        return false;
    }
    let mut segments = 0usize;
    for segment in id.split('.') {
        segments += 1;
        if segment.is_empty()
            || !segment
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit())
        {
            return false;
        }
    }
    segments >= 2
}

fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

/// 扫描四个模式目录，判断是否存在同 id 插件（对应 TS `listLocalPlugins().some(...)`）。
fn plugin_id_exists(plugins_root: &Path, id: &str) -> bool {
    for mode_dir in PLUGIN_MODE_DIRS {
        let mode_root = plugins_root.join(mode_dir);
        let Ok(read_dir) = fs::read_dir(&mode_root) else {
            continue;
        };
        for entry in read_dir.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let manifest_path = dir.join("plugin.json");
            let Ok(raw_text) = fs::read_to_string(&manifest_path) else {
                continue;
            };
            let Ok(raw) = serde_json::from_str::<Value>(&raw_text) else {
                continue;
            };
            let entry_id = raw
                .get("id")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| {
                    entry.file_name().to_string_lossy().into_owned()
                });
            if entry_id == id {
                return true;
            }
        }
    }
    false
}

/// `@novel/core` `validateManifest` 的 Rust 等价物（返回 issues 字符串，空串表示通过）。
fn validate_manifest(raw: &Value) -> Result<(), String> {
    let mut issues: Vec<String> = Vec::new();
    let Some(obj) = raw.as_object() else {
        return Err("Expected object, received non-object".to_string());
    };

    // id
    match obj.get("id") {
        None => issues.push("id: Required".to_string()),
        Some(Value::String(text)) => {
            if text.is_empty() {
                issues.push("id: String must contain at least 1 character(s)".to_string());
            } else if !id_pattern_matches(text) {
                issues.push("id: id 必须为反向域名风格（如 novel.worldbuilding）".to_string());
            }
        }
        Some(_) => issues.push("id: Expected string, received non-string".to_string()),
    }

    // name
    match obj.get("name") {
        None => issues.push("name: Required".to_string()),
        Some(Value::String(text)) if text.is_empty() => {
            issues.push("name: String must contain at least 1 character(s)".to_string())
        }
        Some(Value::String(_)) => {}
        Some(_) => issues.push("name: Expected string, received non-string".to_string()),
    }

    // description（可选字符串）
    if let Some(value) = obj.get("description") {
        if !value.is_string() {
            issues.push("description: Expected string, received non-string".to_string());
        }
    }

    // version（必填 semver）
    match obj.get("version") {
        None => issues.push("version: Required".to_string()),
        Some(Value::String(text)) if !semver_prefix_ok(text) => {
            issues.push("version: version 必须为 semver".to_string())
        }
        Some(Value::String(_)) => {}
        Some(_) => issues.push("version: Expected string, received non-string".to_string()),
    }

    // minHostVersion（可选 semver）
    if let Some(value) = obj.get("minHostVersion") {
        match value {
            Value::String(text) if semver_prefix_ok(text) => {}
            Value::String(_) => {
                issues.push("minHostVersion: minHostVersion 必须为 semver".to_string())
            }
            _ => issues.push("minHostVersion: Expected string, received non-string".to_string()),
        }
    }

    // dependsOn（可选 string[]，元素非空）
    if let Some(value) = obj.get("dependsOn") {
        match value {
            Value::Array(items) => {
                for (index, item) in items.iter().enumerate() {
                    match item {
                        Value::String(text) if !text.is_empty() => {}
                        Value::String(_) => issues.push(format!(
                            "dependsOn.{index}: String must contain at least 1 character(s)"
                        )),
                        _ => issues.push(format!(
                            "dependsOn.{index}: Expected string, received non-string"
                        )),
                    }
                }
            }
            _ => issues.push("dependsOn: Expected array, received non-array".to_string()),
        }
    }

    // modes（可选枚举数组）
    if let Some(value) = obj.get("modes") {
        match value {
            Value::Array(items) => {
                for (index, item) in items.iter().enumerate() {
                    if !item
                        .as_str()
                        .map(|text| PLUGIN_MODES.contains(&text))
                        .unwrap_or(false)
                    {
                        issues.push(format!(
                            "modes.{index}: Invalid enum value. Expected 'manual' | 'auto' | 'shared'"
                        ));
                    }
                }
            }
            _ => issues.push("modes: Expected array, received non-array".to_string()),
        }
    }

    // permissions（枚举数组，zod default []）
    if let Some(value) = obj.get("permissions") {
        validate_enum_array(value, "permissions", PLUGIN_PERMISSIONS, &mut issues);
    }

    // server（可选对象）
    if let Some(value) = obj.get("server") {
        match value.as_object() {
            Some(server) => {
                if let Some(entry) = server.get("entry") {
                    if !entry.is_string() {
                        issues.push("server.entry: Expected string, received non-string".to_string());
                    }
                }
                if let Some(inject) = server.get("inject") {
                    validate_enum_array(inject, "server.inject", SERVER_SERVICES, &mut issues);
                }
            }
            None => issues.push("server: Expected object, received non-object".to_string()),
        }
    }

    // web（可选对象）
    if let Some(value) = obj.get("web") {
        match value.as_object() {
            Some(web) => {
                if let Some(entry) = web.get("entry") {
                    if !entry.is_string() {
                        issues.push("web.entry: Expected string, received non-string".to_string());
                    }
                }
                if let Some(inject) = web.get("inject") {
                    validate_enum_array(inject, "web.inject", WEB_SERVICES, &mut issues);
                }
            }
            None => issues.push("web: Expected object, received non-object".to_string()),
        }
    }

    // db（可选对象）
    if let Some(value) = obj.get("db") {
        match value.as_object() {
            Some(db) => {
                for key in ["globalMigrations", "projectMigrations"] {
                    if let Some(entry) = db.get(key) {
                        if !entry.is_string() {
                            issues.push(format!("db.{key}: Expected string, received non-string"));
                        }
                    }
                }
            }
            None => issues.push("db: Expected object, received non-object".to_string()),
        }
    }

    // serverEntry / webEntry（可选安全相对路径）
    for key in ["serverEntry", "webEntry"] {
        if let Some(value) = obj.get(key) {
            match value {
                Value::String(text) if safe_entry_string(text) => {}
                Value::String(_) => issues.push(format!(
                    "{key}: entry 必须为插件目录内的相对路径（不允许绝对路径或 .. 穿越）"
                )),
                _ => issues.push(format!("{key}: Expected string, received non-string")),
            }
        }
    }

    if issues.is_empty() {
        Ok(())
    } else {
        Err(issues.join("; "))
    }
}

fn validate_enum_array(value: &Value, path: &str, allowed: &[&str], issues: &mut Vec<String>) {
    match value {
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                if !item
                    .as_str()
                    .map(|text| allowed.contains(&text))
                    .unwrap_or(false)
                {
                    issues.push(format!(
                        "{path}.{index}: Invalid enum value. Expected one of {allowed:?}"
                    ));
                }
            }
        }
        _ => issues.push(format!("{path}: Expected array, received non-array")),
    }
}

/// zod `safeEntryPath`：非空、非绝对路径、不含 `..` 段。
fn safe_entry_string(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with('/') {
        return false;
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return false;
    }
    !trimmed
        .replace('\\', "/")
        .split('/')
        .any(|segment| segment == "..")
}

/// `^\d+\.\d+\.\d+`（前三段数字；第三段后续后缀允许，如 1.2.3-beta）。
fn semver_prefix_ok(value: &str) -> bool {
    let mut parts = value.splitn(3, '.');
    let (Some(major), Some(minor), Some(patch)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !major.is_empty()
        && major.chars().all(|ch| ch.is_ascii_digit())
        && !minor.is_empty()
        && minor.chars().all(|ch| ch.is_ascii_digit())
        && patch
            .chars()
            .next()
            .map(|ch| ch.is_ascii_digit())
            .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_path_must_stay_inside_plugin_dir() {
        let dir = Path::new("C:/repo/apps/plugins/local/novel.demo");
        assert!(is_safe_entry_path(dir, "./server/index.ts"));
        assert!(!is_safe_entry_path(dir, "../evil.ts"));
        assert!(!is_safe_entry_path(dir, "server/../../evil.ts"));
        assert!(!is_safe_entry_path(dir, "C:/Windows/system32/x.ts"));
    }

    #[test]
    fn id_pattern_accepts_reverse_domain_only() {
        assert!(id_pattern_matches("novel.worldbuilding"));
        assert!(id_pattern_matches("a.b"));
        assert!(id_pattern_matches("novel.test123.items"));
        assert!(!id_pattern_matches("novel"));
        assert!(!id_pattern_matches("Novel.World"));
        assert!(!id_pattern_matches("novel..items"));
        assert!(!id_pattern_matches(".novel.items"));
        assert!(!id_pattern_matches("novel.items."));
        assert!(!id_pattern_matches("../evil"));
        assert!(!id_pattern_matches("novel/items"));
    }

    #[test]
    fn normalization_drops_separators_and_case() {
        assert_eq!(normalize_id("Novel.Test-Items"), "novel.testitems");
        assert_eq!(normalize_id(" ../novel.items "), "..novel.items");
        // 归一化后仍非法（连续点）→ 拒绝。
        assert!(!id_pattern_matches("novel...items"));
    }

    #[test]
    fn templates_contain_expected_markers() {
        let server = server_template("novel.demo", "我的<插件>'");
        assert!(server.contains("import { Hono } from 'hono';"));
        assert!(server.contains("export const name = 'novel.demo';"));
        assert!(server.contains("ctx.routes.register('/api/plugins/demo'"));
        assert!(server.contains("name: 'create_demo'"));
        assert!(server.contains("ctx.ai.tools.register("));
        assert!(server.contains("ctx.events.on('chapter.saved'"));
        // JS 模板字符串的 `${...}` 必须原样保留。
        assert!(server.contains("`${Date.now()}-${Math.random().toString(36).slice(2, 8)}`"));
        // 名称经 JSON 字面量转义（单引号被替换为 \\u0027）。
        assert!(server.contains("ctx.logger.info(\"我的<插件>\\u0027\" + ' Server 面已挂载');"));
        // 注释里剥离了特殊字符。
        assert!(server.contains("// 我的插件 —— 由 AI 对话创建"));

        let web = web_template("novel.demo", "我的<插件>'");
        assert!(web.contains("function DemoPanel()"));
        assert!(web.contains("ctx.registerProjectPanel({ key: 'demo', label: \"我的<插件>\\u0027\""));
        assert!(web.contains("Component: DemoPanel"));
        assert!(web.contains("ctx.registerSettingsSection({"));
        assert!(web.contains("ctx.registerCommand({ id: 'novel.demo.add'"));
        assert!(web.contains("apiFetch('/api/plugins/demo')"));
    }

    #[test]
    fn manifest_validation_matches_core_schema() {
        let valid = json!({
            "id": "novel.demo",
            "name": "演示",
            "version": "0.1.0",
            "permissions": ["routes", "db:project"],
            "dependsOn": [],
            "server": { "inject": ["routes", "db", "ai", "events"] },
            "web": { "inject": ["projectPanels", "commands", "settings"] },
            "serverEntry": "./server/index.ts",
            "webEntry": "./web/index.tsx",
        });
        assert!(validate_manifest(&valid).is_ok());

        let bad_permission = json!({
            "id": "novel.demo",
            "name": "演示",
            "version": "0.1.0",
            "permissions": ["fs:root"],
        });
        let issues = validate_manifest(&bad_permission).unwrap_err();
        assert!(issues.contains("permissions.0"), "{issues}");

        let bad_id = json!({ "id": "novel", "name": "演示", "version": "0.1.0" });
        assert!(validate_manifest(&bad_id).is_err());

        let bad_version = json!({ "id": "novel.demo", "name": "演示", "version": "latest" });
        assert!(validate_manifest(&bad_version)
            .unwrap_err()
            .contains("semver"));

        let traversal = json!({
            "id": "novel.demo",
            "name": "演示",
            "version": "0.1.0",
            "serverEntry": "../evil.ts",
        });
        assert!(validate_manifest(&traversal)
            .unwrap_err()
            .contains("serverEntry"));
    }

    fn normalize_id(input: &str) -> String {
        input
            .trim()
            .to_lowercase()
            .chars()
            .filter(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || *ch == '.')
            .collect()
    }

    // ---- 临时目录 + mock sidecar ----

    struct TempEnv {
        root: PathBuf,
    }

    impl TempEnv {
        fn new(tag: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            let root = std::env::temp_dir().join(format!(
                "novel-ai-tools-{tag}-{}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(root.join("local")).unwrap();
            Self { root }
        }

        fn plugins_root(&self) -> PathBuf {
            self.root.clone()
        }
    }

    impl Drop for TempEnv {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[derive(Clone)]
    struct MountState {
        requests: Arc<std::sync::Mutex<Vec<Value>>>,
        ok: bool,
        error: String,
    }

    async fn mock_mount(
        axum::extract::State(state): axum::extract::State<MountState>,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::Json<Value> {
        state.requests.lock().unwrap().push(body);
        if state.ok {
            axum::Json(json!({ "ok": true }))
        } else {
            axum::Json(json!({ "ok": false, "error": state.error }))
        }
    }

    async fn start_mock_sidecar(ok: bool, error: &str) -> (String, MountState) {
        let state = MountState {
            requests: Arc::new(std::sync::Mutex::new(Vec::new())),
            ok,
            error: error.to_string(),
        };
        let app = axum::Router::new()
            .route("/internal/plugins/mount", axum::routing::post(mock_mount))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), state)
    }

    fn env_with(root: &Path, host_url: Option<String>, allow_custom: bool) -> PluginToolEnv {
        PluginToolEnv {
            plugins_root: root.to_path_buf(),
            host_url,
            allow_custom_code: allow_custom,
        }
    }

    #[tokio::test]
    async fn writes_files_and_calls_mount() {
        let temp = TempEnv::new("create-plugin-mount");
        let (base, state) = start_mock_sidecar(true, "").await;
        let env = env_with(&temp.plugins_root(), Some(base), false);

        let result = create_plugin(
            &json!({ "id": "novel.demo-widget", "name": "演示小部件" }),
            &env,
        )
        .await;
        assert!(result.success, "{}", result.result);
        assert!(result.result.contains("已创建并挂载"), "{}", result.result);
        assert!(result.entity.is_none());

        let dir = temp.plugins_root().join("local").join("novel.demowidget");
        assert!(dir.join("plugin.json").exists());
        assert!(dir.join("server").join("index.ts").exists());
        assert!(dir.join("web").join("index.tsx").exists());

        let manifest: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("plugin.json")).unwrap()).unwrap();
        assert_eq!(manifest["id"], json!("novel.demowidget"));
        assert_eq!(manifest["name"], json!("演示小部件"));
        assert_eq!(manifest["version"], json!("0.1.0"));
        assert_eq!(manifest["serverEntry"], json!("./server/index.ts"));

        let server = std::fs::read_to_string(dir.join("server").join("index.ts")).unwrap();
        assert!(server.contains("export const name = 'novel.demowidget';"));
        let web = std::fs::read_to_string(dir.join("web").join("index.tsx")).unwrap();
        assert!(web.contains("function DemowidgetPanel()"));

        let requests = state.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["id"], json!("novel.demowidget"));
        assert_eq!(requests[0]["name"], json!("演示小部件"));
        let path = requests[0]["path"].as_str().unwrap();
        assert!(path.replace('\\', "/").ends_with("local/novel.demowidget"), "{path}");
    }

    #[tokio::test]
    async fn mount_failure_reports_restart() {
        let temp = TempEnv::new("create-plugin-mount-fail");
        let (base, _state) = start_mock_sidecar(false, "ID_CONFLICT: 已注册").await;
        let env = env_with(&temp.plugins_root(), Some(base), false);

        let result = create_plugin(&json!({ "id": "novel.demo", "name": "演示" }), &env).await;
        assert!(result.success, "{}", result.result);
        assert!(
            result
                .result
                .contains("运行时挂载未生效: ID_CONFLICT: 已注册"),
            "{}",
            result.result
        );
        assert!(
            result.result.contains("重启 server 后自动加载"),
            "{}",
            result.result
        );
        // 文件仍已写入。
        assert!(temp.plugins_root().join("local/novel.demo/plugin.json").exists());
    }

    #[tokio::test]
    async fn no_sidecar_reports_restart() {
        let temp = TempEnv::new("create-plugin-no-host");
        let env = env_with(&temp.plugins_root(), None, false);
        let result = create_plugin(&json!({ "id": "novel.demo", "name": "演示" }), &env).await;
        assert!(result.success, "{}", result.result);
        assert!(
            result.result.contains("重启 server 后自动加载（Web 面板构建时自动收集）"),
            "{}",
            result.result
        );
    }

    #[tokio::test]
    async fn rejects_existing_and_path_traversal() {
        let temp = TempEnv::new("create-plugin-guards");
        let env = env_with(&temp.plugins_root(), None, false);

        assert!(create_plugin(&json!({ "id": "novel.demo", "name": "演示" }), &env)
            .await
            .success);
        let again = create_plugin(&json!({ "id": "novel.demo", "name": "演示" }), &env).await;
        assert!(!again.success);
        assert!(again.result.contains("已存在（拒绝覆盖）"), "{}", again.result);

        // 含 `..` / 分隔符的 id 归一化后仍非法，且不会写出 local 目录。
        let traversal = create_plugin(
            &json!({ "id": "novel../a/../../evil", "name": "坏插件" }),
            &env,
        )
        .await;
        assert!(!traversal.success, "{}", traversal.result);
        assert!(traversal.result.contains("插件 id 非法"), "{}", traversal.result);
        assert!(!temp.plugins_root().join("evil").exists());
        assert!(!temp.plugins_root().join("local").join("evil").exists());
    }

    #[tokio::test]
    async fn enforces_name_description_and_code_limits() {
        let temp = TempEnv::new("create-plugin-limits");
        let env = env_with(&temp.plugins_root(), None, true);

        let long_name = "名".repeat(MAX_PLUGIN_NAME_LENGTH + 1);
        let result = create_plugin(&json!({ "id": "novel.demo", "name": long_name }), &env).await;
        assert!(!result.success);
        assert!(result.result.contains("插件名称长度必须在 1-60"), "{}", result.result);

        let long_desc = "述".repeat(MAX_PLUGIN_DESCRIPTION_LENGTH + 1);
        let result = create_plugin(
            &json!({ "id": "novel.demo", "name": "演示", "description": long_desc }),
            &env,
        )
        .await;
        assert!(!result.success);
        assert!(result.result.contains("插件描述过长"), "{}", result.result);

        let long_code = "x".repeat(MAX_PLUGIN_CODE_LENGTH + 1);
        let result = create_plugin(
            &json!({ "id": "novel.demo", "name": "演示", "serverCode": long_code }),
            &env,
        )
        .await;
        assert!(!result.success);
        assert!(result.result.contains("插件源码过长"), "{}", result.result);
    }

    #[tokio::test]
    async fn custom_code_gate_disabled_by_default() {
        let temp = TempEnv::new("create-plugin-custom");
        let env = env_with(&temp.plugins_root(), None, false);
        let result = create_plugin(
            &json!({ "id": "novel.demo", "name": "演示", "serverCode": "export const name='x';" }),
            &env,
        )
        .await;
        assert!(!result.success);
        assert!(
            result.result.contains("自定义插件源码创建已被安全策略禁用"),
            "{}",
            result.result
        );

        // 放行后写入自定义源码。
        let env = env_with(&temp.plugins_root(), None, true);
        let result = create_plugin(
            &json!({ "id": "novel.custom", "name": "自定义", "serverCode": "export const name = 'novel.custom';\nexport function apply() {}\n" }),
            &env,
        )
        .await;
        assert!(result.success, "{}", result.result);
        let server = std::fs::read_to_string(
            temp.plugins_root().join("local/novel.custom/server/index.ts"),
        )
        .unwrap();
        assert!(server.contains("export const name = 'novel.custom';"));
    }

    #[test]
    fn create_plugin_definition_matches_ts_schema() {
        let definition = create_definition();
        assert_eq!(definition.function.name, "create_plugin");
        assert_eq!(
            definition.function.parameters["required"],
            json!(["id", "name"])
        );
        let params = &definition.function.parameters["properties"];
        assert_eq!(params["id"]["type"], json!("string"));
        assert_eq!(params["serverCode"]["type"], json!("string"));
        assert_eq!(
            params["permissions"]["items"]["enum"][0],
            json!("routes")
        );
        assert_eq!(
            params["permissions"]["items"]["enum"][9],
            json!("scheduler")
        );
    }

    #[test]
    fn register_create_plugin_adds_tool() {
        let temp = TempEnv::new("create-plugin-register");
        let registry = ToolRegistry::new();
        register_create_plugin(
            &registry,
            env_with(&temp.plugins_root(), None, false),
        );
        assert!(registry.contains("create_plugin"));
        let definition = registry.definition("create_plugin").unwrap();
        assert_eq!(definition.function.name, "create_plugin");
    }
}
