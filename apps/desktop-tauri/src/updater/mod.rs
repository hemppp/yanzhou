// ============================================================
// apps/desktop-tauri/src/updater/mod.rs
// 更新器编排（Rust 移植 Electron `apps/desktop/src/updater/index.ts`）。
//
// 契约来源（只读）：
//   apps/web/src/types/desktop-api.d.ts:14-30   —— 6 个方法签名
//   ADR D14.1–D14.5（更新流程与安全要求）/ D7.3（data junction 关键冻结）
//
// 6 个方法**一律不 panic、不向 JS 抛裸错误**：任何失败都转成 `{ ok:false, error }`
// 形状的返回值（updaterGetState 除外，它返回结构合法的状态快照）。
//
// D7.3 红线（最危险处）：
//   apply_app 只替换 APP_REPLACE_ENTRIES 四项，**绝不触碰** data / plugins；
//   所有删除走 fs_util::remove_tree_safely（遇链接只摘除，不递归进入）。
// ============================================================

pub mod config;
pub mod fs_util;
pub mod http;
pub mod manifest;
pub mod plugins;
pub mod semver;
pub mod types;
pub mod zip_safe;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use crate::layout::{read_build_stamp_id, UpdaterLayout};

use types::*;

/// 更新器状态（Tauri `manage`）。
pub struct UpdaterState {
    pub layout: UpdaterLayout,
    pub plugins_dir: String,
    progress: Mutex<UpdaterProgress>,
    current_version: Mutex<String>,
}

/// 内部检查结果。
struct CheckOutcome {
    base_url: String,
    manifest: UpdaterManifest,
    app_outdated: bool,
    plugin_updates: Vec<ManifestPluginEntry>,
}

impl UpdaterState {
    pub fn new(layout: UpdaterLayout, package_version: &str) -> Self {
        let plugins_dir = layout.plugins_root.to_string_lossy().to_string();
        // D14.4：当前生效版本优先取 version.json（更新后壳版本不变），缺失回落包版本。
        let current_version = layout
            .read_version_json()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| package_version.to_string());
        Self {
            layout,
            plugins_dir,
            progress: Mutex::new(UpdaterProgress::default()),
            current_version: Mutex::new(current_version),
        }
    }

    fn current_version(&self) -> String {
        // 毒化锁（仅在前一线程 panic 后出现）也尽量读出值，避免命令直接 reject。
        self.current_version
            .lock()
            .map(|v| v.clone())
            .unwrap_or_else(|poisoned| poisoned.into_inner().clone())
    }

    fn set_current_version(&self, version: &str) {
        let mut guard = self
            .current_version
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = version.to_string();
    }

    fn set_progress(&self, patch: impl FnOnce(&mut UpdaterProgress)) {
        if let Ok(mut progress) = self.progress.lock() {
            patch(&mut progress);
        }
    }

    fn progress_snapshot(&self) -> UpdaterProgress {
        self.progress.lock().map(|p| p.clone()).unwrap_or_default()
    }

    // ----------------------------------------------------------------
    // ① getState
    // ----------------------------------------------------------------
    pub fn get_state(&self) -> UpdaterStateResult {
        let base_url = config::read_base_url(&self.layout.updates_config_path);
        let plugins = plugins::scan_installed_plugins(&self.layout.plugins_root);
        UpdaterStateResult {
            app_version: self.current_version(),
            base_url,
            plugins_dir: self.plugins_dir.clone(),
            plugins,
            progress: self.progress_snapshot(),
        }
    }

    // ----------------------------------------------------------------
    // ② setBaseUrl
    // ----------------------------------------------------------------
    pub fn set_base_url(&self, base_url: &str) -> UpdaterSetBaseUrlResult {
        let normalized = config::normalize_base_url(base_url);
        if let Err(error) = config::validate_base_url(&normalized) {
            log(&format!("更新源地址被拒绝：{error}"));
            return UpdaterSetBaseUrlResult {
                ok: false,
                base_url: normalized,
            };
        }
        match config::write_base_url(&self.layout.updates_config_path, &normalized) {
            Ok(()) => {
                let shown = if normalized.is_empty() { "（空，更新已关闭）" } else { &normalized };
                log(&format!("更新源已保存：{shown}"));
                UpdaterSetBaseUrlResult {
                    ok: true,
                    base_url: normalized,
                }
            }
            Err(err) => {
                log(&format!("保存更新源失败：{err}"));
                UpdaterSetBaseUrlResult {
                    ok: false,
                    base_url: normalized,
                }
            }
        }
    }

    // ----------------------------------------------------------------
    // ③ check
    // ----------------------------------------------------------------
    pub async fn check(&self) -> UpdaterCheckResult {
        match self.do_check().await {
            Ok(outcome) => UpdaterCheckResult {
                ok: true,
                manifest: serde_json::to_value(&outcome.manifest).ok(),
                app_outdated: Some(outcome.app_outdated),
                plugin_updates: Some(outcome.plugin_updates),
                error: None,
            },
            Err(error) => UpdaterCheckResult {
                ok: false,
                manifest: None,
                app_outdated: None,
                plugin_updates: None,
                error: Some(error),
            },
        }
    }

    async fn do_check(&self) -> Result<CheckOutcome, String> {
        let base_url = config::normalize_base_url(&config::read_base_url(&self.layout.updates_config_path));
        if base_url.is_empty() {
            return Err("未配置更新源".to_string());
        }
        config::validate_base_url(&base_url)?;
        log(&format!("检查更新：{}", config::manifest_url_of(&base_url)));

        let manifest_url = url::Url::parse(&config::manifest_url_of(&base_url))
            .map_err(|err| format!("manifest 地址非法：{err}"))?;
        let raw = self.fetch_manifest(&manifest_url).await?;
        let parsed_json: serde_json::Value =
            serde_json::from_slice(&raw).map_err(|err| format!("manifest.json 不是合法 JSON：{err}"))?;
        let manifest = manifest::parse_manifest(&parsed_json)?;

        let current = self.current_version();
        let app_outdated = semver::compare_versions(&manifest.version, &current) > 0;

        let installed = plugins::scan_installed_plugins(&self.layout.plugins_root);
        let plugin_updates = manifest::select_plugin_updates(&manifest.plugins, &installed);

        log(&format!(
            "检查完成：远端 v{} / 本地 v{} ⇒ appOutdated={}，插件可更新 {} 个",
            manifest.version,
            current,
            app_outdated,
            plugin_updates.len()
        ));

        Ok(CheckOutcome {
            base_url,
            manifest,
            app_outdated,
            plugin_updates,
        })
    }

    /// manifest 体积小：单次 30s × 3 次，避免一次网络抖动就让整轮检查失败。
    async fn fetch_manifest(&self, url: &url::Url) -> Result<Vec<u8>, String> {
        let attempts = 3;
        let mut last_err = String::new();
        for i in 1..=attempts {
            match http::fetch_to_buffer(url, None, Some(30_000)).await {
                Ok(buf) => return Ok(buf),
                Err(err) => {
                    last_err = err.to_string();
                    if i >= attempts || !err.is_transient() {
                        return Err(format!("获取 manifest.json 失败：{last_err}"));
                    }
                    let delay = 800 * i as u64;
                    log(&format!("获取 manifest 第 {i} 次失败（{last_err}），{delay} ms 后重试"));
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                }
            }
        }
        Err(format!("获取 manifest.json 失败：{last_err}"))
    }

    /// 下载重试：download_to_file 失败时会删除半截文件，重试是安全的。
    async fn download_with_retry(
        &self,
        url: &url::Url,
        dest: &Path,
        expected_sha256: &str,
        on_progress: Option<&(dyn Fn(u64, u64) + Send + Sync)>,
    ) -> Result<http::DownloadResult, http::UpdaterHttpError> {
        let attempts = 2;
        let mut last_err: Option<http::UpdaterHttpError> = None;
        for i in 1..=attempts {
            match http::download_to_file(url, dest, Some(expected_sha256), on_progress).await {
                Ok(result) => return Ok(result),
                Err(err) => {
                    let transient = err.is_transient();
                    last_err = Some(err);
                    if i >= attempts || !transient {
                        break;
                    }
                    let delay = 1500 * i as u64;
                    let message = last_err.as_ref().map(|e| e.to_string()).unwrap_or_default();
                    log(&format!("下载第 {i} 次失败（{message}），{delay} ms 后重试"));
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                }
            }
        }
        Err(last_err.unwrap_or_else(|| {
            http::UpdaterHttpError {
                kind: http::HttpErrorKind::Network,
                message: "下载失败".to_string(),
            }
        }))
    }

    // ----------------------------------------------------------------
    // ④ applyApp —— D14.5 九步
    // ----------------------------------------------------------------
    pub async fn apply_app(&self) -> UpdaterApplyAppResult {
        self.set_progress(|p| {
            *p = UpdaterProgress {
                phase: PHASE_CHECKING.to_string(),
                received_bytes: 0,
                total_bytes: 0,
                percent: 2,
                message: "检查更新…".to_string(),
            };
        });

        let result = self.apply_app_inner().await;
        if result.ok {
            self.set_progress(|p| {
                p.phase = PHASE_DONE.to_string();
                p.percent = 100;
                p.message = "更新完成，正在重启…".to_string();
            });
        } else {
            let message = result.error.clone().unwrap_or_else(|| "更新失败".to_string());
            self.set_progress(|p| {
                p.phase = PHASE_ERROR.to_string();
                p.message = message;
            });
        }
        result
    }

    async fn apply_app_inner(&self) -> UpdaterApplyAppResult {
        let layout = &self.layout;
        let app_server_dir = layout.app_server_dir.clone();
        let app_server_data_link = layout.app_server_data_link.clone();
        let plugins_node_modules_link = layout.plugins_node_modules_link.clone();
        let current = self.current_version();
        let backups_for_version = layout.backups_dir.join(if current.is_empty() { "unknown" } else { &current });
        let backup_hint = format!("已备份位置：{}", backups_for_version.display());
        let mut extract_dir_to_clean: Option<PathBuf> = None;

        let outcome = self
            .apply_app_steps(
                &app_server_dir,
                &app_server_data_link,
                &plugins_node_modules_link,
                &backups_for_version,
                &backup_hint,
                &current,
                &mut extract_dir_to_clean,
            )
            .await;

        // ★ 解包树是纯临时产物：成功/失败都清（否则每次更新留一份数百 MB 载荷）。
        if let Some(dir) = extract_dir_to_clean {
            if let Err(err) = fs_util::remove_tree_safely(&dir) {
                log(&format!("清理解包目录失败（{}）：{err}", dir.display()));
            }
        }
        outcome
    }

    #[allow(clippy::too_many_arguments)]
    async fn apply_app_steps(
        &self,
        app_server_dir: &Path,
        app_server_data_link: &Path,
        plugins_node_modules_link: &Path,
        backups_for_version: &Path,
        backup_hint: &str,
        current: &str,
        extract_dir_to_clean: &mut Option<PathBuf>,
    ) -> UpdaterApplyAppResult {
        let layout = &self.layout;

        // ---- 步骤 1：读 config + check，无更新直接返回 ----
        let outcome = match self.do_check().await {
            Ok(outcome) => outcome,
            Err(error) => return fail(error),
        };
        if !outcome.app_outdated {
            return fail("已是最新版本");
        }
        let base_url = outcome.base_url;
        let manifest = outcome.manifest;
        let sha256 = manifest.app.sha256.clone();
        let target_version = manifest.version.clone();

        // ---- 步骤 2：下载（含 SHA-256 校验）----
        let download_path = layout.updates_dir.join("downloads").join(format!("{sha256}.zip"));
        let artifact_url = match config::resolve_artifact_url(&base_url, &manifest.app.url) {
            Ok(url) => url,
            Err(err) => return fail(format!("manifest.app.url 非法：{err}")),
        };

        log(&format!(
            "开始下载应用更新包：{artifact_url} → {}",
            download_path.display()
        ));
        self.set_progress(|p| {
            p.phase = PHASE_DOWNLOADING.to_string();
            p.received_bytes = 0;
            p.total_bytes = 0;
            p.percent = 5;
            p.message = "正在下载更新包…".to_string();
        });

        let progress_cb = |received: u64, total: u64| {
            self.set_progress(|p| {
                p.phase = PHASE_DOWNLOADING.to_string();
                p.received_bytes = received;
                p.total_bytes = total;
                // 下载阶段映射到总进度 5%–70%，后面还有备份/解压/替换
                p.percent = if total > 0 {
                    (5 + ((received.min(total) as f64 / total as f64) * 65.0).round() as u32).min(70)
                } else {
                    20
                };
                p.message = if total > 0 {
                    "正在下载更新包…".to_string()
                } else {
                    "正在下载更新包（大小未知）…".to_string()
                };
            });
        };

        match self
            .download_with_retry(&artifact_url, &download_path, &sha256, Some(&progress_cb))
            .await
        {
            Ok(result) => log(&format!(
                "下载完成：{} 字节，sha256={}",
                result.bytes, result.sha256
            )),
            Err(err) => {
                // D14.3-1：校验失败绝不进入解压。
                log(&format!("下载或 SHA-256 校验失败，已中止更新：{err}"));
                return fail(format!("下载失败或 SHA-256 校验未通过：{err}"));
            }
        }
        self.set_progress(|p| {
            p.phase = PHASE_VERIFYING.to_string();
            p.percent = 72;
            p.message = "校验更新包…".to_string();
        });

        // ---- 步骤 3：旧版本备份（D14.3-3；备份失败 ⇒ 中止）----
        self.set_progress(|p| {
            p.phase = PHASE_BACKING_UP.to_string();
            p.percent = 76;
            p.message = "备份当前版本…".to_string();
        });
        log(&format!(
            "备份当前版本 v{current} → {}",
            backups_for_version.display()
        ));
        // ★ D7.3 红线：app-server/data 是 junction → <userData>/data，必须排除。
        match fs_util::backup_dir(
            &layout.backups_dir,
            current,
            "app-server",
            app_server_dir,
            &["data"],
        ) {
            Ok((path, bytes)) => log(&format!("app-server 备份完成：{} 字节 → {}", bytes, path.display())),
            Err(err) => {
                log(&format!("备份失败，已中止更新：{err}"));
                return fail(format!("备份失败，已中止更新：{err}"));
            }
        }
        match fs_util::backup_dir(
            &layout.backups_dir,
            current,
            "web-dist",
            &layout.web_dist_dir,
            &[],
        ) {
            Ok((path, bytes)) => log(&format!("web-dist 备份完成：{} 字节 → {}", bytes, path.display())),
            Err(err) => {
                log(&format!("备份失败，已中止更新：{err}"));
                return fail(format!("备份失败，已中止更新：{err}"));
            }
        }

        // ---- 步骤 4：安全解压（防穿越由 zip_safe 实现）----
        self.set_progress(|p| {
            p.phase = PHASE_EXTRACTING.to_string();
            p.percent = 82;
            p.message = "解压更新包…".to_string();
        });
        let extract_dir = layout.updates_dir.join("extract").join(&sha256);
        *extract_dir_to_clean = Some(extract_dir.clone());
        let _ = fs_util::remove_tree_safely(&extract_dir);
        match zip_safe::extract_zip_securely(&download_path, &extract_dir) {
            Ok(extracted) => log(&format!(
                "解压完成：{} 个文件 / {} 字节 → {}",
                extracted.files,
                extracted.bytes,
                extract_dir.display()
            )),
            Err(err) => {
                log(&format!("解压失败（可能含不安全条目），已中止更新：{err}"));
                return fail(format!(
                    "解压失败（可能含路径穿越等不安全条目），已中止更新：{err}"
                ));
            }
        }

        // ---- 步骤 4.5：定位载荷结构 ----
        let roots = locate_payload_roots(&extract_dir);
        let app_server_root = match roots.app_server_root {
            Some(root) => root,
            None => {
                return fail(format!(
                    "更新包内未找到 server 负载根（缺少 pnpm-workspace.yaml / apps / packages）：{}；{backup_hint}",
                    extract_dir.display()
                ))
            }
        };
        let web_dist_root = match roots.web_dist_root {
            Some(root) => root,
            None => {
                return fail(format!(
                    "更新包内未找到前端产物（缺少 index.html）：{}；{backup_hint}",
                    extract_dir.display()
                ))
            }
        };
        log(&format!(
            "载荷定位：app-server={} / web-dist={}",
            app_server_root.display(),
            web_dist_root.display()
        ));

        // ---- 步骤 7a：替换前校验 D7.3 / D7.4 junction ----
        if !fs_util::ensure_junction(app_server_data_link, &layout.data_dir) {
            log("D7.3 前置校验失败：app-server/data 未能成为指向 <userData>/data 的 junction。");
            return fail(format!(
                "D7.3 前置校验失败：{} 未能成为指向 {} 的 junction，为避免项目数据风险已中止更新；{backup_hint}",
                app_server_data_link.display(),
                layout.data_dir.display()
            ));
        }
        fs_util::ensure_junction(plugins_node_modules_link, &app_server_dir.join("node_modules"));

        // ---- 步骤 5：只替换 APP_REPLACE_ENTRIES 四项 ----
        self.set_progress(|p| {
            p.phase = PHASE_APPLYING.to_string();
            p.percent = 90;
            p.message = "应用更新…".to_string();
        });
        let never_touch: Vec<&str> = APP_NEVER_TOUCH_ENTRIES.to_vec();
        let mut replaced: Vec<String> = Vec::new();
        let mut skipped: Vec<String> = Vec::new();
        for entry in APP_REPLACE_ENTRIES {
            // 防御性双保险：绝不允许任何形态触达 APP_NEVER_TOUCH_ENTRIES。
            if never_touch.contains(&entry) {
                continue;
            }
            let src = app_server_root.join(entry);
            let dest = app_server_dir.join(entry);
            if dest == app_server_dir || fs_util::same_path(&dest, app_server_dir) {
                continue;
            }
            if !fs_util::exists_follow(&src) {
                skipped.push(entry.to_string());
                continue;
            }
            if let Err(err) = fs_util::replace_path_safely(&src, &dest) {
                let restore = restore_from_backup(backups_for_version, app_server_dir, layout, &replaced);
                log(&format!("替换 {entry} 失败，已尝试回滚（{restore}）：{err}"));
                return fail(format!(
                    "替换 {entry} 失败：{err}。已尝试从备份回滚（{restore}）；{backup_hint}"
                ));
            }
            replaced.push(entry.to_string());
        }
        log(&format!(
            "已替换 app-server 条目：{}",
            if replaced.is_empty() {
                "（无）".to_string()
            } else {
                replaced.join(", ")
            }
        ));
        if !skipped.is_empty() {
            log(&format!("更新包未提供以下条目，保持原样：{}", skipped.join(", ")));
        }
        if replaced.is_empty() {
            return fail(format!(
                "更新包未提供任何可替换条目（{}）；{backup_hint}",
                APP_REPLACE_ENTRIES.join(", ")
            ));
        }

        // ---- 步骤 6：替换 web-dist ----
        if let Err(err) = fs_util::replace_path_safely(&web_dist_root, &layout.web_dist_dir) {
            let restore = restore_from_backup(backups_for_version, app_server_dir, layout, &replaced);
            log(&format!("替换 web-dist 失败，已尝试回滚（{restore}）：{err}"));
            return fail(format!(
                "替换 web-dist 失败：{err}。已尝试从备份回滚（{restore}）；{backup_hint}"
            ));
        }
        log(&format!("已替换 web-dist：{}", layout.web_dist_dir.display()));

        // ---- 步骤 7b：替换后重建并校验 junction（D14.5-g）----
        let data_junction_after =
            fs_util::ensure_junction(app_server_data_link, &layout.data_dir);
        if !data_junction_after || !fs_util::exists_follow(app_server_data_link) {
            let restore = restore_from_backup(backups_for_version, app_server_dir, layout, &replaced);
            log(&format!("D7.3 后置校验失败，已尝试回滚：{restore}"));
            return fail(format!(
                "D7.3 后置校验失败：{} 未指向 {}。已尝试从备份回滚（{restore}）；{backup_hint}",
                app_server_data_link.display(),
                layout.data_dir.display()
            ));
        }
        if !fs_util::ensure_junction(plugins_node_modules_link, &app_server_dir.join("node_modules")) {
            log(&format!(
                "D7.4 junction 未就位：{}（插件依赖可能被隔离，下次启动会重试）",
                plugins_node_modules_link.display()
            ));
        }

        // ---- 步骤 8：写 version.json（D14.4 + D7.5 buildId）----
        let stamp_build_id = read_build_stamp_id(&app_server_root);
        let mut payload = serde_json::Map::new();
        payload.insert("appVersion".into(), serde_json::Value::String(target_version.clone()));
        payload.insert(
            "updatedAt".into(),
            serde_json::Value::String(chrono::Utc::now().to_rfc3339()),
        );
        if let Some(build_id) = stamp_build_id {
            payload.insert("buildId".into(), serde_json::Value::String(build_id));
        }
        if let Err(err) = write_version_json(&layout.version_json_path, &serde_json::Value::Object(payload)) {
            let restore = restore_from_backup(backups_for_version, app_server_dir, layout, &replaced);
            return fail(format!(
                "写入 version.json 失败：{err}。已尝试从备份回滚（{restore}）；{backup_hint}"
            ));
        }

        // ---- 步骤 9：成功 ----
        self.set_current_version(&target_version);
        // 安装包已装好，压缩包留着没有意义（每份可达数百 MB）。
        let _ = std::fs::remove_file(&download_path);
        log(&format!("应用本体更新完成：v{target_version}（重启后生效）"));

        UpdaterApplyAppResult {
            ok: true,
            version: Some(target_version),
            notes: manifest.notes.clone(),
            error: None,
        }
    }

    // ----------------------------------------------------------------
    // ⑤ installPlugin —— 只替换插件目录，**不重启后端**
    // ----------------------------------------------------------------
    pub async fn install_plugin(&self, plugin_id: &str) -> UpdaterInstallPluginResult {
        let id = plugin_id.trim().to_string();
        if id.is_empty() {
            return plugin_fail("插件 id 为空");
        }
        match self.install_plugin_inner(&id).await {
            Ok(result) => result,
            Err(error) => plugin_fail(error),
        }
    }

    async fn install_plugin_inner(&self, id: &str) -> Result<UpdaterInstallPluginResult, String> {
        let layout = &self.layout;
        let outcome = self.do_check().await?;

        let installed = plugins::scan_installed_plugins(&layout.plugins_root);
        let entry = match manifest::find_plugin_update(&outcome.manifest.plugins, &installed, id) {
            Some(entry) => entry,
            None => return Ok(plugin_fail(format!("更新源中没有可更新的插件：{id}"))),
        };

        // ---- 下载 + SHA-256 校验 ----
        let download_path = layout
            .updates_dir
            .join("downloads")
            .join(format!("{}.zip", entry.sha256));
        let artifact_url = config::resolve_artifact_url(&outcome.base_url, &entry.url)
            .map_err(|err| format!("插件 url 非法：{err}"))?;
        log(&format!("下载插件 {id}：{artifact_url}"));
        if let Err(err) = self
            .download_with_retry(&artifact_url, &download_path, &entry.sha256, None)
            .await
        {
            return Ok(plugin_fail(format!(
                "下载失败或 SHA-256 校验未通过：{err}"
            )));
        }

        // ---- 安全解压 ----
        let extract_dir = layout.updates_dir.join("extract").join(&entry.sha256);
        let _ = fs_util::remove_tree_safely(&extract_dir);
        if let Err(err) = zip_safe::extract_zip_securely(&download_path, &extract_dir) {
            let _ = fs_util::remove_tree_safely(&extract_dir);
            return Ok(plugin_fail(format!(
                "解压失败（可能含路径穿越等不安全条目）：{err}"
            )));
        }

        // ---- 定位真正的插件包根 ----
        // 用独立的闭包承载「定位 → 备份 → 替换」，确保**任何分支**都会在返回前
        // 清掉本次解包目录（否则每次失败都在 <userData>/updates/extract 留一份载荷）。
        let result = self.install_plugin_from_extract(id, &entry, &extract_dir);
        let _ = fs_util::remove_tree_safely(&extract_dir);
        result
    }

    /// 从已解包的目录替换插件（定位包根 → 备份旧目录 → 替换）。
    fn install_plugin_from_extract(
        &self,
        id: &str,
        entry: &ManifestPluginEntry,
        extract_dir: &Path,
    ) -> Result<UpdaterInstallPluginResult, String> {
        let layout = &self.layout;
        let plugin_root = match plugins::locate_plugin_root(extract_dir, id) {
            Ok(root) => root,
            Err(err) => return Ok(plugin_fail(err)),
        };

        // ---- 定位已安装位置（未安装 ⇒ 默认 local/<id>）----
        let existing = plugins::find_installed_plugin_dir(&layout.plugins_root, id);
        let dest_dir = match &existing {
            Some(loc) => loc.dir.clone(),
            None => layout.plugins_root.join(DEFAULT_PLUGIN_MODE).join(id),
        };

        // ---- 先备份旧目录 ----
        if let Some(loc) = &existing {
            if fs_util::exists_follow(&loc.dir) {
                let current = self.current_version();
                let version_label =
                    format!("{}-plugins", if current.is_empty() { "unknown" } else { &current });
                match fs_util::backup_dir(&layout.backups_dir, &version_label, id, &loc.dir, &[]) {
                    Ok(_) => log(&format!("插件 {id} 旧目录已备份（模式 {}）", loc.mode)),
                    Err(err) => {
                        log(&format!("插件备份失败，已中止：{err}"));
                        return Ok(plugin_fail(format!("插件备份失败，已中止更新：{err}")));
                    }
                }
            }
        }

        // ---- 替换插件目录 ----
        if let Err(err) = fs_util::replace_path_safely(&plugin_root, &dest_dir) {
            return Ok(plugin_fail(format!("替换插件目录失败：{err}")));
        }

        // 插件更新**不重启后端**（D14.5）：重启后重新扫描加载即可生效。
        log(&format!("插件 {id} 已更新到 v{}（重启应用后生效）", entry.version));

        Ok(UpdaterInstallPluginResult {
            ok: true,
            id: Some(id.to_string()),
            version: Some(entry.version.clone()),
            notes: entry.notes.clone(),
            error: None,
        })
    }
}

// ------------------------------------------------------------------
// 载荷结构定位
// ------------------------------------------------------------------

struct PayloadRoots {
    app_server_root: Option<PathBuf>,
    web_dist_root: Option<PathBuf>,
}

fn list_child_dirs(dir: &Path) -> Vec<PathBuf> {
    match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .flatten()
            .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
            .map(|e| e.path())
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// 定位解压产物里的 server 负载根与前端产物根。
/// 容忍两种打包形态：扁平（`<extract>/{apps,...}` + `<extract>/web-dist`）
/// 与嵌套（`<extract>/app-server/{apps,...}` + `<extract>/web-dist`）。
fn locate_payload_roots(extract_dir: &Path) -> PayloadRoots {
    let mut candidates = vec![extract_dir.to_path_buf()];
    candidates.extend(list_child_dirs(extract_dir));

    let mut app_server_root = None;
    for candidate in &candidates {
        if fs_util::has_entry(candidate, "pnpm-workspace.yaml") {
            app_server_root = Some(candidate.clone());
            break;
        }
    }
    if app_server_root.is_none() {
        for candidate in &candidates {
            if fs_util::has_entry(candidate, "apps") && fs_util::has_entry(candidate, "packages") {
                app_server_root = Some(candidate.clone());
                break;
            }
        }
    }

    let mut web_dist_root = None;
    for candidate in &candidates {
        let basename = candidate.file_name().map(|n| n.to_string_lossy().to_string());
        if basename.as_deref() == Some("web-dist") && fs_util::has_entry(candidate, "index.html") {
            web_dist_root = Some(candidate.clone());
            break;
        }
    }
    if web_dist_root.is_none() {
        for candidate in &candidates {
            if fs_util::has_entry(candidate, "index.html") {
                web_dist_root = Some(candidate.clone());
                break;
            }
        }
    }

    PayloadRoots {
        app_server_root,
        web_dist_root,
    }
}

// ------------------------------------------------------------------
// 回滚 / version.json
// ------------------------------------------------------------------

/// 从 `<backupsDir>/<oldVersion>/` 尽力回滚 app-server 的已替换条目与 web-dist。
/// **尽力而为**：任何子步骤失败只记日志，不抛给调用方。返回人类可读结论。
fn restore_from_backup(
    backups_for_version: &Path,
    app_server_dir: &Path,
    layout: &UpdaterLayout,
    replaced_entries: &[String],
) -> String {
    let mut notes: Vec<String> = Vec::new();
    let entries: Vec<String> = if replaced_entries.is_empty() {
        APP_REPLACE_ENTRIES.iter().map(|s| s.to_string()).collect()
    } else {
        replaced_entries.to_vec()
    };
    let backup_server_root = backups_for_version.join("app-server");
    let backup_web_root = backups_for_version.join("web-dist");

    for entry in &entries {
        let src = backup_server_root.join(entry);
        if !fs_util::exists_follow(&src) {
            continue;
        }
        match fs_util::replace_path_safely(&src, &app_server_dir.join(entry)) {
            Ok(()) => notes.push(format!("已回滚 {entry}")),
            Err(err) => notes.push(format!("回滚 {entry} 失败（{err}）")),
        }
    }

    if fs_util::exists_follow(&backup_web_root) {
        match fs_util::replace_path_safely(&backup_web_root, &layout.web_dist_dir) {
            Ok(()) => notes.push("已回滚 web-dist".to_string()),
            Err(err) => notes.push(format!("回滚 web-dist 失败（{err}）")),
        }
    }

    // 回滚后仍要保证 D7.3 junction 在位。
    let restored = fs_util::ensure_junction(&layout.app_server_data_link, &layout.data_dir);
    notes.push(if restored {
        "D7.3 junction 已就位".to_string()
    } else {
        "D7.3 junction 未能就位（需人工检查）".to_string()
    });

    if notes.is_empty() {
        "无可用备份".to_string()
    } else {
        notes.join("；")
    }
}

/// 写 version.json（原子写：先写 .tmp 再 rename）。
fn write_version_json(path: &Path, payload: &serde_json::Value) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let body = format!(
        "{}\n",
        serde_json::to_string_pretty(payload).unwrap_or_else(|_| "{}".to_string())
    );
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

// ------------------------------------------------------------------
// 小工具
// ------------------------------------------------------------------

fn fail(error: impl Into<String>) -> UpdaterApplyAppResult {
    UpdaterApplyAppResult {
        ok: false,
        version: None,
        notes: None,
        error: Some(error.into()),
    }
}

fn plugin_fail(error: impl Into<String>) -> UpdaterInstallPluginResult {
    UpdaterInstallPluginResult {
        ok: false,
        id: None,
        version: None,
        notes: None,
        error: Some(error.into()),
    }
}

/// 更新器日志：控制台 + `<userData>/logs/main.log`（与 server.rs 同一口径）。
fn log(message: &str) {
    eprintln!("[desktop-tauri][updater] {message}");
    let dir = crate::layout::user_data_root().join("logs");
    if std::fs::create_dir_all(&dir).is_ok() {
        use std::io::Write;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("main.log"))
        {
            let _ = writeln!(file, "[desktop-tauri][updater] {message}");
        }
    }
}
