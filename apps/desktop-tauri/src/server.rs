// ============================================================
// apps/desktop-tauri/src/server.rs
// Rust server 子进程生命周期（Tauri 版）。
//
// 与 Electron 版 `apps/desktop/src/{net-port,rust-binary,server-process,env}.ts`
// 对齐的要点：
//   - 先挑一个具体空闲端口（net-port.ts 同逻辑：bind 127.0.0.1:0 后立即释放），
//     注入 PORT；Rust 的握手行打印的是配置端口，PORT=0 会输出 localhost:0。
//   - 复用 `apps/server-rs` 二进制（`novel-server-rs[.exe]`），解析优先级同
//     rust-binary.ts：环境变量 → dev debug/release → 打包 resources/server-rs。
//   - 等待 `GET /api/health`：30 次 × 500 ms，总预算 30 s；
//     `ok+connected` 或 `degraded` 均视为就绪（D5.4）。
//   - 退出：stdin 写 `novelmuse:shutdown\n` → 等 5 s → 超时 `taskkill /PID /T /F`
//     （D13.4；Windows 上 SIGTERM 不会触发子进程处理器）。
//   - 环境变量装配对齐 D6 / D12.5，但 Rust 引擎不注入 ELECTRON_RUN_AS_NODE，
//     也暂不使用 JWT_SECRET（Rust server 尚未实现 JWT 鉴权）。
// ============================================================

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::time::sleep;

/// D5.3：端口握手超时（毫秒）。
const HANDSHAKE_TIMEOUT_MS: u64 = 15_000;
/// D5.3：健康探针次数。
const HEALTH_PROBE_ATTEMPTS: u32 = 30;
/// D5.3：健康探针间隔（毫秒）。
const HEALTH_PROBE_INTERVAL_MS: u64 = 500;
/// 单次探针 HTTP 超时（毫秒）。
const HEALTH_PROBE_REQUEST_TIMEOUT_MS: u64 = 1_000;
/// D5.3：总启动预算（毫秒）。
const TOTAL_STARTUP_BUDGET_MS: u64 = 30_000;
/// D13.4：等待子进程自行退出的上限（毫秒）。
const SHUTDOWN_TIMEOUT_MS: u64 = 5_000;
/// D13.3：stdin 关闭令牌（逐字）。
const SHUTDOWN_TOKEN: &str = "novelmuse:shutdown";
/// 与 Electron 一致的握手行（Rust server 逐字打印）。
const HANDSHAKE_PREFIX: &str = "http://localhost:";

/// 显式覆盖环境变量名（与 Electron 版同族）。
const RUST_SERVER_BIN_ENV: &str = "NOVELMUSE_RUST_SERVER_BIN";
const BUN_BIN_ENV: &str = "NOVELMUSE_BUN_BIN";

/// 已启动的 server 子进程。
pub struct ServerHandle {
    pub origin: String,
    pub pid: u32,
    child: Child,
    stdin: Option<ChildStdin>,
}

/// 启动结果（供窗口加载）。
pub struct ReadyInfo {
    pub origin: String,
    pub pid: u32,
    pub status: String,
    pub database: String,
    pub plugins: usize,
}

/// 启动参数（路径与环境）。
struct LaunchSpec {
    binary: PathBuf,
    cwd: PathBuf,
    env: BTreeMap<String, String>,
    port: u16,
}

// ------------------------------------------------------------
// 公共入口
// ------------------------------------------------------------

/// 启动前备份主库（只保留最近 10 份）。
///
/// 主库只有几百 KB，却握着所有作品的「目录行」；一旦它被异常迁移 / 误删，
/// 项目库还在但书架会整体消失。这里在 server 子进程尚未打开库之前做一份快照，
/// 出问题时可以从 `<userData>/backups/db/` 找回。
fn backup_main_db(layout: &Layout) {
    let db = &layout.db_path;
    if !db.is_file() {
        return;
    }
    let dir = layout.user_data.join("backups").join("db");
    if let Err(err) = fs::create_dir_all(&dir) {
        log_line(&format!("主库备份目录创建失败：{err}"));
        return;
    }
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let dest = dir.join(format!("novelmuse-{stamp}.db"));
    if !dest.exists() {
        match fs::copy(db, &dest) {
            Ok(size) => log_line(&format!("主库已备份：{}（{size} B）", dest.display())),
            Err(err) => log_line(&format!("主库备份失败：{err}")),
        }
    }
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|value| value.to_str()) == Some("db") {
                files.push(path);
            }
        }
    }
    files.sort();
    while files.len() > 10 {
        let old = files.remove(0);
        let _ = fs::remove_file(old);
    }
}

/// 启动 Rust server 并等待 `/api/health` 就绪。
pub async fn start(app: &AppHandle) -> Result<ServerHandle, String> {
    let layout = resolve_layout(app)?;
    ensure_layout(&layout)?;
    if !layout.dev {
        if let Ok(resource_dir) = app.path().resource_dir() {
            seed_plugins(&layout, &resource_dir);
        }
    }
    backup_main_db(&layout);
    log_line(&format!(
        "布局：mode={}，userData={}，webDist={}，plugins={}",
        if layout.dev { "dev" } else { "packaged" },
        layout.user_data.display(),
        layout.web_dist.display(),
        layout.plugins_root.display()
    ));

    let engine = select_engine();
    if engine != "rust" {
        log_line(&format!(
            "NOVELMUSE_SERVER_ENGINE={engine}：Tauri 壳只随包 Rust 引擎，按 rust 继续（如需 TS 引擎请使用 Electron 版）。"
        ));
    }

    let spec = build_spec(app, &layout)?;
    log_line(&format!(
        "启动 server 子进程：binary={}，cwd={}，PORT={}",
        spec.binary.display(),
        spec.cwd.display(),
        spec.port
    ));

    let mut child = spawn_child(&spec)?;
    let pid = child.id().unwrap_or(0);
    // D13.3：stdin 必须是管道（优雅关闭通道）。这里取出留给 shutdown() 写令牌。
    let stdin = child.stdin.take();

    // 读 stdout/stderr：原样落控制台，并从 stderr 捕获握手端口。
    let handshake_port: Arc<Mutex<Option<u16>>> = Arc::new(Mutex::new(None));
    let stderr_tail: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        tokio::spawn(async move {
            let mut lines = reader.lines();
            while let Ok(Some(line)) = lines.next_line().await {
                log_line(&format!("[server:out] {line}"));
            }
        });
    }
    if let Some(stderr) = child.stderr.take() {
        let reader = BufReader::new(stderr);
        let port_slot = handshake_port.clone();
        let tail = stderr_tail.clone();
        tokio::spawn(async move {
            let mut lines = reader.lines();
            while let Ok(Some(line)) = lines.next_line().await {
                log_line(&format!("[server:err] {line}"));
                if let Some(port) = parse_handshake_port(&line) {
                    *port_slot.lock().unwrap() = Some(port);
                }
                let mut tail = tail.lock().unwrap();
                if tail.len() >= 200 {
                    tail.remove(0);
                }
                tail.push(line);
            }
        });
    }

    // 握手（可选，用于校正端口）+ 就绪探针。
    let ready = wait_ready(&mut child, spec.port, &handshake_port).await;
    let ready = match ready {
        Ok(info) => info,
        Err(reason) => {
            // 启动失败时子进程可能还活着（握手超时/探针失败）：必须回收，避免孤儿。
            terminate(&mut child, pid, "启动失败").await;
            return Err(format!(
                "{reason}\n\n--- stderr 末尾 ---\n{}",
                tail_text(&stderr_tail)
            ));
        }
    };

    log_line(&format!(
        "server 就绪：origin={}，pid={}，status={}，database={}，plugins={}",
        ready.origin, ready.pid, ready.status, ready.database, ready.plugins
    ));

    Ok(ServerHandle {
        origin: ready.origin,
        pid: ready.pid,
        child,
        stdin,
    })
}

impl ServerHandle {
    /// D13.4 优雅关停：stdin 令牌 → 等 5 s → 强杀整棵进程树。
    pub async fn shutdown(mut self, reason: &str) {
        log_line(&format!(
            "开始优雅关停 server 子进程（pid={}，reason={reason}）：写入 \"{SHUTDOWN_TOKEN}\"",
            self.pid
        ));
        if let Some(mut stdin) = self.stdin.take() {
            let _ = stdin.write_all(format!("{SHUTDOWN_TOKEN}\n").as_bytes()).await;
            let _ = stdin.flush().await;
            // 关闭 stdin（drop）让子进程的 readline 结束。
        } else {
            // start() 里未把 stdin 取出时，Child 内部仍持有；这里无法再写。
            log_line("server 子进程 stdin 不可用 ⇒ 跳过 stdin 令牌。");
        }

        match tokio::time::timeout(Duration::from_millis(SHUTDOWN_TIMEOUT_MS), self.child.wait())
            .await
        {
            Ok(Ok(status)) => {
                log_line(&format!(
                    "server 子进程已按 stdin 协议自行退出（exitCode={:?}）。",
                    status.code()
                ));
            }
            _ => {
                log_line(&format!(
                    "server 子进程 {} ms 内未响应 stdin ⇒ 按 D13.4 强杀。",
                    SHUTDOWN_TIMEOUT_MS
                ));
                terminate(&mut self.child, self.pid, "优雅关停超时").await;
            }
        }
    }
}

// ------------------------------------------------------------
// 启动内部
// ------------------------------------------------------------

fn select_engine() -> String {
    std::env::var("NOVELMUSE_SERVER_ENGINE")
        .ok()
        .map(|v| v.trim().to_ascii_lowercase())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "rust".to_string())
}

fn spawn_child(spec: &LaunchSpec) -> Result<Child, String> {
    let mut command = Command::new(&spec.binary);
    command
        .current_dir(&spec.cwd)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .env_clear()
        .envs(&spec.env);
    #[cfg(windows)]
    {
        // 避免弹出控制台窗口（与 windowsHide: true 对应）。
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
        .spawn()
        .map_err(|err| format!("无法启动 server 子进程（{}）：{err}", spec.binary.display()))
}

async fn wait_ready(
    child: &mut Child,
    picked_port: u16,
    handshake_port: &Arc<Mutex<Option<u16>>>,
) -> Result<ReadyInfo, String> {
    let boot = Instant::now();
    // 健康探针只连本机回环，必须绕开系统/环境代理：
    // 用户开着 Clash 等全局代理时，reqwest 的 system-proxy 会把 127.0.0.1 也送进代理，
    // 探针全部超时 → 窗口被判「启动失败」（实测：代理 127.0.0.1:7897 环境下必现）。
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(HEALTH_PROBE_REQUEST_TIMEOUT_MS))
        .no_proxy()
        .build()
        .map_err(|err| format!("构建健康探针 HTTP 客户端失败：{err}"))?;

    // 先给握手一点时间；Rust 在 bind 成功后立即打印握手行。
    let handshake_deadline = Instant::now() + Duration::from_millis(HANDSHAKE_TIMEOUT_MS);
    let mut port = picked_port;
    while Instant::now() < handshake_deadline {
        if let Some(exited) = child.try_wait().map_err(|e| e.to_string())? {
            return Err(format!(
                "server 子进程在握手完成前退出（exitCode={:?}）。",
                exited.code()
            ));
        }
        if let Some(p) = *handshake_port.lock().unwrap() {
            port = p;
            break;
        }
        sleep(Duration::from_millis(100)).await;
    }
    log_line(&format!("端口握手完成：http://127.0.0.1:{port}（来源=配置端口/握手行）"));

    for attempt in 1..=HEALTH_PROBE_ATTEMPTS {
        if let Some(exited) = child.try_wait().map_err(|e| e.to_string())? {
            return Err(format!(
                "就绪探针期间 server 子进程退出（exitCode={:?}）。",
                exited.code()
            ));
        }
        if boot.elapsed().as_millis() as u64 > TOTAL_STARTUP_BUDGET_MS {
            return Err(format!(
                "启动总预算 {TOTAL_STARTUP_BUDGET_MS} ms 已耗尽（第 {attempt} 次探针前）。"
            ));
        }

        let url = format!("http://127.0.0.1:{port}/api/health");
        match client.get(&url).send().await {
            Ok(response) if response.status().is_success() => {
                if let Ok(body) = response.json::<serde_json::Value>().await {
                    let status = body["status"].as_str().unwrap_or_default().to_string();
                    let database = body["database"].as_str().unwrap_or_default().to_string();
                    let plugins = body["plugins"].as_array().map(|a| a.len()).unwrap_or(0);
                    let is_ready = (status == "ok" && database == "connected")
                        || status == "degraded";
                    if is_ready {
                        if status == "degraded" || database != "connected" {
                            log_line(&format!(
                                "database unavailable —— /api/health status={status}，database={database}（按 D5.4 仍然放行窗口）。"
                            ));
                        }
                        return Ok(ReadyInfo {
                            origin: format!("http://127.0.0.1:{port}"),
                            pid: child.id().unwrap_or(0),
                            status,
                            database,
                            plugins,
                        });
                    }
                    if matches!(attempt, 1 | 5 | 10 | 20 | 25) {
                        log_line(&format!(
                            "健康探针 #{attempt} 未就绪：status={status}，database={database}"
                        ));
                    }
                } else if matches!(attempt, 1 | 5 | 10 | 20 | 25) {
                    log_line(&format!("健康探针 #{attempt} 响应不是合法 JSON"));
                }
            }
            Ok(response) => {
                if matches!(attempt, 1 | 5 | 10 | 20 | 25) {
                    log_line(&format!(
                        "健康探针 #{attempt} HTTP {}",
                        response.status().as_u16()
                    ));
                }
            }
            Err(err) => {
                if matches!(attempt, 1 | 5 | 10 | 20 | 25) {
                    log_line(&format!("健康探针 #{attempt} 请求失败：{err:?}"));
                }
            }
        }

        if attempt < HEALTH_PROBE_ATTEMPTS {
            sleep(Duration::from_millis(HEALTH_PROBE_INTERVAL_MS)).await;
        }
    }

    Err(format!(
        "就绪探针超时（{HEALTH_PROBE_ATTEMPTS} 次 × {HEALTH_PROBE_INTERVAL_MS} ms）。"
    ))
}

/// 解析 `[Server] Cordis 基座已就绪 → http://localhost:<port>` 的端口。
fn parse_handshake_port(line: &str) -> Option<u16> {
    let idx = line.find(HANDSHAKE_PREFIX)?;
    let rest = &line[idx + HANDSHAKE_PREFIX.len()..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u16>().ok().filter(|p| *p > 0)
}

async fn terminate(child: &mut Child, pid: u32, reason: &str) {
    log_line(&format!("结束 server 子进程（pid={pid}，reason={reason}）"));
    #[cfg(windows)]
    {
        let status = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await;
        match status {
            Ok(s) => log_line(&format!("已执行 taskkill /PID {pid} /T /F（exitCode={:?}）", s.code())),
            Err(err) => log_line(&format!("taskkill 调用失败（pid={pid}）：{err}")),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = child.kill().await;
    }
    let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
}

fn tail_text(tail: &Arc<Mutex<Vec<String>>>) -> String {
    tail.lock()
        .unwrap()
        .iter()
        .rev()
        .take(40)
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("\n")
}

// ------------------------------------------------------------
// 路径与布局
// ------------------------------------------------------------

struct Layout {
    user_data: PathBuf,
    db_path: PathBuf,
    plugins_root: PathBuf,
    logs_dir: PathBuf,
    web_dist: PathBuf,
    migrations: PathBuf,
    sidecar: Option<PathBuf>,
    bun: Option<PathBuf>,
    dev: bool,
}

fn resolve_layout(app: &AppHandle) -> Result<Layout, String> {
    let dev = crate::layout::dev_mode();
    let repo = crate::layout::repo_root();

    let user_data = crate::layout::user_data_root();

    let resource_dir = app
        .path()
        .resource_dir()
        .map_err(|err| format!("无法解析 Tauri 资源目录：{err}"))?;

    // 前端产物优先取更新器替换过的 <userData>/app-runtime/web-dist（见 layout::web_dist_root）。
    let web_dist = std::env::var("NOVELMUSE_WEB_DIST")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::layout::web_dist_root(dev, &repo, &user_data, &resource_dir));

    let migrations = if dev {
        repo.join("packages").join("db").join("drizzle")
    } else {
        resource_dir.join("drizzle")
    };

    let plugins_root = crate::layout::plugins_root(dev, &repo, &user_data);

    let sidecar_candidates = if dev {
        vec![repo
            .join("apps")
            .join("server-rs")
            .join("sidecar")
            .join("plugin-host.ts")]
    } else {
        vec![resource_dir
            .join("plugin-host")
            .join("apps")
            .join("server-rs")
            .join("sidecar")
            .join("plugin-host.ts")]
    };
    let sidecar = sidecar_candidates.into_iter().find(|p| p.is_file());

    let bun = resolve_bun(&resource_dir);

    Ok(Layout {
        db_path: user_data.join("data").join("novelmuse.db"),
        logs_dir: user_data.join("logs"),
        user_data,
        plugins_root,
        web_dist,
        migrations,
        sidecar,
        bun,
        dev,
    })
}

fn ensure_layout(layout: &Layout) -> Result<(), String> {
    for dir in [
        layout.user_data.join("data"),
        layout.db_path.parent().unwrap_or(&layout.user_data).to_path_buf(),
        layout.user_data.join("data").join("projects"),
        layout.plugins_root.clone(),
        layout.plugins_root.join("local"),
        layout.logs_dir.clone(),
    ] {
        fs::create_dir_all(&dir)
            .map_err(|err| format!("创建目录失败（{}）：{err}", dir.display()))?;
    }
    if !layout.web_dist.is_dir() {
        log_line(&format!(
            "WARN 前端产物目录不存在：{}（请先执行 node apps/web-rs/build.mjs）",
            layout.web_dist.display()
        ));
    }
    Ok(())
}

/// 递归复制且不覆盖已有文件（首启播种 / 升级补齐缺失文件，保留用户改动）。
fn copy_dir_no_clobber(src: &Path, dst: &Path) -> (usize, usize) {
    let mut copied = 0usize;
    let mut skipped = 0usize;
    let Ok(entries) = fs::read_dir(src) else {
        return (copied, skipped);
    };
    if fs::create_dir_all(dst).is_err() {
        return (copied, skipped);
    }
    for entry in entries.flatten() {
        let from = entry.path();
        let to = dst.join(entry.file_name());
        match entry.file_type() {
            Ok(ft) if ft.is_dir() => {
                let (c, s) = copy_dir_no_clobber(&from, &to);
                copied += c;
                skipped += s;
            }
            Ok(ft) if ft.is_file() => {
                if to.exists() {
                    skipped += 1;
                } else if fs::copy(&from, &to).is_ok() {
                    copied += 1;
                }
            }
            _ => {}
        }
    }
    (copied, skipped)
}

/// 打包态首启播种：把安装包自带的 `seed-plugins/{auto,manual,shared}` 复制到
/// `<userData>/plugins/`（已存在不覆盖），并让 `<plugins>/node_modules` 指向
/// sidecar 的依赖目录，供磁盘插件（autowrite / publish / workbench 等）解析依赖。
/// 缺了这一步，桌面端只剩 20 个内置插件：技能库只有 1 个技能、发布中心 404。
fn seed_plugins(layout: &Layout, resource_dir: &Path) {
    let src_root = resource_dir.join("seed-plugins");
    if !src_root.is_dir() {
        log_line(&format!(
            "WARN 安装包缺少 seed-plugins 目录：{}（技能库与磁盘插件将不可用）",
            src_root.display()
        ));
        return;
    }
    for mode in ["auto", "manual", "shared"] {
        let src = src_root.join(mode);
        if !src.is_dir() {
            continue;
        }
        let dst = layout.plugins_root.join(mode);
        let (copied, skipped) = copy_dir_no_clobber(&src, &dst);
        log_line(&format!(
            "插件播种：seed-plugins/{mode} → {}（复制 {copied} 个文件，跳过 {skipped} 个）",
            dst.display()
        ));
    }
    let _ = fs::create_dir_all(layout.plugins_root.join("local"));

    let sidecar_modules = resource_dir.join("plugin-host").join("node_modules");
    let link = layout.plugins_root.join("node_modules");
    if sidecar_modules.is_dir() {
        if !crate::updater::fs_util::ensure_junction(&link, &sidecar_modules) {
            log_line(&format!(
                "WARN 插件依赖目录 junction 未就位：{} → {}",
                link.display(),
                sidecar_modules.display()
            ));
        }
    }
}

fn resolve_bun(resource_dir: &Path) -> Option<PathBuf> {
    if let Ok(raw) = std::env::var(BUN_BIN_ENV) {
        let p = PathBuf::from(raw.trim());
        if p.is_file() {
            return Some(p);
        }
        log_line(&format!(
            "WARN {BUN_BIN_ENV} 指向的文件不存在：{}",
            p.display()
        ));
    }
    let packaged = if cfg!(windows) {
        resource_dir.join("bun").join("bun.exe")
    } else {
        resource_dir.join("bun").join("bun")
    };
    if packaged.is_file() {
        return Some(packaged);
    }
    std::env::var("BUN_BIN")
        .ok()
        .map(|v| PathBuf::from(v.trim()))
        .filter(|p| p.is_file())
}

// ------------------------------------------------------------
// 二进制解析与环境装配
// ------------------------------------------------------------

fn build_spec(app: &AppHandle, layout: &Layout) -> Result<LaunchSpec, String> {
    let binary = resolve_binary(app, layout)?;
    // 固定端口优先：localStorage 按 origin（含端口）隔离，每次换随机端口会让
    // 导览「已看过」、dock 布局、主题等本地状态全部丢失（新手引导每次启动都弹）。
    let port = pick_preferred_port()?;
    let plugin_port = pick_free_port_excluding(port)?;

    let cwd = if layout.dev {
        crate::layout::repo_root()
    } else {
        app.path()
            .resource_dir()
            .map_err(|err| format!("无法解析 Tauri 资源目录：{err}"))?
    };

    // 用 vars_os 逐项转字符串：非 UTF-8 的键值（Windows 上偶见）跳过而非 panic。
    let mut env: BTreeMap<String, String> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect();
    // D6：显式剔除「不注入」变量（Rust 引擎不需要 ELECTRON_RUN_AS_NODE）。
    for key in [
        "ADMIN_USERNAME",
        "ADMIN_PASSWORD",
        "JWT_EXPIRES_IN",
        "COOKIE_SECURE",
        "NOVELMUSE_DB_ENGINE",
        "ELECTRON_RUN_AS_NODE",
        "AI_PROVIDER",
    ] {
        env.remove(key);
    }
    for key in env.keys().cloned().collect::<Vec<_>>() {
        let upper = key.to_ascii_uppercase();
        if upper.starts_with("OPENAI_")
            || upper.starts_with("OLLAMA_")
            || upper.starts_with("CUSTOM_AI_")
            || upper.starts_with("AI_SSRF_")
        {
            env.remove(&key);
        }
    }

    env.insert("NODE_ENV".into(), if layout.dev { "development" } else { "production" }.into());
    env.insert("PORT".into(), port.to_string());
    env.insert("HOST".into(), "127.0.0.1".into());
    env.insert("HOST_MODE".into(), "all".into());
    env.insert("DISABLE_PROXY_DETECT".into(), "1".into());
    env.insert("DB_PATH".into(), layout.db_path.to_string_lossy().into_owned());
    env.insert(
        "MIGRATIONS_DIR".into(),
        layout.migrations.to_string_lossy().into_owned(),
    );
    env.insert(
        "PLUGINS_ROOT".into(),
        layout.plugins_root.to_string_lossy().into_owned(),
    );
    env.insert(
        "WEB_DIST_PATH".into(),
        layout.web_dist.to_string_lossy().into_owned(),
    );
    env.insert("PLUGIN_HOST_PORT".into(), plugin_port.to_string());
    // 注意：**不要**注入 PLUGIN_HOST_URL。Rust server 看到它就会认定「外部已有插件宿主」
    // 而跳过自己拉起 Supervisor —— 结果是 sidecar 根本不存在：
    // /api/health 每次都要等插件查询超时（~1.5s），壳的 1s 探针全部失败、窗口被判启动失败。
    // 只给 PORT / SIDECAR / BUN，让 server 的 Supervisor 在 plugin_port 上拉起 Bun sidecar，
    // 启动成功后再把实际 URL 回填到 effective_config。
    if let Some(sidecar) = &layout.sidecar {
        env.insert(
            "PLUGIN_HOST_SIDECAR".into(),
            sidecar.to_string_lossy().into_owned(),
        );
    }
    if let Some(bun) = &layout.bun {
        env.insert("BUN_BIN".into(), bun.to_string_lossy().into_owned());
    }

    Ok(LaunchSpec {
        binary,
        cwd,
        env,
        port,
    })
}

fn resolve_binary(app: &AppHandle, layout: &Layout) -> Result<PathBuf, String> {
    let binary_name = if cfg!(windows) {
        "novel-server-rs.exe"
    } else {
        "novel-server-rs"
    };
    let mut searched: Vec<PathBuf> = Vec::new();

    // 1) 显式覆盖：设置后不存在则直接失败（不静默回退）。
    if let Ok(raw) = std::env::var(RUST_SERVER_BIN_ENV) {
        let resolved = PathBuf::from(raw.trim());
        searched.push(resolved.clone());
        if resolved.is_file() {
            return Ok(resolved);
        }
        return Err(format!(
            "{RUST_SERVER_BIN_ENV} 指向的 Rust 后端二进制不存在：{}\n已尝试：\n{}",
            resolved.display(),
            join_paths(&searched)
        ));
    }

    if layout.dev {
        let repo = crate::layout::repo_root();
        let target = repo.join("apps").join("server-rs").join("target");
        for sub in ["debug", "release"] {
            let candidate = target.join(sub).join(binary_name);
            searched.push(candidate.clone());
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
        return Err(format!(
            "未找到开发态 Rust 二进制。请先执行 `cargo build -p novel-server-rs`\
             （或 `pnpm build:server:rust`），也可用 {RUST_SERVER_BIN_ENV} 指定绝对路径。\n已尝试：\n{}",
            join_paths(&searched)
        ));
    }

    let resource_dir = app
        .path()
        .resource_dir()
        .map_err(|err| format!("无法解析 Tauri 资源目录：{err}"))?;
    let packaged = resource_dir.join("server-rs").join(binary_name);
    searched.push(packaged.clone());
    if packaged.is_file() {
        return Ok(packaged);
    }
    Err(format!(
        "安装包内未找到 Rust 后端二进制（resources/server-rs）。\n已尝试：\n{}",
        join_paths(&searched)
    ))
}

fn join_paths(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 桌面端优先尝试的固定端口段（低于 Windows 默认临时端口段 49152–65535，
/// 不易被系统随机分配占用）。窗口 origin 稳定后 localStorage 才能跨启动保留。
const PREFERRED_PORTS: std::ops::RangeInclusive<u16> = 38401..=38410;

/// 先按顺序尝试固定端口，全部被占用才回退到系统随机空闲端口。
fn pick_preferred_port() -> Result<u16, String> {
    for candidate in PREFERRED_PORTS {
        if let Ok(listener) = std::net::TcpListener::bind(("127.0.0.1", candidate)) {
            drop(listener);
            return Ok(candidate);
        }
    }
    log_line(&format!(
        "固定端口 {}-{} 均被占用，回退随机端口（本次本地状态不会跨启动保留）",
        PREFERRED_PORTS.start(),
        PREFERRED_PORTS.end()
    ));
    pick_free_port()
}

/// 挑选一个当前空闲的本地 TCP 端口（net-port.ts 同逻辑）。
fn pick_free_port() -> Result<u16, String> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))
        .map_err(|err| format!("无法挑选空闲端口：{err}"))?;
    let port = listener
        .local_addr()
        .map_err(|err| format!("无法读取临时监听器端口：{err}"))?
        .port();
    drop(listener);
    Ok(port)
}

fn pick_free_port_excluding(excluded: u16) -> Result<u16, String> {
    for _ in 0..8 {
        let candidate = pick_free_port()?;
        if candidate != excluded {
            return Ok(candidate);
        }
    }
    pick_free_port()
}

// ------------------------------------------------------------
// 日志
// ------------------------------------------------------------

/// 控制台日志；同时尽力追加到 `<userData>/logs/main.log`。
fn log_line(message: &str) {
    eprintln!("[desktop-tauri] {message}");
    if let Some(dir) = log_dir_hint() {
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("main.log");
        if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
            use std::io::Write;
            let _ = writeln!(file, "[desktop-tauri] {message}");
        }
    }
}

fn log_dir_hint() -> Option<PathBuf> {
    Some(crate::layout::user_data_root().join("logs"))
}
