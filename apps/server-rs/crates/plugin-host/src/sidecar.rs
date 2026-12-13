//! Bun 插件 sidecar 的进程管理。
//!
//! 现有动态插件（TS + Cordis + Hono）无法直接跑在 Rust 进程里，因此由本模块
//! 负责启动 `apps/server-rs/sidecar/plugin-host.ts`（Bun），并把 stdout/stderr
//! 转进 tracing、等待 `/api/health` 就绪、在 Rust server 退出时走 stdin 协议
//! 优雅关闭。
//!
//! 典型用法（server 启动处）：
//!
//! ```no_run
//! # async fn demo() -> novel_core::AppResult<()> {
//! let mut supervisor = novel_plugin_host::Supervisor::from_env();
//! let base_url = match supervisor.start().await {
//!     Ok(url) => Some(url),
//!     Err(err) => {
//!         // 不 panic：代理层会以 SERVICE_UNAVAILABLE 对外
//!         tracing::error!("插件 sidecar 启动失败: {err}");
//!         None
//!     }
//! };
//! let router = novel_plugin_host::router(base_url);
//! // ... axum::serve(...)
//! supervisor.shutdown().await;
//! # Ok(())
//! # }
//! ```

use std::collections::VecDeque;
use std::env;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use novel_core::{AppError, AppResult};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout, Instant};
use tracing::{info, warn};

const DEFAULT_PORT: u16 = 3780;
const DEFAULT_READY_TIMEOUT_SECS: u64 = 15;
const DEFAULT_SHUTDOWN_TIMEOUT_SECS: u64 = 5;
const SHUTDOWN_TOKEN: &str = "novelmuse:shutdown";
const STDERR_TAIL_LINES: usize = 20;

/// sidecar 启动参数。全部可由环境变量覆盖（见 crate README）。
#[derive(Debug, Clone)]
pub struct SidecarConfig {
    /// 可执行文件（默认 `BUN_BIN` 或 `bun`）。
    pub program: String,
    /// 传给可执行文件的参数（默认 sidecar 脚本路径）。
    pub args: Vec<String>,
    /// sidecar 监听端口，通过 `PLUGIN_HOST_PORT` 注入子进程。
    pub port: u16,
    /// Rust 反向代理使用的基地址（`PLUGIN_HOST_URL`，默认 `http://127.0.0.1:{port}`）。
    pub base_url: String,
    /// 透传给子进程的 `PLUGINS_ROOT`。
    pub plugins_root: Option<PathBuf>,
    /// 子进程工作目录（默认仓库根，便于解析 .env 与相对路径）。
    pub work_dir: Option<PathBuf>,
    /// 等待 `/api/health` 就绪的超时，默认 15s。
    pub ready_timeout: Duration,
    /// 写入 `novelmuse:shutdown` 后等待进程退出的超时，默认 5s。
    pub shutdown_timeout: Duration,
}

impl SidecarConfig {
    /// 从环境变量构造配置。不执行 IO，不 panic。
    pub fn from_env() -> Self {
        let port = env_u16("PLUGIN_HOST_PORT").unwrap_or(DEFAULT_PORT);
        let base_url = env::var("PLUGIN_HOST_URL")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| format!("http://127.0.0.1:{port}"))
            .trim_end_matches('/')
            .to_string();

        let repo_root = find_repo_root();
        let (program, args) = command_from_env(repo_root.as_deref());

        let plugins_root = env::var("PLUGINS_ROOT")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .or_else(|| env::var("PLUGINS_DIR").ok().filter(|value| !value.trim().is_empty()))
            .map(PathBuf::from);

        Self {
            program,
            args,
            port,
            base_url,
            plugins_root,
            work_dir: repo_root,
            ready_timeout: Duration::from_secs(
                env_u64("PLUGIN_HOST_READY_TIMEOUT_SECS").unwrap_or(DEFAULT_READY_TIMEOUT_SECS),
            ),
            shutdown_timeout: Duration::from_secs(
                env_u64("PLUGIN_HOST_SHUTDOWN_TIMEOUT_SECS").unwrap_or(DEFAULT_SHUTDOWN_TIMEOUT_SECS),
            ),
        }
    }

    /// `/api/health` 探测地址。
    pub fn health_url(&self) -> String {
        format!("{}/api/health", self.base_url)
    }

    /// 用于日志/错误信息的命令行摘要。
    pub fn command_line(&self) -> String {
        let mut parts = Vec::with_capacity(self.args.len() + 1);
        parts.push(quote_if_needed(&self.program));
        parts.extend(self.args.iter().map(|arg| quote_if_needed(arg)));
        parts.join(" ")
    }
}

/// 已启动并完成健康检查的 sidecar 进程。
pub struct Sidecar {
    config: SidecarConfig,
    child: Child,
    stdin: Option<ChildStdin>,
    client: reqwest::Client,
    ready: bool,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
    log_tasks: Vec<JoinHandle<()>>,
}

impl Sidecar {
    /// 启动 sidecar 并等待 `/api/health` 就绪。
    ///
    /// 失败时返回 [`AppError::Unavailable`]（含命令行与 stderr 末尾），
    /// 且会确保子进程已被回收，不留下僵尸进程。
    pub async fn spawn(config: SidecarConfig) -> AppResult<Self> {
        if config.program.trim().is_empty() {
            return Err(AppError::Unavailable(
                "插件 sidecar 可执行文件为空（检查 PLUGIN_HOST_CMD / BUN_BIN）".to_string(),
            ));
        }
        // 默认命令的最后一个参数是脚本路径：提前给出明确错误，而不是让 bun 报“找不到文件”。
        if let Some(script) = config.args.last() {
            if looks_like_script(script) && !Path::new(script).exists() {
                return Err(AppError::Unavailable(format!(
                    "插件 sidecar 入口不存在: {script}（可用 PLUGIN_HOST_SIDECAR 覆盖）"
                )));
            }
        }

        let mut command = Command::new(&config.program);
        command
            .args(&config.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .env("PLUGIN_HOST_PORT", config.port.to_string());
        if let Some(root) = &config.plugins_root {
            command.env("PLUGINS_ROOT", root);
        }
        if let Some(dir) = &config.work_dir {
            if dir.exists() {
                command.current_dir(dir);
            }
        }

        info!(
            command = %config.command_line(),
            url = %config.base_url,
            ready_timeout_secs = config.ready_timeout.as_secs(),
            "启动插件 sidecar"
        );

        let mut child = command.spawn().map_err(|err| {
            AppError::Unavailable(format!(
                "无法启动插件 sidecar（{}）: {err}。可通过 BUN_BIN 指定 Bun 绝对路径，\
                 或用 PLUGIN_HOST_CMD 指定完整命令。",
                config.command_line()
            ))
        })?;

        let stdin = child.stdin.take();
        let stderr_tail = Arc::new(Mutex::new(VecDeque::with_capacity(STDERR_TAIL_LINES)));
        let mut log_tasks = Vec::new();

        if let Some(stdout) = child.stdout.take() {
            log_tasks.push(tokio::spawn(pump_lines("stdout", stdout, None)));
        }
        if let Some(stderr) = child.stderr.take() {
            log_tasks.push(tokio::spawn(pump_lines(
                "stderr",
                stderr,
                Some(stderr_tail.clone()),
            )));
        }

        // 健康探测单独限时：否则「端口已监听但一直不响应」会绕过 15s 就绪超时。
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        let mut sidecar = Self {
            config,
            child,
            stdin,
            client,
            ready: false,
            stderr_tail,
            log_tasks,
        };

        if let Err(err) = sidecar.wait_ready().await {
            sidecar.terminate().await;
            return Err(err);
        }

        info!(url = %sidecar.config.base_url, "插件 sidecar 已就绪");
        Ok(sidecar)
    }

    /// 反向代理应使用的基地址。
    pub fn base_url(&self) -> &str {
        &self.config.base_url
    }

    /// 是否已通过 `/api/health` 探测。
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    /// 优雅关闭：先写 stdin 协议，超时则强杀。
    pub async fn shutdown(&mut self) {
        if let Some(mut stdin) = self.stdin.take() {
            let token = format!("{SHUTDOWN_TOKEN}\n");
            if let Err(err) = stdin.write_all(token.as_bytes()).await {
                warn!(%err, "写入 sidecar 关闭协议失败，将直接等待退出");
            }
            let _ = stdin.flush().await;
            // 关闭 stdin：即便进程没解析 token，也能感知父进程不再输入。
            drop(stdin);
        }

        match timeout(self.config.shutdown_timeout, self.child.wait()).await {
            Ok(Ok(status)) => info!(%status, "插件 sidecar 已退出"),
            Ok(Err(err)) => warn!(%err, "等待插件 sidecar 退出失败"),
            Err(_) => {
                warn!(
                    timeout_secs = self.config.shutdown_timeout.as_secs(),
                    "插件 sidecar 未在超时内退出，强制结束"
                );
                let _ = self.child.start_kill();
                let _ = self.child.wait().await;
            }
        }

        self.ready = false;
        for task in self.log_tasks.drain(..) {
            task.abort();
        }
    }

    async fn wait_ready(&mut self) -> AppResult<()> {
        let deadline = Instant::now() + self.config.ready_timeout;
        let health_url = self.config.health_url();
        let mut last_error: String;

        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    return Err(AppError::Unavailable(format!(
                        "插件 sidecar 启动后立即退出（{status}）{}",
                        self.tail_hint()
                    )));
                }
                Ok(None) => {}
                Err(err) => {
                    warn!(%err, "查询 sidecar 进程状态失败");
                }
            }

            match self.client.get(health_url.as_str()).send().await {
                Ok(response) if response.status().is_success() => {
                    self.ready = true;
                    return Ok(());
                }
                Ok(response) => last_error = format!("HTTP {}", response.status()),
                Err(err) => last_error = err.to_string(),
            }

            if Instant::now() >= deadline {
                return Err(AppError::Unavailable(format!(
                    "插件 sidecar 在 {}s 内未就绪（{health_url}，最后错误: {last_error}）{}",
                    self.config.ready_timeout.as_secs(),
                    self.tail_hint()
                )));
            }

            sleep(Duration::from_millis(250)).await;
        }
    }

    async fn terminate(&mut self) {
        let _ = self.child.start_kill();
        let _ = self.child.wait().await;
        self.ready = false;
        for task in self.log_tasks.drain(..) {
            task.abort();
        }
    }

    fn tail_hint(&self) -> String {
        let tail = self
            .stderr_tail
            .lock()
            .map(|lines| lines.iter().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        if tail.is_empty() {
            String::new()
        } else {
            format!("\nsidecar stderr 末尾:\n{}", tail.join("\n"))
        }
    }
}

impl Drop for Sidecar {
    fn drop(&mut self) {
        // best-effort：未显式 shutdown 时至少不要留下孤儿进程。
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.start_kill();
        }
    }
}

/// sidecar 生命周期管理器：把「按需启动 + 优雅关闭」收口成一个小对象。
pub struct Supervisor {
    config: SidecarConfig,
    sidecar: Option<Sidecar>,
}

impl Supervisor {
    /// 使用环境变量配置。
    pub fn from_env() -> Self {
        Self::new(SidecarConfig::from_env())
    }

    pub fn new(config: SidecarConfig) -> Self {
        Self {
            config,
            sidecar: None,
        }
    }

    /// 与 Rust 反向代理共享的目标地址。
    pub fn base_url(&self) -> &str {
        &self.config.base_url
    }

    /// 是否有一个已就绪的 sidecar。
    pub fn is_running(&self) -> bool {
        self.sidecar.as_ref().is_some_and(Sidecar::is_ready)
    }

    /// 启动 sidecar，返回代理基地址。失败不 panic。
    pub async fn start(&mut self) -> AppResult<String> {
        if self.is_running() {
            return Ok(self.config.base_url.clone());
        }
        // 残留的未就绪实例先清掉，避免端口/进程叠加。
        if let Some(mut stale) = self.sidecar.take() {
            stale.shutdown().await;
        }

        let sidecar = Sidecar::spawn(self.config.clone()).await?;
        let url = sidecar.base_url().to_string();
        self.sidecar = Some(sidecar);
        Ok(url)
    }

    /// 语义化别名：需要时确保 sidecar 已启动。
    pub async fn ensure_started(&mut self) -> AppResult<String> {
        self.start().await
    }

    /// 优雅关闭（幂等）。
    pub async fn shutdown(&mut self) {
        if let Some(mut sidecar) = self.sidecar.take() {
            sidecar.shutdown().await;
        }
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        if let Some(sidecar) = self.sidecar.take() {
            drop(sidecar); // Sidecar::drop 负责 kill_on_drop / start_kill
        }
    }
}

/// 从环境变量启动 sidecar 的便捷入口。
pub async fn start_from_env() -> AppResult<Supervisor> {
    let mut supervisor = Supervisor::from_env();
    supervisor.start().await?;
    Ok(supervisor)
}

// ------------------------------------------------------------
// 内部工具
// ------------------------------------------------------------

async fn pump_lines<R>(
    stream: &'static str,
    reader: R,
    stderr_tail: Option<Arc<Mutex<VecDeque<String>>>>,
) where
    R: AsyncRead + Unpin,
{
    let mut lines = BufReader::new(reader).lines();
    loop {
        match lines.next_line().await {
            Ok(Some(line)) => {
                if let Some(tail) = &stderr_tail {
                    if let Ok(mut tail) = tail.lock() {
                        if tail.len() == STDERR_TAIL_LINES {
                            tail.pop_front();
                        }
                        tail.push_back(line.clone());
                    }
                }
                info!(target: "plugin_sidecar", stream = stream, line = %line);
            }
            Ok(None) => break,
            Err(err) => {
                warn!(target: "plugin_sidecar", stream = stream, %err, "读取 sidecar 输出失败");
                break;
            }
        }
    }
}

fn command_from_env(repo_root: Option<&Path>) -> (String, Vec<String>) {
    if let Some(raw) = env::var("PLUGIN_HOST_CMD")
        .ok()
        .filter(|value| !value.trim().is_empty())
    {
        let mut parts = split_command_line(&raw);
        if !parts.is_empty() {
            let program = parts.remove(0);
            return (program, parts);
        }
    }

    let program = env::var("BUN_BIN")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "bun".to_string());

    let script = env::var("PLUGIN_HOST_SIDECAR")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            repo_root.map(|root| {
                root.join("apps")
                    .join("server-rs")
                    .join("sidecar")
                    .join("plugin-host.ts")
            })
        })
        .unwrap_or_else(|| {
            // 编译期兜底：crates/plugin-host → apps/server-rs/sidecar。
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../sidecar/plugin-host.ts")
        });

    (program, vec![script.to_string_lossy().into_owned()])
}

fn looks_like_script(arg: &str) -> bool {
    arg.ends_with(".ts") || arg.ends_with(".js") || arg.ends_with(".mjs")
}

fn quote_if_needed(value: &str) -> String {
    if value.contains(' ') {
        format!("\"{value}\"")
    } else {
        value.to_string()
    }
}

/// 极简命令行切分：支持单/双引号（用于含空格的 Windows 路径）。
fn split_command_line(input: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                } else if ch == '\\' && q == '"' && matches!(chars.peek(), Some('"')) {
                    // 只把 \" 当转义；单个反斜杠保留（Windows 路径）。
                    chars.next();
                    current.push('"');
                } else {
                    current.push(ch);
                }
            }
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                } else if ch.is_whitespace() {
                    if !current.is_empty() {
                        parts.push(std::mem::take(&mut current));
                    }
                } else {
                    current.push(ch);
                }
            }
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

fn find_repo_root() -> Option<PathBuf> {
    if let Ok(cwd) = env::current_dir() {
        if let Some(root) = walk_up_for_workspace(&cwd) {
            return Some(root);
        }
    }
    walk_up_for_workspace(Path::new(env!("CARGO_MANIFEST_DIR")))
}

fn walk_up_for_workspace(start: &Path) -> Option<PathBuf> {
    let mut dir = start;
    loop {
        if dir.join("pnpm-workspace.yaml").exists() {
            return Some(dir.to_path_buf());
        }
        dir = dir.parent()?;
    }
}

fn env_u16(name: &str) -> Option<u16> {
    env::var(name).ok()?.trim().parse().ok()
}

fn env_u64(name: &str) -> Option<u64> {
    env::var(name).ok()?.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_quoted_command() {
        assert_eq!(
            split_command_line(r#""C:\Program Files\bun.exe" "C:\my dir\plugin-host.ts""#),
            vec![
                r"C:\Program Files\bun.exe".to_string(),
                r"C:\my dir\plugin-host.ts".to_string(),
            ]
        );
    }

    #[test]
    fn default_command_targets_sidecar_script() {
        let (program, args) = command_from_env(None);
        assert!(!program.is_empty());
        assert_eq!(args.len(), 1);
        assert!(args[0].ends_with("plugin-host.ts"));
    }
}
