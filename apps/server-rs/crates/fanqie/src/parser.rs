//! Share text / link / bare book id parsing.
//!
//! This is a clean-room implementation of the documented behavior. Network
//! redirects are delegated to a small trait so the parser can be unit-tested
//! without touching the network.

use std::time::Duration;

use async_trait::async_trait;

use crate::error::{FanqieError, FanqieResult};
use crate::security;

pub const MIN_BOOK_ID_DIGITS: usize = 10;
pub const MAX_BOOK_ID_DIGITS: usize = 25;
pub const MAX_INPUT_LENGTH: usize = 2048;
pub const DEFAULT_RESOLVE_TIMEOUT: Duration = Duration::from_secs(15);
pub const DEFAULT_MAX_REDIRECTS: usize = 5;

#[derive(Debug, Clone, Default)]
pub struct SharePage {
    pub final_url: String,
    pub history: Vec<String>,
    pub text: String,
}

/// Minimal page-fetching surface needed by the parser. The protocol crate's
/// HTTP client implements this once it is wired in.
#[async_trait]
pub trait SharePageFetcher: Send + Sync {
    async fn fetch_following_redirects(
        &self,
        url: &str,
        timeout: Duration,
        max_redirects: usize,
    ) -> FanqieResult<SharePage>;

    async fn fetch_text(
        &self,
        url: &str,
        desktop: bool,
        timeout: Duration,
    ) -> FanqieResult<SharePage>;
}

pub fn is_valid_book_id(value: &str) -> bool {
    let value = value.trim();
    value.len() >= MIN_BOOK_ID_DIGITS
        && value.len() <= MAX_BOOK_ID_DIGITS
        && value.bytes().all(|byte| byte.is_ascii_digit())
}

pub fn normalize_book_id(value: Option<&str>) -> FanqieResult<String> {
    let value = value.unwrap_or("").trim();
    if value.is_empty() {
        return Err(FanqieError::invalid_input("请提供番茄小说 bookId"));
    }
    if !is_valid_book_id(value) {
        return Err(FanqieError::invalid_input(format!(
            "bookId 必须是 {MIN_BOOK_ID_DIGITS}-{MAX_BOOK_ID_DIGITS} 位数字"
        )));
    }
    Ok(value.to_string())
}

/// Resolve a share message / URL / bare id into a Fanqie book id.
pub async fn resolve_book_id(
    input: &str,
    fetcher: &dyn SharePageFetcher,
) -> FanqieResult<String> {
    let text = input.trim();
    if text.is_empty() {
        return Err(FanqieError::invalid_input(
            "请输入番茄小说链接、分享文案或书号",
        ));
    }
    if text.encode_utf16().count() > MAX_INPUT_LENGTH {
        return Err(FanqieError::invalid_input(format!(
            "分享文案过长（最多 {MAX_INPUT_LENGTH} 字符）"
        )));
    }

    if is_valid_book_id(text) {
        return Ok(text.to_string());
    }

    let first_url = extract_first_url(text);
    // Validate before any literal extraction: a blocked URL in the message must
    // never reach the network even if another token looks like an id.
    if let Some(url) = first_url.as_deref() {
        security::validate_outbound_url(url)?;
    }

    if let Some(book_id) = extract_book_id_from_text(text) {
        return Ok(book_id);
    }

    let Some(url) = first_url else {
        return Err(FanqieError::invalid_input(
            "没有找到有效链接，请粘贴包含 http(s) 链接的分享文案",
        ));
    };

    let redirect = fetcher
        .fetch_following_redirects(&url, DEFAULT_RESOLVE_TIMEOUT, DEFAULT_MAX_REDIRECTS)
        .await?;

    for candidate in std::iter::once(&redirect.final_url).chain(redirect.history.iter()) {
        if let Some(book_id) = extract_book_id_from_text(candidate) {
            return Ok(book_id);
        }
    }
    if let Some(book_id) = book_id_from_html(&redirect.text) {
        return Ok(book_id);
    }

    if redirect.final_url.contains("/reader/") {
        security::validate_outbound_url(&redirect.final_url)?;
        let desktop = fetcher
            .fetch_text(&redirect.final_url, true, DEFAULT_RESOLVE_TIMEOUT)
            .await?;
        if let Some(book_id) = book_id_from_html(&desktop.text) {
            return Ok(book_id);
        }
    }

    Err(FanqieError::invalid_input(
        "未能从链接中提取 book_id，请换一条链接或直接粘贴 PC 端网页地址",
    ))
}

pub fn extract_first_url(text: &str) -> Option<String> {
    const STOP: &[char] = &[
        ' ', '\t', '\r', '\n', '<', '>', '"', '\'', '）', ')', '】', ']', '，', ',', '。', '；',
        ';', '、',
    ];

    let lower = text.to_ascii_lowercase();
    let mut search_from = 0;
    while let Some(offset) = lower[search_from..].find("http") {
        let start = search_from + offset;
        let rest = &text[start..];
        let prefix_len = if rest
            .get(..7)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("http://"))
        {
            7
        } else if rest
            .get(..8)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"))
        {
            8
        } else {
            search_from = start + 4;
            continue;
        };
        let after_scheme = &rest[prefix_len..];
        let end = after_scheme
            .char_indices()
            .find_map(|(index, ch)| STOP.contains(&ch).then_some(index))
            .unwrap_or(after_scheme.len());
        let candidate = rest[..prefix_len + end].trim();
        if !candidate.is_empty() {
            return Some(candidate.to_string());
        }
        search_from = start + prefix_len;
    }
    None
}

/// Extract a book id already present literally in text. Reader item ids are
/// intentionally not accepted: only `/page/{id}` and the documented query keys.
pub fn extract_book_id_from_text(text: &str) -> Option<String> {
    let text = text.trim();
    if is_valid_book_id(text) {
        return Some(text.to_string());
    }

    let lower = text.to_ascii_lowercase();
    if let Some(book_id) = digits_after_marker(&lower, "fanqienovel.com/page/") {
        return Some(book_id.to_string());
    }

    for marker in ["book_id=", "bookid=", "series_id="] {
        if let Some(book_id) = digits_after_marker(&lower, marker) {
            return Some(book_id.to_string());
        }
    }
    None
}

pub fn book_id_from_html(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    for marker in ["\"book_id\"", "\"bookid\""] {
        let mut search_from = 0;
        while let Some(offset) = lower[search_from..].find(marker) {
            let start = search_from + offset + marker.len();
            let tail = &html[start..];
            let mut cursor = 0;
            while tail
                .as_bytes()
                .get(cursor)
                .is_some_and(|byte| byte.is_ascii_whitespace())
            {
                cursor += 1;
            }
            if tail.as_bytes().get(cursor) == Some(&b':') {
                cursor += 1;
                while tail
                    .as_bytes()
                    .get(cursor)
                    .is_some_and(|byte| byte.is_ascii_whitespace())
                {
                    cursor += 1;
                }
                if tail.as_bytes().get(cursor) == Some(&b'"') {
                    cursor += 1;
                }
                if let Some(book_id) = digits_at(&tail[cursor..]) {
                    return Some(book_id.to_string());
                }
            }
            search_from = start;
        }
    }
    if let Some(book_id) = digits_after_marker(&lower, "book_id=") {
        return Some(book_id.to_string());
    }
    digits_after_marker(&lower, "/page/").map(ToOwned::to_owned)
}

fn digits_after_marker<'a>(text: &'a str, marker: &str) -> Option<&'a str> {
    let start = text.find(marker)? + marker.len();
    digits_at(&text[start..])
}

fn digits_at(text: &str) -> Option<&str> {
    let length = text
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    let candidate = &text[..length];
    is_valid_book_id(candidate).then_some(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeFetcher {
        redirect: SharePage,
        desktop: SharePage,
    }

    #[async_trait]
    impl SharePageFetcher for FakeFetcher {
        async fn fetch_following_redirects(
            &self,
            _url: &str,
            _timeout: Duration,
            _max_redirects: usize,
        ) -> FanqieResult<SharePage> {
            Ok(self.redirect.clone())
        }

        async fn fetch_text(
            &self,
            _url: &str,
            _desktop: bool,
            _timeout: Duration,
        ) -> FanqieResult<SharePage> {
            Ok(self.desktop.clone())
        }
    }

    #[test]
    fn book_ids_are_ten_to_twenty_five_digits() {
        assert!(is_valid_book_id("7682836637625093182"));
        assert!(is_valid_book_id("1234567890"));
        assert!(is_valid_book_id("1234567890123456789012345"));
        assert!(!is_valid_book_id("123456789"));
        assert!(!is_valid_book_id("12345678901234567890123456"));
        assert!(!is_valid_book_id("7682836637625093182x"));
    }

    #[test]
    fn normalizes_missing_and_invalid_book_ids() {
        assert_eq!(
            normalize_book_id(Some(" 7682836637625093182 ")).unwrap(),
            "7682836637625093182"
        );
        assert_eq!(
            normalize_book_id(None).unwrap_err().message,
            "请提供番茄小说 bookId"
        );
        assert_eq!(
            normalize_book_id(Some("123")).unwrap_err().message,
            "bookId 必须是 10-25 位数字"
        );
    }

    #[test]
    fn extracts_links_and_ids_without_network() {
        assert_eq!(
            extract_first_url("看看这本书 https://fanqienovel.com/page/7682836637625093182，好看"),
            Some("https://fanqienovel.com/page/7682836637625093182".to_string())
        );
        assert_eq!(
            extract_book_id_from_text(
                "https://fanqienovel.com/page/7682836637625093182?enter_from=share"
            ),
            Some("7682836637625093182".to_string())
        );
        assert_eq!(
            extract_book_id_from_text(
                "https://changdunovel.com/wap/share-v2.html?book_id=7682836637625093182"
            ),
            Some("7682836637625093182".to_string())
        );
        assert_eq!(
            extract_book_id_from_text("https://fanqienovel.com/reader/3512345678901234567"),
            None
        );
    }

    #[test]
    fn extracts_book_id_from_html_shapes() {
        for html in [
            r#"<script>window.__DATA__ = {"book_id":"7682836637625093182"}</script>"#,
            r#"<script>window.__DATA__ = {"bookId": 7682836637625093182}</script>"#,
            r#"<a href="/page/7682836637625093182">"#,
            r#"<meta content="book_id=7682836637625093182">"#,
        ] {
            assert_eq!(
                book_id_from_html(html),
                Some("7682836637625093182".to_string()),
                "{html}"
            );
        }
    }

    #[tokio::test]
    async fn resolves_bare_id_share_text_and_short_link() {
        assert_eq!(
            resolve_book_id("7682836637625093182", &FakeFetcher::default())
                .await
                .unwrap(),
            "7682836637625093182"
        );
        assert_eq!(
            resolve_book_id(
                "分享 https://fanqienovel.com/page/7682836637625093182 给你",
                &FakeFetcher::default()
            )
            .await
            .unwrap(),
            "7682836637625093182"
        );

        let fetcher = FakeFetcher {
            redirect: SharePage {
                final_url:
                    "https://fanqienovel.com/page/7682836637625093182?enter_from=share".to_string(),
                history: vec!["https://changdunovel.com/share/a".to_string()],
                text: String::new(),
            },
            desktop: SharePage::default(),
        };
        assert_eq!(
            resolve_book_id("https://changdunovel.com/share/a", &fetcher)
                .await
                .unwrap(),
            "7682836637625093182"
        );
    }

    #[tokio::test]
    async fn reader_item_id_is_not_used_as_book_id() {
        let fetcher = FakeFetcher {
            redirect: SharePage {
                final_url: "https://fanqienovel.com/reader/3512345678901234567".to_string(),
                history: vec![],
                text: "<html>no id</html>".to_string(),
            },
            desktop: SharePage {
                text: r#"<script>{"book_id":"7682836637625093182"}</script>"#.to_string(),
                ..Default::default()
            },
        };
        assert_eq!(
            resolve_book_id("https://changdunovel.com/share/reader", &fetcher)
                .await
                .unwrap(),
            "7682836637625093182"
        );
    }

    #[tokio::test]
    async fn rejects_blocked_hosts_and_empty_or_long_input() {
        for input in [
            "",
            &"x".repeat(MAX_INPUT_LENGTH + 1),
            "https://evil.example/page/7682836637625093182",
        ] {
            assert!(resolve_book_id(input, &FakeFetcher::default())
                .await
                .is_err());
        }
    }
}

