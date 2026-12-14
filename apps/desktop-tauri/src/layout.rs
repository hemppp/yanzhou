// ============================================================
// apps/desktop-tauri/src/layout.rs
// userData 布局解析（Tauri 版，与 Electron `apps/desktop/src/paths.ts` 对齐）。
//
// 冻结口径（ADR-0008 D7.1 / D7.3 / D14.4，逐字）：
//   <userData>/data                           项目库与主库
//   <userData>/data/novelmuse.db              主库
//   <userData>/plugins                        PLUGINS_ROOT（auto/manual/shared/local）
//   <userData>/app-runtime                    被 updater 替换的目标根
//   <userData>/app-runtime/app-server         server 负载根（updater 替换目标）
//   <userData>/app-runtime/web-dist           前端产物根（updater 替换目标）
//   <userData>/app-runtime/version.json       当前生效版本（D14.4）
//   <userData>/updates                        下载 / 解压暂存根
//   <userData>/updates/config.json            更新源持久化（D14.1）
//   <userData>/backups                        备份根（D14.4）
//   <userData>/logs                           主进程日志
//
// ★ D7.3 红线：`<app-server>/data` 是指向 `<userData>/data` 的 junction。
//   `data` 与 `plugins` **绝不**参与应用本体更新。
//
// 本模块**只做路径计算**（外加若干只读小工具），不触碰磁盘。server.rs 与
// updater 共用同一份布局，避免两处口径漂移。
// ============================================================

use std::path::{Path, PathBuf};

/// 开发态仓库根探测：从当前 exe 向上找 `pnpm-workspace.yaml`。
pub fn repo_root() -> PathBuf {
    if let Ok(explicit) = std::env::var("NOVELMUSE_REPO_ROOT") {
        let p = PathBuf::from(explicit.trim());
        if p.is_dir() {
            return p;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent().map(Path::to_path_buf);
        while let Some(current) = dir {
            if current.join("pnpm-workspace.yaml").is_file() {
                return current;
            }
            dir = current.parent().map(Path::to_path_buf);
        }
    }
    // 编译期兜底：apps/desktop-tauri → 仓库根。
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// 是否按开发态解析资源。`NOVELMUSE_TAURI_PACKAGED=1` 可在 debug 构建下强制打包态。
pub fn dev_mode() -> bool {
    cfg!(debug_assertions) && std::env::var("NOVELMUSE_TAURI_PACKAGED").as_deref() != Ok("1")
}

/// 默认 userData 根：
///   - 开发态：`<repo>/.tmp/desktop-tauri`（与 Electron 的 `%APPDATA%\NovelMuse` 隔离）；
///   - 打包态：D7.1 冻结的 `%APPDATA%\NovelMuse`。
pub fn default_user_data_dir_for(dev: bool, repo: &Path) -> PathBuf {
    if dev {
        return repo.join(".tmp").join("desktop-tauri");
    }
    default_user_data_dir()
}

fn default_user_data_dir() -> PathBuf {
    // D7.1 冻结：Windows 为 %APPDATA%\NovelMuse。品牌名可改，数据目录名不能改。
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            if !appdata.trim().is_empty() {
                return PathBuf::from(appdata).join("NovelMuse");
            }
        }
        // APPDATA 缺失时（无头/受限环境）回退到用户配置目录，避免落到相对路径
        // ——相对路径会随启动 cwd 漂移，导致同一份数据在书架里「消失」。
        if let Ok(profile) = std::env::var("USERPROFILE") {
            if !profile.trim().is_empty() {
                return PathBuf::from(profile)
                    .join("AppData")
                    .join("Roaming")
                    .join("NovelMuse");
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("NovelMuse");
        }
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            if !xdg.trim().is_empty() {
                return PathBuf::from(xdg).join("NovelMuse");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("NovelMuse");
        }
    }
    PathBuf::from(".").join("NovelMuse")
}

/// userData 根（`NOVELMUSE_USER_DATA_DIR` 可覆盖）。
pub fn user_data_root() -> PathBuf {
    std::env::var("NOVELMUSE_USER_DATA_DIR")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        // 相对路径会随启动 cwd 漂移；统一解析成绝对路径。
        .map(|p| std::path::absolute(&p).unwrap_or(p))
        .unwrap_or_else(|| default_user_data_dir_for(dev_mode(), &repo_root()))
}

/// 插件根（与 Electron 对齐）：
///   - 开发态：`<repo>/apps/plugins`（与 Electron 开发态一致，便于改插件即时生效）；
///   - 打包态：`<userData>/plugins`（D7.1）。
pub fn plugins_root(dev: bool, repo: &Path, user_data: &Path) -> PathBuf {
    if dev {
        repo.join("apps").join("plugins")
    } else {
        user_data.join("plugins")
    }
}

/// 前端产物根：
///   - 若 `<userData>/app-runtime/web-dist` 已存在（更新器替换过）⇒ **优先使用它**，
///     使应用内更新在前端层面立即生效；
///   - 开发态：`<repo>/apps/web-rs/dist`；
///   - 打包态：`<资源目录>/web-dist`（首启尚未经过更新器时）。
pub fn web_dist_root(dev: bool, repo: &Path, user_data: &Path, resource_dir: &Path) -> PathBuf {
    let runtime = user_data.join("app-runtime").join("web-dist");
    if runtime.is_dir() {
        return runtime;
    }
    if dev {
        repo.join("apps").join("web-rs").join("dist")
    } else {
        resource_dir.join("web-dist")
    }
}

/// updater 需要的布局（字段名逐字对齐 Electron `UpdaterLayout`，另含本壳派生字段）。
#[derive(Clone, Debug)]
pub struct UpdaterLayout {
    pub user_data: PathBuf,
    pub data_dir: PathBuf,
    pub db_path: PathBuf,
    pub plugins_root: PathBuf,
    pub app_runtime_dir: PathBuf,
    pub web_dist_dir: PathBuf,
    pub version_json_path: PathBuf,
    pub updates_dir: PathBuf,
    pub backups_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub updates_config_path: PathBuf,
    /// `<userData>/app-runtime/app-server`（D7.1 派生）
    pub app_server_dir: PathBuf,
    /// `<app-server>/data`（D7.3 junction）
    pub app_server_data_link: PathBuf,
    /// `<pluginsRoot>/node_modules`（D7.4 junction）
    pub plugins_node_modules_link: PathBuf,
}

impl UpdaterLayout {
    /// 按当前运行态（dev / packaged）解析布局。
    pub fn resolve() -> Self {
        let dev = dev_mode();
        let repo = repo_root();
        let user_data = user_data_root();
        let plugins_root = plugins_root(dev, &repo, &user_data);
        Self::from_user_data(user_data, plugins_root)
    }

    /// 由 userData 根派生（纯计算）。
    pub fn from_user_data(user_data: PathBuf, plugins_root: PathBuf) -> Self {
        let data_dir = user_data.join("data");
        let app_runtime_dir = user_data.join("app-runtime");
        let app_server_dir = app_runtime_dir.join("app-server");
        let updates_dir = user_data.join("updates");
        Self {
            db_path: data_dir.join("novelmuse.db"),
            plugins_node_modules_link: plugins_root.join("node_modules"),
            app_server_data_link: app_server_dir.join("data"),
            app_server_dir,
            web_dist_dir: app_runtime_dir.join("web-dist"),
            version_json_path: app_runtime_dir.join("version.json"),
            updates_config_path: updates_dir.join("config.json"),
            backups_dir: user_data.join("backups"),
            logs_dir: user_data.join("logs"),
            user_data,
            data_dir,
            plugins_root,
            app_runtime_dir,
            updates_dir,
        }
    }

    /// 读 `version.json` 的 `appVersion`；缺失 / 损坏 / 字段非法返回 None。
    pub fn read_version_json(&self) -> Option<String> {
        let raw = std::fs::read_to_string(&self.version_json_path).ok()?;
        let parsed: serde_json::Value = serde_json::from_str(&raw).ok()?;
        parsed
            .get("appVersion")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
    }
}

/// 读 `version.json` 的 `buildId`（D7.5；缺失返回 None）。
pub fn read_version_build_id(version_json_path: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(version_json_path).ok()?;
    let parsed: serde_json::Value = serde_json::from_str(&raw).ok()?;
    parsed
        .get("buildId")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

/// 读更新包里的载荷指纹 `build-stamp.json` 的 `buildId`（D7.5；缺失返回 None）。
pub fn read_build_stamp_id(app_server_root: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(app_server_root.join("build-stamp.json")).ok()?;
    let parsed: serde_json::Value = serde_json::from_str(&raw).ok()?;
    parsed
        .get("buildId")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}
