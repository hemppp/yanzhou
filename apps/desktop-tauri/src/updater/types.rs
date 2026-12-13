// ============================================================
// apps/desktop-tauri/src/updater/types.rs
// 更新器的内部类型与对外返回结构。
//
// 对外结构逐字对齐 `apps/web/src/types/desktop-api.d.ts` 的 `window.desktopAPI`：
//   · updaterGetState      → UpdaterState（无 ok 字段）
//   · updaterSetBaseUrl    → UpdaterSetBaseUrlResult
//   · updaterCheck         → UpdaterCheckResult
//   · updaterApplyApp      → UpdaterApplyAppResult
//   · updaterInstallPlugin → UpdaterInstallPluginResult
//   · updaterRelaunch      → UpdaterRelaunchResult
//
// 一律 `#[serde(rename_all = "camelCase")]`，与 JS 侧字段名一致。
// 可选字段用 `skip_serializing_if = "Option::is_none"`，缺省时不下发（等价 undefined）。
// ============================================================

use serde::{Deserialize, Serialize};

/// 更新流程阶段（进度条文案/形态由此决定，逐字对齐 Electron `UpdaterPhase`）。
pub type UpdaterPhase = &'static str;

pub const PHASE_IDLE: &str = "idle";
pub const PHASE_CHECKING: &str = "checking";
pub const PHASE_DOWNLOADING: &str = "downloading";
pub const PHASE_VERIFYING: &str = "verifying";
pub const PHASE_BACKING_UP: &str = "backing-up";
pub const PHASE_EXTRACTING: &str = "extracting";
pub const PHASE_APPLYING: &str = "applying";
pub const PHASE_DONE: &str = "done";
pub const PHASE_ERROR: &str = "error";

/// 更新进度快照（`updaterGetState().progress`）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterProgress {
    pub phase: String,
    pub received_bytes: u64,
    pub total_bytes: u64,
    pub percent: u32,
    pub message: String,
}

impl Default for UpdaterProgress {
    fn default() -> Self {
        Self {
            phase: PHASE_IDLE.to_string(),
            received_bytes: 0,
            total_bytes: 0,
            percent: 0,
            message: String::new(),
        }
    }
}

/// 已安装插件（`updaterGetState().plugins[]` 元素，ADR D14.4）。
#[derive(Clone, Debug, Serialize)]
pub struct InstalledPlugin {
    pub id: String,
    pub version: Option<String>,
    pub dir: String,
}

/// `updaterGetState()` 返回（逐字对齐 desktop-api.d.ts:14-19）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterStateResult {
    pub app_version: String,
    pub base_url: String,
    pub plugins_dir: String,
    pub plugins: Vec<InstalledPlugin>,
    pub progress: UpdaterProgress,
}

/// `updaterSetBaseUrl()` 返回（逐字对齐 desktop-api.d.ts:20）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterSetBaseUrlResult {
    pub ok: bool,
    pub base_url: String,
}

/// `updaterCheck()` 返回（逐字对齐 desktop-api.d.ts:21-27）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterCheckResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manifest: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_outdated: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugin_updates: Option<Vec<ManifestPluginEntry>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `updaterApplyApp()` 返回（逐字对齐 desktop-api.d.ts:28）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterApplyAppResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `updaterInstallPlugin()` 返回（逐字对齐 desktop-api.d.ts:29）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterInstallPluginResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `updaterRelaunch()` 返回（逐字对齐 desktop-api.d.ts:30）。
#[derive(Clone, Debug, Serialize)]
pub struct UpdaterRelaunchResult {
    pub ok: bool,
}

/// `manifest.json` 的插件条目（字段名逐字来自 ADR D14.2 / UpdateSection.tsx）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ManifestPluginEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub url: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

/// `manifest.json` 的 app 条目。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ManifestAppEntry {
    pub url: String,
    pub sha256: String,
}

/// `manifest.json` 顶层结构（逐字来自 ADR D14.2）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UpdaterManifest {
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
    pub app: ManifestAppEntry,
    #[serde(default)]
    pub plugins: Vec<ManifestPluginEntry>,
}

/// 单文件下载上限（ADR D14.3 补充冻结：512 MB）。
pub const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;
/// 单文件下载超时（ADR D14.3 补充冻结：120 s）。
pub const DOWNLOAD_TIMEOUT_MS: u64 = 120_000;
/// 应用本体更新时被替换的条目（ADR D14.5-e，逐字四项）。
pub const APP_REPLACE_ENTRIES: [&str; 4] = ["apps", "packages", "node_modules", "pnpm-workspace.yaml"];
/// 应用本体更新时**绝不触碰**的条目（D7.3：data 是 junction → <userData>/data）。
pub const APP_NEVER_TOUCH_ENTRIES: [&str; 2] = ["data", "plugins"];
/// 插件物理模式目录（ADR D7.1 / D14.4）。
pub const PLUGIN_MODES: [&str; 4] = ["auto", "manual", "shared", "local"];
/// 插件未安装时的落点模式目录（D14.5 / D7.1）。
pub const DEFAULT_PLUGIN_MODE: &str = "local";
