//! 受白名单约束的 HTTP 客户端。
//!
//! 所有上游请求都必须经过这里：域名白名单、私网/IP 字面量拒绝、逐跳重定向、
//! 超时、原始响应体上限和限长解压。普通页面抓取带有限重试（429/5xx 与网络
//! 错误），APP 签名请求则由上层按批次轮次恢复，避免重复退避。

use std::net::IpAddr;
use std::time::Duration;

use reqwest::header::{ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_LENGTH, LOCATION, REFERER, USER_AGENT};
use reqwest::{Client, Method, Response, Url};

use crate::crypto::gunzip_limited;
use crate::ProtocolError;

/// 页面/JSON 响应的默认上限。
pub const PAGE_LIMIT: usize = 1024 * 1024;
/// APP 正文批次的默认原始响应上限。
pub const BATCH_LIMIT: usize = 8 * 1024 * 1024;
/// APP 正文解压后的默认上限。
pub const DECOMPRESSED_LIMIT: usize = 16 * 1024 * 1024;

/// 普通页面抓取的尝试次数（含首次请求）。
const PAGE_ATTEMPTS: usize = 3;
/// 429/5xx 的退避基数：`600ms × attempt`。
const SERVER_BUSY_BACKOFF: Duration = Duration::from_millis(600);
/// 其他网络错误的退避基数：`500ms × attempt`。
const NETWORK_BACKOFF: Duration = Duration::from_millis(500);

/// 白名单中的 8 个域名。
pub const ALLOWED_HOSTS: &[&str] = &[
    "api.fqnovel.com",
    "api5-normal-sinfonlinea.fqnovel.com",
    "api5-normal-sinfonlineb.fqnovel.com",
    "log5-applog-lq.fqnovel.com",
    "fanqienovel.com",
    "reading.snssdk.com",
    "i.snssdk.com",
    "changdunovel.com",
];

/// 请求使用的浏览器/设备 User-Agent 类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserAgent {
    Mobile,
    Desktop,
}

impl UserAgent {
    fn as_str(self) -> &'static str {
        match self {
            UserAgent::Mobile => {
                "com.dragon.read/61732 (Linux; U; Android 14; zh_CN; 23127PN0CC; Build/UKQ1.230804.001; Cronet/TTNetVersion:8d40f833 2026-03-03 QuicVersion:21ac1950 2025-11-18)"
            }
            UserAgent::Desktop => {
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36"
            }
        }
    }
}

/// 协议层共享的 HTTP 客户端。
#[derive(Debug, Clone)]
pub struct HttpClient {
    timeout: Duration,
    client: Client,
}

/// 跟随重定向后的文本响应。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowedText {
    /// 最后一次非重定向响应对应的 URL。
    pub final_url: String,
    /// 重定向链路中的来源 URL（含初始 URL，不含 final_url）。
    pub history: Vec<String>,
    pub text: String,
}

#[derive(Debug)]
struct FetchedBytes {
    body: Vec<u8>,
    final_url: String,
    history: Vec<String>,
}

/// 失败是否值得重试，以及使用的退避类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RetryClass {
    /// 429 / 5xx：退避 `600ms × attempt`。
    ServerBusy,
    /// 连接失败、超时、读取中断：退避 `500ms × attempt`。
    Network,
    /// 验证码、URL 拦截、4xx、体积超限等确定性失败：不重试。
    Fatal,
}

#[derive(Debug)]
struct FetchFailure {
    error: ProtocolError,
    class: RetryClass,
}

impl FetchFailure {
    fn fatal(error: ProtocolError) -> Self {
        Self {
            error,
            class: RetryClass::Fatal,
        }
    }

    fn network(error: ProtocolError) -> Self {
        Self {
            error,
            class: RetryClass::Network,
        }
    }

    fn server_busy(error: ProtocolError) -> Self {
        Self {
            error,
            class: RetryClass::ServerBusy,
        }
    }
}

impl HttpClient {
    /// 创建客户端。域名/重定向/体积限制在实现中由本类型内部保证。
    pub fn new(timeout: Duration) -> Result<Self, ProtocolError> {
        if timeout.is_zero() {
            return Err(ProtocolError::InvalidInput(
                "HTTP timeout must be greater than zero".to_string(),
            ));
        }
        let client = Client::builder()
            .timeout(timeout)
            .connect_timeout(timeout)
            .redirect(reqwest::redirect::Policy::none())
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .build()
            .map_err(|e| ProtocolError::Upstream(format!("HTTP client init failed: {e}")))?;
        Ok(Self { timeout, client })
    }

    /// 返回配置的请求超时。
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// 获取单页文本；上限 1 MiB，自动处理 gzip 但解压后仍受限。
    pub async fn get_text(
        &self,
        url: &str,
        ua: UserAgent,
    ) -> Result<String, ProtocolError> {
        Ok(self.get_text_following(url, ua).await?.text)
    }

    /// 获取单页文本，并返回逐跳重定向后的最终 URL 与来源链。
    ///
    /// `history` 含初始 URL 和每个重定向来源，不含 `final_url`。每一跳仍会
    /// 经过白名单、协议、超时、响应体上限和限长解压校验。
    ///
    /// 普通抓取最多尝试 3 次：429/5xx 按 `600ms × attempt` 退避，其他网络
    /// 错误按 `500ms × attempt` 退避；验证码、URL 拦截和 4xx 不重试。
    pub async fn get_text_following(
        &self,
        url: &str,
        ua: UserAgent,
    ) -> Result<FollowedText, ProtocolError> {
        let mut attempt = 0usize;
        loop {
            attempt += 1;
            let failure = match self
                .fetch_bytes_following(
                    Method::GET,
                    url,
                    ua,
                    &[],
                    None,
                    PAGE_LIMIT,
                    PAGE_LIMIT,
                )
                .await
            {
                Ok(fetched) => {
                    let text = String::from_utf8(fetched.body).map_err(|_| {
                        ProtocolError::Upstream("response is not UTF-8".to_string())
                    })?;
                    return Ok(FollowedText {
                        final_url: fetched.final_url,
                        history: fetched.history,
                        text,
                    });
                }
                Err(failure) => failure,
            };
            if attempt >= PAGE_ATTEMPTS {
                return Err(failure.error);
            }
            let backoff = match failure.class {
                RetryClass::ServerBusy => SERVER_BUSY_BACKOFF,
                RetryClass::Network => NETWORK_BACKOFF,
                RetryClass::Fatal => return Err(failure.error),
            };
            tokio::time::sleep(backoff * attempt as u32).await;
        }
    }

    /// 获取带独立原始/解压上限的字节响应。
    pub async fn get_bytes(
        &self,
        url: &str,
        ua: UserAgent,
        raw_limit: usize,
        decoded_limit: usize,
    ) -> Result<Vec<u8>, ProtocolError> {
        self.request_bytes(
            Method::GET,
            url,
            ua,
            &[],
            None,
            raw_limit,
            decoded_limit,
        )
        .await
    }

    /// 发送带自定义请求头和可选请求体的请求。
    ///
    /// 所有跳转仍逐跳校验白名单；`headers` 只影响业务请求头，不会绕过
    /// 域名、超时、响应体大小或解压限制。
    pub async fn request_bytes(
        &self,
        method: Method,
        url: &str,
        ua: UserAgent,
        headers: &[(String, String)],
        body: Option<&[u8]>,
        raw_limit: usize,
        decoded_limit: usize,
    ) -> Result<Vec<u8>, ProtocolError> {
        self.request_bytes_following(
            method,
            url,
            ua,
            headers,
            body,
            raw_limit,
            decoded_limit,
        )
        .await
        .map(|response| response.body)
    }

    async fn request_bytes_following(
        &self,
        method: Method,
        url: &str,
        ua: UserAgent,
        headers: &[(String, String)],
        body: Option<&[u8]>,
        raw_limit: usize,
        decoded_limit: usize,
    ) -> Result<FetchedBytes, ProtocolError> {
        self.fetch_bytes_following(method, url, ua, headers, body, raw_limit, decoded_limit)
            .await
            .map_err(|failure| failure.error)
    }

    async fn fetch_bytes_following(
        &self,
        method: Method,
        url: &str,
        ua: UserAgent,
        headers: &[(String, String)],
        body: Option<&[u8]>,
        raw_limit: usize,
        decoded_limit: usize,
    ) -> Result<FetchedBytes, FetchFailure> {
        let mut current = validate_url(url).map_err(FetchFailure::fatal)?;
        let mut referer: Option<String> = None;
        let mut history = Vec::new();
        let sensitive_headers = !headers.is_empty();
        for _hop in 0..=5 {
            let mut request = self
                .client
                .request(method.clone(), current.clone())
                .header(USER_AGENT, ua.as_str())
                .header(ACCEPT_ENCODING, "gzip")
                .timeout(self.timeout);
            for (name, value) in headers {
                request = request.header(name.as_str(), value.as_str());
            }
            if let Some(body) = body {
                request = request.body(body.to_vec());
            }
            if let Some(referer) = referer.as_deref() {
                request = request.header(REFERER, referer);
            }
            let response = request
                .send()
                .await
                .map_err(|e| FetchFailure::network(map_reqwest(e, self.timeout)))?;
            let status = response.status();
            if status.is_redirection() {
                let location = response
                    .headers()
                    .get(LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| {
                        FetchFailure::fatal(ProtocolError::Upstream(
                            "upstream redirect without Location".into(),
                        ))
                    })?;
                let next = current
                    .join(location)
                    .map_err(|_| {
                        FetchFailure::fatal(ProtocolError::InvalidInput(
                            "invalid redirect URL".into(),
                        ))
                    })?;
                let next = validate_url(next.as_str()).map_err(FetchFailure::fatal)?;
                ensure_redirect_allowed(&current, &next, sensitive_headers)
                    .map_err(FetchFailure::fatal)?;
                history.push(current.to_string());
                referer = Some(origin_header(&current));
                current = next;
                continue;
            }
            if !status.is_success() {
                let code = status.as_u16();
                return Err(match code {
                    429 => FetchFailure::server_busy(ProtocolError::RateLimited),
                    404 => FetchFailure::fatal(ProtocolError::BookNotFound),
                    500..=599 => FetchFailure::server_busy(ProtocolError::Upstream(format!(
                        "upstream HTTP {code}: {}",
                        status.canonical_reason().unwrap_or("error")
                    ))),
                    _ => FetchFailure::fatal(ProtocolError::Upstream(format!(
                        "upstream HTTP {code}: {}",
                        status.canonical_reason().unwrap_or("error")
                    ))),
                });
            }
            let body = read_limited(response, raw_limit, decoded_limit).await?;
            return Ok(FetchedBytes {
                body,
                final_url: current.to_string(),
                history,
            });
        }
        Err(FetchFailure::fatal(ProtocolError::Upstream(
            "too many upstream redirects (maximum 5)".into(),
        )))
    }
}

/// 校验 URL 是否在白名单内；公开给解析器在发起请求前做快速拒绝。
pub fn validate_url(raw: &str) -> Result<Url, ProtocolError> {
    let mut url = Url::parse(raw).map_err(|_| ProtocolError::InvalidInput("invalid URL".into()))?;
    let scheme = url.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(ProtocolError::InvalidInput(
            "only http/https URLs are allowed".into(),
        ));
    }
    if raw_authority_has_userinfo(raw)
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(ProtocolError::InvalidInput(
            "URLs with userinfo are not allowed".into(),
        ));
    }
    let port = url
        .port_or_known_default()
        .ok_or_else(|| ProtocolError::InvalidInput("URL has no valid port".into()))?;
    if !matches!(port, 80 | 443) {
        return Err(ProtocolError::InvalidInput(
            "only ports 80 and 443 are allowed".into(),
        ));
    }
    let raw_host = url
        .host_str()
        .ok_or_else(|| ProtocolError::InvalidInput("URL has no host".into()))?;
    let host = raw_host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return Err(ProtocolError::InvalidInput("URL has no host".into()));
    }
    if host != raw_host {
        url.set_host(Some(&host))
            .map_err(|_| ProtocolError::InvalidInput("invalid URL host".into()))?;
    }
    if host.parse::<IpAddr>().is_ok()
        || host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
    {
        return Err(ProtocolError::InvalidInput(
            "private, local or IP-literal hosts are not allowed".into(),
        ));
    }
    if !ALLOWED_HOSTS
        .iter()
        .any(|allowed| host == *allowed || host.ends_with(&format!(".{allowed}")))
    {
        return Err(ProtocolError::InvalidInput(format!(
            "host is not in the Fanqie whitelist: {host}"
        )));
    }
    Ok(url)
}

fn raw_authority_has_userinfo(raw: &str) -> bool {
    let authority = raw
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(raw)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    authority.contains('@')
}

fn origin_header(url: &Url) -> String {
    url.origin().ascii_serialization()
}

fn ensure_redirect_allowed(
    from: &Url,
    to: &Url,
    sensitive_headers: bool,
) -> Result<(), ProtocolError> {
    if from.scheme() == "https" && to.scheme() == "http" {
        return Err(ProtocolError::Upstream(
            "refusing HTTPS-to-HTTP redirect".into(),
        ));
    }
    if sensitive_headers && !same_host(from, to) {
        return Err(ProtocolError::Upstream(
            "refusing cross-host redirect with sensitive headers".into(),
        ));
    }
    Ok(())
}

fn same_host(left: &Url, right: &Url) -> bool {
    let host = |url: &Url| {
        url.host_str()
            .unwrap_or_default()
            .trim_end_matches('.')
            .to_ascii_lowercase()
    };
    host(left) == host(right)
}

async fn read_limited(
    mut response: Response,
    raw_limit: usize,
    decoded_limit: usize,
) -> Result<Vec<u8>, FetchFailure> {
    if let Some(length) = response
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<usize>().ok())
    {
        if length > raw_limit {
            return Err(FetchFailure::fatal(ProtocolError::Upstream(
                "upstream response exceeds the size limit".into(),
            )));
        }
    }
    let encoding = response
        .headers()
        .get(CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut raw = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| {
            FetchFailure::network(ProtocolError::Upstream(format!(
                "response read failed: {e}"
            )))
        })?
    {
        if raw.len().saturating_add(chunk.len()) > raw_limit {
            return Err(FetchFailure::fatal(ProtocolError::Upstream(
                "upstream response exceeds the size limit".into(),
            )));
        }
        raw.extend_from_slice(&chunk);
    }
    if encoding.contains("gzip") {
        return gunzip_limited(&raw, decoded_limit).map_err(FetchFailure::fatal);
    }
    if encoding.contains("deflate") {
        use std::io::Read;
        let mut decoder = flate2::read::ZlibDecoder::new(raw.as_slice());
        let mut out = Vec::new();
        decoder
            .by_ref()
            .take(decoded_limit as u64 + 1)
            .read_to_end(&mut out)
            .map_err(|e| {
                FetchFailure::fatal(ProtocolError::Upstream(format!(
                    "deflate decode failed: {e}"
                )))
            })?;
        if out.len() > decoded_limit {
            return Err(FetchFailure::fatal(ProtocolError::Upstream(
                "decompressed response exceeds the size limit".into(),
            )));
        }
        return Ok(out);
    }
    if encoding.contains("br") {
        return Err(FetchFailure::fatal(ProtocolError::Upstream(
            "brotli responses are not accepted".into(),
        )));
    }
    if raw.len() > decoded_limit {
        return Err(FetchFailure::fatal(ProtocolError::Upstream(
            "response exceeds the size limit".into(),
        )));
    }
    Ok(raw)
}

fn map_reqwest(error: reqwest::Error, timeout: Duration) -> ProtocolError {
    if error.is_timeout() {
        ProtocolError::Timeout
    } else {
        ProtocolError::Upstream(format!(
            "request failed after {}s: {}",
            timeout.as_secs(),
            error.without_url()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    #[test]
    fn whitelist_accepts_exact_and_subdomains() {
        assert!(validate_url("https://fanqienovel.com/page/1").is_ok());
        assert!(validate_url("https://api.fqnovel.com/x").is_ok());
        assert!(validate_url("https://sub.api.fqnovel.com/x").is_ok());
    }

    #[test]
    fn whitelist_rejects_private_and_unknown_hosts() {
        for url in [
            "http://localhost/x",
            "http://127.0.0.1/x",
            "http://10.1.2.3/x",
            "http://[::1]/x",
            "http://evil.local/x",
            "https://example.com/x",
            "file:///etc/passwd",
        ] {
            assert!(validate_url(url).is_err(), "should reject {url}");
        }
    }

    #[test]
    fn url_boundaries_reject_userinfo_and_odd_ports() {
        for url in [
            "https://user@fanqienovel.com/x",
            "https://user:pass@fanqienovel.com/x",
            "https://@fanqienovel.com/x",
            "http://fanqienovel.com:8080/x",
            "https://fanqienovel.com:8443/x",
        ] {
            assert!(validate_url(url).is_err(), "should reject {url}");
        }
        for url in [
            "http://fanqienovel.com/x",
            "https://fanqienovel.com/x",
            "http://fanqienovel.com:443/x",
            "https://fanqienovel.com:80/x",
            "https://fanqienovel.com./x",
            "https://fanqienovel.com/path?email=a@b",
        ] {
            assert!(validate_url(url).is_ok(), "should accept {url}");
        }
        let normalized = validate_url("https://fanqienovel.com./x").unwrap();
        assert_eq!(normalized.host_str(), Some("fanqienovel.com"));
    }

    #[test]
    fn redirect_policy_blocks_downgrade_and_sensitive_cross_hosts() {
        let https = Url::parse("https://fanqienovel.com/a").unwrap();
        let http = Url::parse("http://fanqienovel.com/b").unwrap();
        assert!(ensure_redirect_allowed(&https, &http, false).is_err());

        let other = Url::parse("https://reading.snssdk.com/b").unwrap();
        assert!(ensure_redirect_allowed(&https, &other, true).is_err());
        assert!(ensure_redirect_allowed(&https, &other, false).is_ok());
        let same_host = Url::parse("https://fanqienovel.com/other").unwrap();
        assert!(ensure_redirect_allowed(&https, &same_host, true).is_ok());
        let upgraded = Url::parse("http://fanqienovel.com:443/secure").unwrap();
        assert!(ensure_redirect_allowed(&http, &upgraded, true).is_ok());
    }

    #[test]
    fn referer_uses_origin_only() {
        let url = validate_url("https://Fanqienovel.com./path/to?q=secret").unwrap();
        assert_eq!(origin_header(&url), "https://fanqienovel.com");
        let explicit_port = validate_url("http://fanqienovel.com:443/path?q=secret").unwrap();
        assert_eq!(origin_header(&explicit_port), "http://fanqienovel.com:443");
    }

    #[tokio::test]
    async fn follows_redirects_and_reports_final_url_and_history() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorder = requests.clone();
        let server = tokio::spawn(async move {
            for response in [
                "HTTP/1.1 302 Found\r\nLocation: http://sub.fanqienovel.com/final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
            ] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buffer = [0u8; 4096];
                let read = socket.read(&mut buffer).await.unwrap();
                recorder
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buffer[..read]).to_string());
                socket.write_all(response.as_bytes()).await.unwrap();
            }
        });

        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_proxy()
            .resolve("fanqienovel.com", address)
            .resolve("sub.fanqienovel.com", address)
            .build()
            .unwrap();
        let http = HttpClient {
            timeout: Duration::from_secs(2),
            client,
        };
        let followed = http
            .get_text_following("http://fanqienovel.com/start", UserAgent::Desktop)
            .await
            .unwrap();
        server.await.unwrap();

        assert_eq!(followed.text, "ok");
        assert_eq!(followed.final_url, "http://sub.fanqienovel.com/final");
        assert_eq!(followed.history, vec!["http://fanqienovel.com/start"]);
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests[0].starts_with("GET /start "));
        assert!(requests[1].starts_with("GET /final "));
        assert!(requests[1]
            .to_ascii_lowercase()
            .contains("referer: http://fanqienovel.com"));
        assert!(!requests[1].contains("secret"));
    }

    #[tokio::test]
    async fn redirect_with_sensitive_headers_is_rejected_across_hosts() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buffer = [0u8; 4096];
            let _ = socket.read(&mut buffer).await.unwrap();
            socket
                .write_all(
                    b"HTTP/1.1 302 Found\r\nLocation: http://reading.snssdk.com/final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await
                .unwrap();
        });

        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_proxy()
            .resolve("fanqienovel.com", address)
            .build()
            .unwrap();
        let http = HttpClient {
            timeout: Duration::from_secs(2),
            client,
        };
        let headers = vec![("Cookie".to_string(), "secret-cookie".to_string())];
        let error = http
            .request_bytes(
                Method::GET,
                "http://fanqienovel.com/start",
                UserAgent::Desktop,
                &headers,
                None,
                PAGE_LIMIT,
                PAGE_LIMIT,
            )
            .await
            .unwrap_err();
        server.await.unwrap();

        assert!(matches!(error, ProtocolError::Upstream(_)));
    }

    fn http_response(status: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn mock_client(address: std::net::SocketAddr) -> HttpClient {
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_proxy()
            .resolve("fanqienovel.com", address)
            .build()
            .unwrap();
        HttpClient {
            timeout: Duration::from_secs(5),
            client,
        }
    }

    #[tokio::test]
    async fn retries_server_errors_before_succeeding() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(0usize));
        let counter = requests.clone();
        let server = tokio::spawn(async move {
            for response in [
                http_response("500 Internal Server Error", ""),
                http_response("502 Bad Gateway", ""),
                http_response("200 OK", "ok"),
            ] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buffer = [0u8; 4096];
                let _ = socket.read(&mut buffer).await.unwrap();
                *counter.lock().unwrap() += 1;
                socket.write_all(response.as_bytes()).await.unwrap();
            }
        });

        let http = mock_client(address);
        let followed = http
            .get_text_following("http://fanqienovel.com/start", UserAgent::Desktop)
            .await
            .unwrap();
        server.await.unwrap();

        assert_eq!(followed.text, "ok");
        assert_eq!(*requests.lock().unwrap(), 3);
    }

    #[tokio::test]
    async fn retries_rate_limit_before_succeeding() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(0usize));
        let counter = requests.clone();
        let server = tokio::spawn(async move {
            for response in [
                http_response("429 Too Many Requests", ""),
                http_response("200 OK", "ok"),
            ] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buffer = [0u8; 4096];
                let _ = socket.read(&mut buffer).await.unwrap();
                *counter.lock().unwrap() += 1;
                socket.write_all(response.as_bytes()).await.unwrap();
            }
        });

        let http = mock_client(address);
        let followed = http
            .get_text_following("http://fanqienovel.com/start", UserAgent::Desktop)
            .await
            .unwrap();
        server.await.unwrap();

        assert_eq!(followed.text, "ok");
        assert_eq!(*requests.lock().unwrap(), 2);
    }

    #[tokio::test]
    async fn captcha_page_is_returned_without_retry() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(0usize));
        let counter = requests.clone();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buffer = [0u8; 4096];
            let _ = socket.read(&mut buffer).await.unwrap();
            *counter.lock().unwrap() += 1;
            socket
                .write_all(
                    http_response("200 OK", "<html>captcha 验证码中间页</html>").as_bytes(),
                )
                .await
                .unwrap();
        });

        let http = mock_client(address);
        let text = http
            .get_text("http://fanqienovel.com/start", UserAgent::Desktop)
            .await
            .unwrap();
        server.await.unwrap();

        assert!(text.contains("captcha"));
        assert_eq!(*requests.lock().unwrap(), 1);
    }

    #[tokio::test]
    async fn does_not_retry_client_errors() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(0usize));
        let counter = requests.clone();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buffer = [0u8; 4096];
            let _ = socket.read(&mut buffer).await.unwrap();
            *counter.lock().unwrap() += 1;
            socket
                .write_all(http_response("404 Not Found", "").as_bytes())
                .await
                .unwrap();
        });

        let http = mock_client(address);
        let error = http
            .get_text("http://fanqienovel.com/start", UserAgent::Desktop)
            .await
            .unwrap_err();
        server.await.unwrap();

        assert!(matches!(error, ProtocolError::BookNotFound));
        assert_eq!(*requests.lock().unwrap(), 1);
    }
}
