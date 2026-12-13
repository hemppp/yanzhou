// ============================================================
// apps/desktop-tauri/src/updater/http.rs
// 极简 HTTP(S) 客户端：仅 http:/https:，支持体积上限、超时、SHA-256 校验。
// 对应 Electron `apps/desktop/src/updater/http.ts`。
//
// 契约来源：ADR D14.3 补充冻结 ——
//   `url` 只允许 `http:` / `https:`；单文件下载上限 **512 MB**；下载超时 **120 s**。
//   D14.3-1：SHA-256 不一致 ⇒ 删除落盘文件并报错（**校验失败绝不进入解压**）。
//
// 重定向：reqwest 默认跟随最多 10 次（≥ Node 版 MAX_REDIRECTS = 5），且 URL
// 协议仍由调用方先行校验。GitHub 的 release 资产是 302 → 另一个主机，
// 跟随重定向后的最终响应体才是我们哈希的对象。
// ============================================================

use std::path::Path;
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::CONTENT_LENGTH;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use super::types::{DOWNLOAD_TIMEOUT_MS, MAX_DOWNLOAD_BYTES};

/// HTTP User-Agent（必须是纯 ASCII —— 与 Electron 版逐字一致）。
pub const USER_AGENT: &str = "Yanzhou-Updater/1.0";

/// 下载过程中任何可预期的失败。
#[derive(Debug)]
pub struct UpdaterHttpError {
    pub kind: HttpErrorKind,
    pub message: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum HttpErrorKind {
    Protocol,
    Network,
    Timeout,
    TooLarge,
    Status,
    Hash,
}

impl UpdaterHttpError {
    fn new(kind: HttpErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    /// 传输层是否值得重试（超时 / 网络断开 / 5xx）。
    pub fn is_transient(&self) -> bool {
        match self.kind {
            HttpErrorKind::Network | HttpErrorKind::Timeout => true,
            HttpErrorKind::Status => self.message.contains("HTTP 5"),
            _ => false,
        }
    }
}

impl std::fmt::Display for UpdaterHttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

/// 构建更新器专用客户端（不读环境代理时与 Electron 直连等价；开启 system-proxy
/// 后自动对齐宿主系统代理，弥补 Tauri 无 `session.resolveProxy` 的缺口）。
fn build_client(timeout_ms: u64) -> Result<reqwest::Client, UpdaterHttpError> {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_millis(timeout_ms))
        .build()
        .map_err(|err| UpdaterHttpError::new(HttpErrorKind::Network, format!("构建 HTTP 客户端失败：{err}")))
}

fn assert_http_protocol(url: &url::Url) -> Result<(), UpdaterHttpError> {
    match url.scheme() {
        "http" | "https" => Ok(()),
        other => Err(UpdaterHttpError::new(
            HttpErrorKind::Protocol,
            format!("协议不被支持（仅允许 http: / https:）: {other}:"),
        )),
    }
}

/// 下载 URL 到内存（用于 manifest.json 这类小文件）。`max_bytes` 默认 8 MB。
pub async fn fetch_to_buffer(
    url: &url::Url,
    max_bytes: Option<u64>,
    timeout_ms: Option<u64>,
) -> Result<Vec<u8>, UpdaterHttpError> {
    let max_bytes = max_bytes.unwrap_or(8 * 1024 * 1024);
    assert_http_protocol(url)?;
    let client = build_client(timeout_ms.unwrap_or(DOWNLOAD_TIMEOUT_MS))?;
    let response = client
        .get(url.clone())
        .send()
        .await
        .map_err(map_reqwest_error)?;
    let status = response.status();
    if !status.is_success() {
        return Err(UpdaterHttpError::new(
            HttpErrorKind::Status,
            format!("HTTP {} — {url}", status.as_u16()),
        ));
    }
    let mut stream = response.bytes_stream();
    let mut buffer: Vec<u8> = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(map_reqwest_error)?;
        if buffer.len() as u64 + chunk.len() as u64 > max_bytes {
            return Err(UpdaterHttpError::new(
                HttpErrorKind::TooLarge,
                format!("响应体超过上限 {max_bytes} 字节: {url}"),
            ));
        }
        buffer.extend_from_slice(&chunk);
    }
    // 与 Electron 版一致：JSON 解析前先剔除 UTF-8 BOM（部分静态托管会带 BOM）。
    if buffer.starts_with(&[0xEF, 0xBB, 0xBF]) {
        buffer.drain(..3);
    }
    Ok(buffer)
}

/// 下载结果。
pub struct DownloadResult {
    pub bytes: u64,
    pub sha256: String,
}

/// 流式下载到文件，**同时**增量计算 sha256，并做上限/超时保护。
///
/// 若给了 `expected_sha256`：不一致 ⇒ **删除落盘文件**并报错（D14.3-1）。
pub async fn download_to_file(
    url: &url::Url,
    dest_path: &Path,
    expected_sha256: Option<&str>,
    on_progress: Option<&(dyn Fn(u64, u64) + Send + Sync)>,
) -> Result<DownloadResult, UpdaterHttpError> {
    assert_http_protocol(url)?;
    if let Some(dir) = dest_path.parent() {
        tokio::fs::create_dir_all(dir)
            .await
            .map_err(|err| UpdaterHttpError::new(HttpErrorKind::Network, format!("创建下载目录失败：{err}")))?;
    }

    let client = build_client(DOWNLOAD_TIMEOUT_MS)?;
    let response = client
        .get(url.clone())
        .send()
        .await
        .map_err(map_reqwest_error)?;
    let status = response.status();
    if !status.is_success() {
        return Err(UpdaterHttpError::new(
            HttpErrorKind::Status,
            format!("HTTP {} — {url}", status.as_u16()),
        ));
    }

    let total_bytes = response
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(0);
    if let Some(cb) = on_progress {
        cb(0, total_bytes);
    }

    let mut file = tokio::fs::File::create(dest_path)
        .await
        .map_err(|err| UpdaterHttpError::new(HttpErrorKind::Network, format!("创建下载文件失败：{err}")))?;
    let mut hasher = Sha256::new();
    let mut received: u64 = 0;
    let mut stream = response.bytes_stream();

    let write_result: Result<(), UpdaterHttpError> = async {
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(map_reqwest_error)?;
            received += chunk.len() as u64;
            if received > MAX_DOWNLOAD_BYTES {
                return Err(UpdaterHttpError::new(
                    HttpErrorKind::TooLarge,
                    format!("下载体积超过上限 {MAX_DOWNLOAD_BYTES} 字节: {url}"),
                ));
            }
            hasher.update(&chunk);
            file.write_all(&chunk)
                .await
                .map_err(|err| UpdaterHttpError::new(HttpErrorKind::Network, format!("写入下载文件失败：{err}")))?;
            if let Some(cb) = on_progress {
                cb(received, total_bytes);
            }
        }
        file.flush()
            .await
            .map_err(|err| UpdaterHttpError::new(HttpErrorKind::Network, format!("刷新下载文件失败：{err}")))?;
        Ok(())
    }
    .await;

    if let Err(err) = write_result {
        drop(file);
        let _ = tokio::fs::remove_file(dest_path).await;
        return Err(err);
    }
    drop(file);

    let actual = hex_lower(&hasher.finalize());
    if let Some(expected) = expected_sha256 {
        let expected = expected.trim().to_ascii_lowercase();
        if !expected.is_empty() && expected != actual {
            let _ = tokio::fs::remove_file(dest_path).await;
            return Err(UpdaterHttpError::new(
                HttpErrorKind::Hash,
                format!("SHA-256 校验失败：期望 {expected}，实际 {actual}"),
            ));
        }
    }

    Ok(DownloadResult {
        bytes: received,
        sha256: actual,
    })
}

fn map_reqwest_error(err: reqwest::Error) -> UpdaterHttpError {
    if err.is_timeout() {
        UpdaterHttpError::new(HttpErrorKind::Timeout, format!("请求超时：{err}"))
    } else {
        UpdaterHttpError::new(HttpErrorKind::Network, format!("请求失败：{err}"))
    }
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// 计算磁盘文件的 sha256（小写十六进制）。
pub async fn sha256_hex_of_file(path: &Path) -> std::io::Result<String> {
    use tokio::io::AsyncReadExt;
    let mut file = tokio::fs::File::open(path).await?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_lower(&hasher.finalize()))
}
