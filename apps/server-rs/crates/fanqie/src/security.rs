//! SSRF guard for the small number of Fanqie endpoints used by the module.
//!
//! The protocol crate performs the actual outbound HTTP. This module keeps a
//! second, cheap validation at the business boundary so a malformed share URL
//! can never be handed to the protocol layer by mistake.

use crate::error::{FanqieError, FanqieResult};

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

/// Validate an outbound URL against the explicit Fanqie host allow-list.
///
/// Rules:
/// - only `http` / `https`;
/// - only ports 80 and 443 (default ports included);
/// - no userinfo, IP literals, localhost, `.local`, `.internal`;
/// - exact host match or a subdomain of an allow-listed host.
pub fn validate_outbound_url(raw: &str) -> FanqieResult<()> {
    let raw = raw.trim();
    let (scheme, rest) = raw
        .split_once("://")
        .ok_or_else(|| FanqieError::invalid_input("链接格式不正确"))?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return Err(FanqieError::invalid_input("只支持 http(s) 链接"));
    }
    if rest.is_empty() {
        return Err(FanqieError::invalid_input("链接格式不正确"));
    }

    let authority_end = rest
        .find(['/', '?', '#'])
        .unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
        return Err(FanqieError::invalid_input("链接格式不正确"));
    }

    let host = if let Some(after_bracket) = authority.strip_prefix('[') {
        // IPv6 literals are never allowed.
        let _ = after_bracket;
        return Err(FanqieError::invalid_input("不允许访问 IP 地址"));
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => {
                if host.contains(':')
                    || port.is_empty()
                    || !port.bytes().all(|byte| byte.is_ascii_digit())
                {
                    return Err(FanqieError::invalid_input("链接格式不正确"));
                }
                let port = port
                    .parse::<u16>()
                    .map_err(|_| FanqieError::invalid_input("链接格式不正确"))?;
                if !matches!(port, 80 | 443) {
                    return Err(FanqieError::invalid_input("只支持 80/443 端口"));
                }
                host
            }
            None => authority,
        }
    };

    if host.ends_with('.') {
        return Err(FanqieError::invalid_input("链接格式不正确"));
    }
    let host = host.to_ascii_lowercase();
    if host.is_empty() || host.parse::<std::net::IpAddr>().is_ok() {
        return Err(FanqieError::invalid_input("不允许访问 IP 地址"));
    }
    if host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || is_private_ipv4(&host)
    {
        return Err(FanqieError::invalid_input("不允许访问本机或私网地址"));
    }

    // Reject hostnames that are not valid ASCII DNS names. This keeps the
    // parser deterministic and avoids IDN/punycode trickery at this boundary.
    if host
        .bytes()
        .any(|byte| !(byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'.'))
        || host.split('.').any(|label| label.is_empty())
    {
        return Err(FanqieError::invalid_input("链接格式不正确"));
    }

    let allowed = ALLOWED_HOSTS
        .iter()
        .any(|item| host == *item || host.ends_with(&format!(".{item}")));
    if !allowed {
        return Err(FanqieError::invalid_input(
            "链接域名不在番茄小说白名单内",
        ));
    }
    Ok(())
}

fn is_private_ipv4(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() != 4 {
        return false;
    }
    let mut octets = [0u8; 4];
    for (index, part) in parts.iter().enumerate() {
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return false;
        }
        let Ok(value) = part.parse::<u8>() else {
            return false;
        };
        octets[index] = value;
    }
    matches!(
        octets,
        [10, ..]
            | [127, ..]
            | [169, 254, ..]
            | [172, 16..=31, ..]
            | [192, 168, ..]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_explicit_fanqie_hosts_and_subdomains() {
        for url in [
            "https://fanqienovel.com/page/7682836637625093182",
            "https://api.fqnovel.com/novel_ug/share/landing_page?book_id=7682836637625093182",
            "https://api5-normal-sinfonlinea.fqnovel.com/x",
            "https://api5-normal-sinfonlineb.fqnovel.com/x",
            "https://log5-applog-lq.fqnovel.com/x",
            "https://reading.snssdk.com/x",
            "https://i.snssdk.com/x",
            "http://changdunovel.com/share",
            "https://api.fqnovel.com:443/x",
            "http://api.fqnovel.com:80/x",
        ] {
            assert!(validate_outbound_url(url).is_ok(), "should allow {url}");
        }
    }

    #[test]
    fn rejects_arbitrary_hosts_ip_and_localhost() {
        for url in [
            "https://evil.example/x",
            "https://evil.fqnovel.com/x",
            "https://api.fqnovel.com.evil.example/x",
            "https://user@api.fqnovel.com/x",
            "https://127.0.0.1/x",
            "https://10.0.0.8/x",
            "https://[::1]/x",
            "http://localhost/x",
            "http://foo.localhost/x",
            "http://printer.local/x",
            "ftp://fanqienovel.com/x",
            "https://fanqienovel.com:abc/x",
            "https://api.fqnovel.com:8443/x",
            "http://fanqienovel.com:8080/x",
            "https://fanqienovel.com./x",
            "not a url",
        ] {
            assert!(validate_outbound_url(url).is_err(), "should reject {url}");
        }
    }

    #[test]
    fn port_policy_matches_protocol_layer() {
        for url in [
            "https://fanqienovel.com/page/1",
            "https://api.fqnovel.com:443/x",
            "http://changdunovel.com:80/share",
            "https://api.fqnovel.com:8443/x",
            "http://fanqienovel.com:8080/x",
        ] {
            assert_eq!(
                validate_outbound_url(url).is_ok(),
                novel_fanqie_protocol::http::validate_url(url).is_ok(),
                "business and protocol layers disagree on {url}"
            );
        }
    }
}

