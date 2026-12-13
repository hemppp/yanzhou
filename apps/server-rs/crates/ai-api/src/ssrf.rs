//! SSRF 出站 URL 守卫。
//!
//! 严格移植自 `apps/server/src/lib/ssrf-guard.ts`：
//!   1. 协议白名单：仅 http/https；
//!   2. 回环地址默认放行（本地 Ollama），可用 `AI_SSRF_ALLOW_LOOPBACK=0` 关闭；
//!   3. 私网 / 链路本地 / 组播 / 保留段默认拦截，`AI_SSRF_ALLOW_PRIVATE=1` 放行；
//!   4. `AI_SSRF_DISABLE=1` 完全关闭；
//!   5. 深度校验额外做 DNS 解析，拦截解析到内网 / 回环地址的域名。
//!
//! 与 TS 的差异：DNS 解析错误在这里被包装成用户可读的中文消息
//! （TS 直接抛出 Node 的 `getaddrinfo ENOTFOUND` 原始信息）。

use std::env;
use std::net::IpAddr;

/// 是否为需要拦截的 IPv4 地址段（回环由调用方单独处理）。
fn is_blocked_ipv4(ip: &str) -> bool {
    let parts: Vec<Option<u8>> = ip.split('.').map(|part| part.parse::<u8>().ok()).collect();
    if parts.len() != 4 || parts.iter().any(Option::is_none) {
        return false;
    }
    let parts: Vec<u8> = parts.into_iter().map(|value| value.unwrap()).collect();
    let (a, b) = (parts[0], parts[1]);
    if a == 10 {
        return true;
    }
    if a == 172 && (16..=31).contains(&b) {
        return true;
    }
    if a == 192 && b == 168 {
        return true;
    }
    // 100.64.0.0/10（CGNAT）
    if a == 100 && (64..=127).contains(&b) {
        return true;
    }
    // 169.254.0.0/16（链路本地，含云元数据 169.254.169.254）
    if a == 169 && b == 254 {
        return true;
    }
    // 224.0.0.0/4（组播）· 240.0.0.0/4（保留）· 0.0.0.0/8（未指定）
    a >= 224 || a == 0
}

/// 是否为需要拦截的 IPv6 地址段（`::1` 回环由调用方单独处理）。
fn is_blocked_ipv6(ip: &str) -> bool {
    let lower = ip.to_ascii_lowercase();
    // 链路本地 fe80::/10（fe80-febf）
    if lower
        .strip_prefix("fe")
        .and_then(|rest| rest.chars().next())
        .map(|c| matches!(c, '8' | '9' | 'a' | 'b'))
        .unwrap_or(false)
    {
        return true;
    }
    // ULA fc00::/7（fc00-fdff）
    if lower.starts_with("fc") || lower.starts_with("fd") {
        return true;
    }
    // 未指定 :: / 组播 ff00::/8 / IPv4 映射 ::ffff:x.x.x.x
    // （与 TS 一致：`^::` 在 IPv4 映射分支之前命中，因此映射地址一律拦截）
    if lower.starts_with("::") {
        return true;
    }
    if lower.starts_with("ff") {
        return true;
    }
    false
}

fn is_loopback_host(host: &str, is_ipv6: bool) -> bool {
    if is_ipv6 {
        return host.eq_ignore_ascii_case("::1");
    }
    host.starts_with("127.") || host == "0:0:0:0:0:0:0:1"
}

fn is_ip_literal(host: &str) -> bool {
    if host.contains(':') {
        return true;
    }
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() != 4 {
        return false;
    }
    parts
        .iter()
        .all(|part| !part.is_empty() && part.len() <= 3 && part.chars().all(|c| c.is_ascii_digit()))
}

/// 解析 baseUrl 并取出（去掉方括号的）host。
fn parse_url(raw: &str) -> Result<reqwest::Url, String> {
    reqwest::Url::parse(raw.trim()).map_err(|_| "AI baseUrl 不是合法的 URL".to_string())
}

fn host_of(url: &reqwest::Url) -> String {
    url.host_str()
        .unwrap_or("")
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string()
}

const METADATA_HOSTNAMES: &[&str] = &["metadata.google.internal", "metadata.goog", "instance-data"];

/// 同步校验。非法 / 被拦截时返回用户可读的错误消息。
pub fn assert_safe_outbound_url(raw_url: &str) -> Result<(), String> {
    assert_safe_outbound_url_with(raw_url, true)
}

fn assert_safe_outbound_url_with(raw_url: &str, allow_loopback_default: bool) -> Result<(), String> {
    if env::var("AI_SSRF_DISABLE").ok().as_deref() == Some("1") {
        return Ok(());
    }

    let allow_loopback = if allow_loopback_default {
        env::var("AI_SSRF_ALLOW_LOOPBACK").ok().as_deref() != Some("0")
    } else {
        false
    };
    let allow_private = env::var("AI_SSRF_ALLOW_PRIVATE").ok().as_deref() == Some("1");

    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Err("AI baseUrl 不能为空".to_string());
    }

    let url = parse_url(trimmed)?;

    // 1. 协议白名单
    let scheme = url.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(format!(
            "AI baseUrl 协议不支持：{scheme}（仅允许 http/https）"
        ));
    }

    // 2. 主机判定
    let host = host_of(&url);
    if host.is_empty() {
        return Err("AI baseUrl 缺少主机名".to_string());
    }

    let is_ipv6 = host.contains(':');

    if !allow_private && METADATA_HOSTNAMES.contains(&host.to_ascii_lowercase().as_str()) {
        return Err("AI baseUrl 指向云元数据端点，已按 SSRF 防护拦截".to_string());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("AI baseUrl 不应包含用户名/密码（userinfo）".to_string());
    }
    if url.query().is_some() {
        return Err("AI baseUrl 不应包含查询参数（?...）".to_string());
    }
    if url.fragment().is_some() {
        return Err("AI baseUrl 不应包含锚点（#...）".to_string());
    }
    if is_loopback_host(&host, is_ipv6) {
        if !allow_loopback {
            return Err("AI baseUrl 指向回环地址，但当前配置不允许访问本机服务".to_string());
        }
        return Ok(());
    }

    if is_ip_literal(&host) && !allow_private {
        let blocked = if is_ipv6 {
            is_blocked_ipv6(&host)
        } else {
            is_blocked_ipv4(&host)
        };
        if blocked {
            return Err(format!(
                "AI baseUrl 指向内网/保留地址（{host}），已按 SSRF 防护拦截。\
                 如确需访问局域网内服务，请设置环境变量 AI_SSRF_ALLOW_PRIVATE=1"
            ));
        }
    }

    Ok(())
}

/// 深度校验：同步规则 + DNS 解析结果检查。
///
/// 适用低频路径（保存配置 / 连接测试 / 模型探测），与 TS `assertSafeOutboundUrlDeep` 一致。
pub async fn assert_safe_outbound_url_deep(raw_url: &str) -> Result<(), String> {
    assert_safe_outbound_url(raw_url)?;

    if env::var("AI_SSRF_DISABLE").ok().as_deref() == Some("1") {
        return Ok(());
    }
    if env::var("AI_SSRF_ALLOW_PRIVATE").ok().as_deref() == Some("1") {
        return Ok(());
    }

    let url = parse_url(raw_url)?;
    let host = host_of(&url);
    if is_ip_literal(&host) {
        return Ok(());
    }

    let addrs = tokio::net::lookup_host((host.as_str(), 0u16))
        .await
        .map_err(|_| format!("无法解析 AI baseUrl 域名：{host}"))?;
    let mut any = false;
    for addr in addrs {
        any = true;
        let ip: IpAddr = addr.ip();
        let ip_text = ip.to_string();
        let is_v6 = ip.is_ipv6();
        if is_loopback_host(&ip_text, is_v6) {
            return Err(format!(
                "AI baseUrl 域名 {host} 解析到回环地址（{ip_text}），已按 SSRF 防护拦截"
            ));
        }
        let blocked = if is_v6 {
            is_blocked_ipv6(&ip_text)
        } else {
            is_blocked_ipv4(&ip_text)
        };
        if blocked {
            return Err(format!(
                "AI baseUrl 域名 {host} 解析到内网/保留地址（{ip_text}），已按 SSRF 防护拦截"
            ));
        }
    }
    if !any {
        return Err(format!("无法解析 AI baseUrl 域名：{host}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_public_and_loopback_literals() {
        assert!(assert_safe_outbound_url("https://api.openai.com/v1").is_ok());
        assert!(assert_safe_outbound_url("http://127.0.0.1:11434/v1").is_ok());
        assert!(assert_safe_outbound_url("http://[::1]:11434/v1").is_ok());
    }

    #[test]
    fn blocks_private_and_metadata() {
        assert!(assert_safe_outbound_url("http://169.254.169.254/latest").is_err());
        assert!(assert_safe_outbound_url("http://192.168.1.10/v1").is_err());
        assert!(assert_safe_outbound_url("http://10.0.0.8/v1").is_err());
        assert!(assert_safe_outbound_url("http://metadata.google.internal/").is_err());
        assert!(assert_safe_outbound_url("file:///etc/passwd").is_err());
    }

    #[test]
    fn rejects_query_and_userinfo() {
        assert!(assert_safe_outbound_url("https://x.com/v1?token=1").is_err());
        assert!(assert_safe_outbound_url("https://user:pass@x.com/v1").is_err());
        assert!(assert_safe_outbound_url("https://x.com/v1#frag").is_err());
    }
}
