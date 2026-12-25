//! `/api/ai/bookscan/*` —— 公共书榜抓取（晋江 / 番茄 / 七猫 / 起点）。
//!
//! 与 TS 插件 `apps/plugins/manual/novel.bookscan/server/index.ts` 同口径：
//! 榜单 URL 全部来自代码内白名单，抓取前过 SSRF 白名单校验；解析结果进
//! 进程内 30 分钟缓存，抓取失败时返回过期缓存并标 `stale`。
//!
//! ## 为什么在 Rust 侧再实现一份
//! 插件路由经 Bun sidecar 代理，Rust 单机（无 sidecar）时 `/api/plugins/bookscan`
//! 返回 503。扫榜是「联网搜索」同类的基础能力，不能依赖 sidecar 存活。
//!
//! ## 与 TS 的差异
//! - 起点（阅文）只支持**公开分类页**（`/rank/yuepiao` 等），不含登录态榜单；
//!   起点反爬较强，抓取失败一律走缓存 / 502，不重试（与其它书源一致）。
//! - 解析器是手写扫描（不引入 HTML 解析依赖），对页面改版同样脆弱 ——
//!   失败时的提示语会明确说「页面结构可能已变化」。
//! - GBK 解码：晋江页面是 GBK。`encoding_rs` 已在依赖树里（reqwest 传递），
//!   这里显式声明依赖后使用。

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use novel_core::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use novel_fanqie_protocol::font::decrypt_text_drop_unmapped as decrypt_fanqie_text;
use crate::{local_user_id, AiApiState};

pub(crate) fn router() -> Router<AiApiState> {
    Router::new()
        .route("/api/ai/bookscan/sources", get(sources))
        .route("/api/ai/bookscan/rankings", get(rankings))
}

const CACHE_TTL_SECS: i64 = 30 * 60;
const MAX_ITEMS: usize = 50;
const FETCH_TIMEOUT: Duration = Duration::from_secs(15);
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
     (KHTML, like Gecko) Chrome/126.0 Safari/537.36";

// ============================================================
// 数据形状
// ============================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanItem {
    pub rank: usize,
    pub title: String,
    #[serde(default)]
    pub author: String,
    pub novel_id: String,
    #[serde(default)]
    pub intro: String,
    #[serde(default)]
    pub category: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<String>,
    pub url: String,
}

struct Board {
    key: &'static str,
    label: &'static str,
    url: &'static str,
}

struct SourceDef {
    id: &'static str,
    label: &'static str,
    hosts: &'static [&'static str],
    gbk: bool,
    boards: &'static [Board],
    parse: fn(&str) -> Vec<ScanItem>,
}

const SOURCES: &[SourceDef] = &[
    SourceDef {
        id: "jjwxc",
        label: "晋江文学城",
        hosts: &["jjwxc.net"],
        gbk: true,
        boards: &[
            Board {
                key: "7",
                label: "全站积分榜",
                url: "https://www.jjwxc.net/topten.php?orderstr=7&t=0",
            },
            Board {
                key: "2",
                label: "VIP 强推榜",
                url: "https://www.jjwxc.net/topten.php?orderstr=2&t=0",
            },
        ],
        parse: parse_jjwxc,
    },
    SourceDef {
        id: "fanqie",
        label: "番茄小说",
        hosts: &["fanqienovel.com"],
        gbk: false,
        boards: &[
            Board {
                key: "all",
                label: "热门总榜",
                url: "https://fanqienovel.com/rank",
            },
            Board {
                key: "dushi",
                label: "都市日常",
                url: "https://fanqienovel.com/rank/1_2_261",
            },
            Board {
                key: "xianxia",
                label: "东方仙侠",
                url: "https://fanqienovel.com/rank/1_2_1140",
            },
            Board {
                key: "qihuan",
                label: "西方奇幻",
                url: "https://fanqienovel.com/rank/1_2_1141",
            },
            Board {
                key: "kehuan",
                label: "科幻末世",
                url: "https://fanqienovel.com/rank/1_2_8",
            },
        ],
        parse: parse_fanqie,
    },
    SourceDef {
        id: "qimao",
        label: "七猫中文网",
        hosts: &["qimao.com"],
        gbk: false,
        // ⚠ 七猫的 istio 网关把 `x-envoy-upstream-service-time` 与
        //   `content-security-policy` 拼在同一行响应头里（实测 2026-12），
        //   严格解析 HTTP 的客户端（reqwest/hyper）会直接拒绝整条响应。
        //   这里保留书源配置，让抓取失败时给出可读提示，而不是把书源藏起来。
        boards: &[
            Board {
                key: "boy-hot",
                label: "男生·大热榜",
                url: "https://www.qimao.com/paihang/boy/hot/date/",
            },
            Board {
                key: "girl-hot",
                label: "女生·大热榜",
                url: "https://www.qimao.com/paihang/girl/hot/date/",
            },
            Board {
                key: "boy-new",
                label: "新书榜",
                url: "https://www.qimao.com/paihang/boy/new/date/",
            },
            Board {
                key: "boy-over",
                label: "完结榜",
                url: "https://www.qimao.com/paihang/boy/over/date/",
            },
        ],
        parse: parse_qimao,
    },
    SourceDef {
        id: "qidian",
        label: "起点中文网",
        hosts: &["qidian.com"],
        gbk: false,
        boards: &[
            // 桌面站 www.qidian.com 对非浏览器 UA 一律返回 JS 探针页（probe.js，正文为空）；
            // 移动站 m.qidian.com 是服务端渲染，同一份榜单数据可直接解析。
            Board {
                key: "yuepiao",
                label: "月票榜",
                url: "https://m.qidian.com/rank/yuepiao/",
            },
            Board {
                key: "hotsales",
                label: "畅销榜",
                url: "https://m.qidian.com/rank/hotsales/",
            },
            Board {
                key: "newfans",
                label: "新书榜",
                url: "https://m.qidian.com/rank/newfans/",
            },
        ],
        parse: parse_qidian,
    },
];

// ============================================================
// 缓存
// ============================================================

#[derive(Clone)]
struct CacheEntry {
    fetched_at: i64,
    items: Vec<ScanItem>,
}

static CACHE: OnceLock<Mutex<HashMap<String, CacheEntry>>> = OnceLock::new();

fn cache() -> MutexGuard<'static, HashMap<String, CacheEntry>> {
    CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

// ============================================================
// 路由
// ============================================================

async fn sources(State(state): State<AiApiState>) -> AppResult<Json<Value>> {
    let _user_id = local_user_id(&state).await?;
    let data: Vec<Value> = SOURCES
        .iter()
        .map(|source| {
            json!({
                "id": source.id,
                "label": source.label,
                "boards": source.boards.iter().map(|board| json!({
                    "key": board.key,
                    "label": board.label,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(Json(json!({ "data": { "sources": data } })))
}

#[derive(Debug, Deserialize)]
struct RankingsQuery {
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    board: Option<String>,
    #[serde(default)]
    refresh: Option<String>,
}

async fn rankings(
    State(state): State<AiApiState>,
    Query(query): Query<RankingsQuery>,
) -> AppResult<Json<Value>> {
    let _user_id = local_user_id(&state).await?;
    let source_id = query.source.as_deref().unwrap_or(SOURCES[0].id);
    let source = SOURCES
        .iter()
        .find(|source| source.id == source_id)
        .ok_or_else(|| AppError::bad_request(format!("未知书源 {source_id}")))?;
    let board_key = query
        .board
        .as_deref()
        .unwrap_or(source.boards[0].key);
    let board = source
        .boards
        .iter()
        .find(|board| board.key == board_key)
        .ok_or_else(|| AppError::bad_request(format!("未知榜单 {board_key}")))?;
    let refresh = query.refresh.as_deref() == Some("1");
    let cache_key = format!("{}:{}", source.id, board.key);
    let now = novel_db::now_sec();

    if !refresh {
        if let Some(cached) = cache().get(&cache_key).cloned() {
            if now - cached.fetched_at < CACHE_TTL_SECS && !cached.items.is_empty() {
                return Ok(Json(json!({
                    "data": {
                        "source": source.id,
                        "board": board.key,
                        "boardLabel": board.label,
                        "cached": true,
                        "fetchedAt": cached.fetched_at * 1000,
                        "items": cached.items,
                    }
                })));
            }
        }
    }

    match fetch_board(source, board).await {
        Ok(items) if !items.is_empty() => {
            cache().insert(
                cache_key,
                CacheEntry {
                    fetched_at: now,
                    items: items.clone(),
                },
            );
            Ok(Json(json!({
                "data": {
                    "source": source.id,
                    "board": board.key,
                    "boardLabel": board.label,
                    "cached": false,
                    "fetchedAt": now * 1000,
                    "items": items,
                }
            })))
        }
        Ok(_) => stale_or_error(&cache_key, source, board, "榜单解析结果为空（页面结构可能已变化）"),
        Err(message) => stale_or_error(&cache_key, source, board, &message),
    }
}

fn stale_or_error(
    cache_key: &str,
    source: &SourceDef,
    board: &Board,
    message: &str,
) -> AppResult<Json<Value>> {
    if let Some(cached) = cache().get(cache_key).cloned() {
        if !cached.items.is_empty() {
            return Ok(Json(json!({
                "data": {
                    "source": source.id,
                    "board": board.key,
                    "boardLabel": board.label,
                    "cached": true,
                    "stale": true,
                    "fetchedAt": cached.fetched_at * 1000,
                    "items": cached.items,
                    "warning": format!("抓取失败，返回缓存: {message}"),
                }
            })));
        }
    }
    Err(AppError::Unavailable(format!("榜单抓取失败: {message}")))
}

// ============================================================
// 抓取
// ============================================================

fn assert_public_url(url: &str, allowed_hosts: &[&str]) -> Result<(), String> {
    let parsed = reqwest::Url::parse(url).map_err(|_| "榜单 URL 非法".to_string())?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err("榜单 URL 仅允许 http/https".to_string());
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| "榜单 URL 缺少 host".to_string())?
        .to_ascii_lowercase();
    let bad = host == "localhost"
        || host == "::1"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || host.starts_with("127.")
        || host.starts_with("10.")
        || host.starts_with("192.168.")
        || host.starts_with("169.254.")
        || host.starts_with("0.")
        || host == "0.0.0.0"
        || host.starts_with('[')
        || is_private_172(&host);
    if bad {
        return Err("榜单 URL 指向保留/私有地址，已拦截".to_string());
    }
    if !allowed_hosts
        .iter()
        .any(|allowed| host == *allowed || host.ends_with(&format!(".{allowed}")))
    {
        return Err("榜单 URL 不在来源白名单内".to_string());
    }
    Ok(())
}

fn is_private_172(host: &str) -> bool {
    let Some(rest) = host.strip_prefix("172.") else {
        return false;
    };
    let Some(second) = rest.split('.').next() else {
        return false;
    };
    matches!(second.parse::<u8>(), Ok(16..=31))
}

async fn fetch_board(source: &SourceDef, board: &Board) -> Result<Vec<ScanItem>, String> {
    assert_public_url(board.url, source.hosts)?;
    let client = reqwest::Client::builder()
        .timeout(FETCH_TIMEOUT)
        .user_agent(USER_AGENT)
        .build()
        .map_err(|err| err.to_string())?;
    let response = client
        .get(board.url)
        .header("Accept-Language", "zh-CN,zh;q=0.9")
        .send()
        .await
        .map_err(|err| {
            // reqwest 对畸形响应头是**严格拒绝**的；七猫的 istio 网关会把
            // `x-envoy-upstream-service-time` 与 `content-security-policy` 拼在一行
            // （实测 2026-12），原始报错「invalid HTTP header parsed」对用户毫无意义。
            let message = err.to_string();
            if message.contains("invalid HTTP header") {
                format!(
                    "站点返回了不合法的响应头（上游网关缺陷），无法解析 {} 的页面",
                    board.url
                )
            } else {
                format!("网络请求失败: {message}")
            }
        })?;
    if !response.status().is_success() {
        return Err(format!("站点返回 HTTP {}", response.status().as_u16()));
    }
    let bytes = response.bytes().await.map_err(|err| err.to_string())?;
    let html = if source.gbk {
        let (text, _, _) = encoding_rs::GBK.decode(&bytes);
        text.into_owned()
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let mut items = (source.parse)(&html);
    items.truncate(MAX_ITEMS);
    Ok(items)
}

// ============================================================
// 解析工具
// ============================================================

fn decode_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        rest = &rest[index..];
        let Some(semi) = rest.find(';') else {
            out.push_str(rest);
            return out;
        };
        let entity = &rest[1..semi];
        let decoded = match entity {
            "quot" => Some('"'),
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "nbsp" => Some(' '),
            "#39" => Some('\''),
            _ => {
                if let Some(hex) = entity.strip_prefix("#x").or_else(|| entity.strip_prefix("#X")) {
                    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
                } else if let Some(dec) = entity.strip_prefix('#') {
                    dec.parse::<u32>().ok().and_then(char::from_u32)
                } else {
                    None
                }
            }
        };
        match decoded {
            Some(ch) => {
                out.push(ch);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn strip_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        if in_tag {
            if ch == '>' {
                in_tag = false;
            }
        } else if ch == '<' {
            in_tag = true;
        } else {
            out.push(ch);
        }
    }
    decode_entities(out.trim())
}

/// 番茄榜单页的书名 / 作者 / 文案带防爬字体混淆（Unicode 私用区），
/// 这里按字体映射还原；未命中的私用区字符会被丢弃，避免前端显示豆腐块。
fn decode_fanqie_text(input: &str) -> String {
    decrypt_fanqie_text(input).trim().to_string()
}

/// 取 `needle` 之后第一个 `"` 之前的片段。
fn until_quote(input: &str) -> (&str, &str) {
    match input.find('"') {
        Some(index) => (&input[..index], &input[index + 1..]),
        None => (input, ""),
    }
}

/// 从 `{book_id:"..."` 风格片段里取 `key:"value"`（支持 `\"` 转义）。
fn pick_nuxt_field(body: &str, key: &str) -> String {
    let needle = format!("{key}:\"");
    let Some(start) = body.find(&needle) else {
        return String::new();
    };
    let mut rest = &body[start + needle.len()..];
    let mut value = String::new();
    loop {
        let Some(index) = rest.find('"') else {
            value.push_str(rest);
            break;
        };
        value.push_str(&rest[..index]);
        if rest[index..].starts_with("\\\"") {
            value.push('"');
            rest = &rest[index + 2..];
            continue;
        }
        break;
    }
    decode_nuxt_string(&value)
}

fn decode_nuxt_string(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('/') => out.push('/'),
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                if let Some(decoded) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    out.push(decoded);
                }
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

// ============================================================
// 解析器
// ============================================================

/// 晋江 topten：每行一个 `<tr>`，书籍锚点 `onebook.php?novelid=…`。
fn parse_jjwxc(html: &str) -> Vec<ScanItem> {
    let mut items = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for row in split_around(html, "<tr", "</tr>") {
        let Some(book_pos) = row.find("onebook.php?novelid=") else {
            continue;
        };
        let rest = &row[book_pos + "onebook.php?novelid=".len()..];
        let (novel_id, after_id) = take_while(rest, |ch| ch.is_ascii_digit());
        if novel_id.is_empty() || !seen.insert(novel_id.to_string()) {
            continue;
        }
        // 标题：优先锚点 title 属性，其次锚点正文。
        let title = extract_attr(after_id, "title")
            .map(|raw| strip_tags(&raw))
            .filter(|value| !value.is_empty())
            .or_else(|| {
                let anchor_start = after_id.find('>')?;
                let anchor_end = after_id[anchor_start..].find("</a>")?;
                Some(strip_tags(&after_id[anchor_start + 1..anchor_start + anchor_end]))
            })
            .unwrap_or_default();
        if title.is_empty() {
            continue;
        }
        let intro = extract_attr(after_id, "rel")
            .map(|raw| {
                decode_entities(&raw)
                    .replace("<br>", "\n")
                    .replace("<br/>", "\n")
                    .replace("<br />", "\n")
            })
            .map(|raw| strip_tags(&raw))
            .unwrap_or_default();
        let author = find_after(row, "oneauthor.php?authorid=")
            .and_then(|tail| tail.find('>').map(|index| &tail[index + 1..]))
            .and_then(|tail| tail.find("</a>").map(|index| strip_tags(&tail[..index])))
            .unwrap_or_default();
        items.push(ScanItem {
            rank: items.len() + 1,
            title,
            author,
            novel_id: novel_id.to_string(),
            intro,
            category: String::new(),
            status: None,
            meta: None,
            url: format!("https://www.jjwxc.net/onebook.php?novelid={novel_id}"),
        });
        if items.len() >= MAX_ITEMS {
            break;
        }
    }
    items
}

/// 番茄 `/rank`：`book-item-text` 块（标题 / 作者 / 简介）。
fn parse_fanqie(html: &str) -> Vec<ScanItem> {
    let mut items = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for part in html.split("book-item-text").skip(1) {
        let text_part = head_chars(part, 2500);
        // 真实结构：<div class="title"><a href="/page/{id}">书名</a></div>
        //           <div class="author"><a ...><span>作者</span></a></div>
        //           <div class="desc abstract ...">文案</div>
        let Some(title_anchor) = find_between(text_part, "class=\"title\"", "</a>") else {
            continue;
        };
        let Some(close) = title_anchor.rfind('>') else {
            continue;
        };
        let title = decode_fanqie_text(&strip_tags(&title_anchor[close + 1..]));
        if title.is_empty() {
            continue;
        }
        let novel_id = find_between(text_part, "/page/", "\"")
            .map(|raw| {
                raw.trim_matches(|ch: char| !ch.is_ascii_alphanumeric())
                    .to_string()
            })
            .unwrap_or_default();
        let key = if novel_id.is_empty() {
            title.clone()
        } else {
            novel_id.clone()
        };
        if !seen.insert(key) {
            continue;
        }
        let author = find_between(text_part, "class=\"author\"", "</div>")
            .and_then(|raw| find_between(raw, "<span", "</span>"))
            .map(|raw| strip_tags(raw.split('>').nth(1).unwrap_or(raw)))
            .map(|raw| decode_fanqie_text(&raw))
            .unwrap_or_default();
        let intro = find_between(text_part, "class=\"desc abstract", "</div>")
            .map(|raw| strip_tags(raw.split('>').nth(1).unwrap_or(raw)))
            .unwrap_or_default();
        items.push(ScanItem {
            rank: items.len() + 1,
            title,
            author,
            novel_id: novel_id.clone(),
            intro: decode_fanqie_text(&intro),
            category: String::new(),
            status: None,
            meta: None,
            url: if novel_id.is_empty() {
                "https://fanqienovel.com/rank".to_string()
            } else {
                format!("https://fanqienovel.com/page/{novel_id}")
            },
        });
        if items.len() >= MAX_ITEMS {
            break;
        }
    }
    items
}

/// 七猫 `/paihang`：Nuxt SSR 载荷 `{book_id:"…",title:"…"}`。
fn parse_qimao(html: &str) -> Vec<ScanItem> {
    let mut items = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for segment in html.split("{book_id:\"").skip(1) {
        let body = head_chars(segment, 4000);
        let (novel_id, _) = until_quote(body);
        if novel_id.is_empty() || !seen.insert(novel_id.to_string()) {
            continue;
        }
        let title = pick_nuxt_field(body, "title");
        if title.is_empty() {
            continue;
        }
        let book_url = pick_nuxt_field(body, "book_url");
        items.push(ScanItem {
            rank: items.len() + 1,
            title,
            author: pick_nuxt_field(body, "author"),
            novel_id: novel_id.to_string(),
            intro: pick_nuxt_field(body, "intro"),
            category: pick_nuxt_field(body, "category2_name"),
            status: None,
            meta: Some(pick_nuxt_field(body, "words_num")).filter(|value| !value.is_empty()),
            url: if book_url.is_empty() {
                format!("https://www.qimao.com/shuku/{novel_id}/")
            } else {
                book_url
            },
        });
        if items.len() >= MAX_ITEMS {
            break;
        }
    }
    items
}

/// 起点移动站榜单（`m.qidian.com/rank/*`，服务端渲染）。
///
/// 卡片结构（实测 2026-12）：
///   `<a href="//m.qidian.com/book/{id}/" title="{书名}最新章节在线阅读" class="_bookItem_…">`
///     `… <h2 class="_title_…">{书名}</h2>`
///     `… <div class="_bookTitleR_…">{4.53万月票}</div>`
///     `… <p class="_bookDesc_…">{文案}</p>`
///
/// 移动站**不展示作者**，所以 `author` 留空 —— 不猜、不从别处拼。
fn parse_qidian(html: &str) -> Vec<ScanItem> {
    let mut items = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for part in html.split("//m.qidian.com/book/").skip(1) {
        let (novel_id, rest) = take_while(part, |ch| ch.is_ascii_digit());
        if novel_id.is_empty() || !seen.insert(novel_id.to_string()) {
            continue;
        }
        // 单条卡片到下一个卡片锚点为止，避免跨条目取到别人的文案。
        let card = head_chars(rest, 4000);

        // 书名：优先 h2 正文，其次锚点 title 属性（去掉「最新章节在线阅读」后缀）。
        let title = find_between(card, "<h2", "</h2>")
            .and_then(|h2| h2.find('>').map(|index| strip_tags(&h2[index + 1..])))
            .filter(|value| !value.is_empty())
            .or_else(|| {
                extract_attr(card, "title").map(|raw| {
                    strip_tags(
                        raw.trim_end_matches("最新章节在线阅读")
                            .trim_end_matches("在线阅读"),
                    )
                })
            })
            .unwrap_or_default();
        if title.is_empty() {
            continue;
        }

        // 热度：`_bookTitleR_` 里的「4.53万月票」。
        let meta = find_between(card, "_bookTitleR_", "</div>")
            .map(|raw| {
                let close = raw.find('>').map(|index| index + 1).unwrap_or(0);
                strip_tags(&raw[close..])
            })
            .filter(|value| !value.is_empty());

        // 文案：`_bookDesc_` 段落。
        let intro = find_between(card, "_bookDesc_", "</p>")
            .map(|raw| {
                let close = raw.find('>').map(|index| index + 1).unwrap_or(0);
                strip_tags(&raw[close..])
            })
            .unwrap_or_default();

        items.push(ScanItem {
            rank: items.len() + 1,
            title,
            author: String::new(),
            novel_id: novel_id.to_string(),
            intro,
            category: String::new(),
            status: None,
            meta,
            url: format!("https://m.qidian.com/book/{novel_id}/"),
        });
        if items.len() >= MAX_ITEMS {
            break;
        }
    }
    items
}

// ============================================================
// 小工具
// ============================================================

/// 取前 N 个**字符**（不是字节）：榜单页是中文，按字节截断会切在字符中间 panic。
fn head_chars(input: &str, max_chars: usize) -> &str {
    match input.char_indices().nth(max_chars) {
        Some((index, _)) => &input[..index],
        None => input,
    }
}

fn take_while(input: &str, keep: impl Fn(char) -> bool) -> (&str, &str) {
    let end = input
        .char_indices()
        .find(|(_, ch)| !keep(*ch))
        .map(|(index, _)| index)
        .unwrap_or(input.len());
    (&input[..end], &input[end..])
}

/// 在 `<open …> … </close>` 之间取内容（含 open 标签之后的部分）。
fn find_between<'a>(input: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = input.find(open)? + open.len();
    let rest = &input[start..];
    let end = rest.find(close)?;
    Some(&rest[..end])
}

/// 取属性值：`attr="…"`（允许单双引号）。
fn extract_attr(input: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=");
    let start = input.find(&needle)? + needle.len();
    let rest = &input[start..];
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let body = &rest[quote.len_utf8()..];
    let end = body.find(quote)?;
    Some(body[..end].to_string())
}

fn find_after<'a>(input: &'a str, needle: &str) -> Option<&'a str> {
    input.find(needle).map(|index| &input[index + needle.len()..])
}

fn split_around<'a>(input: &'a str, open: &str, close: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut rest = input;
    while let Some(start) = rest.find(open) {
        let body = &rest[start..];
        let end = body.find(close).map(|index| index + close.len()).unwrap_or(body.len());
        out.push(&body[..end]);
        rest = &body[end..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_url_guard_blocks_private_and_foreign_hosts() {
        assert!(assert_public_url("https://www.jjwxc.net/topten.php", &["jjwxc.net"]).is_ok());
        assert!(assert_public_url("http://127.0.0.1/x", &["jjwxc.net"]).is_err());
        assert!(assert_public_url("http://172.20.0.1/x", &["jjwxc.net"]).is_err());
        assert!(assert_public_url("https://evil.example/x", &["jjwxc.net"]).is_err());
    }

    #[test]
    fn jjwxc_parser_extracts_book_rows() {
        let html = r#"<table><tr>
            <td>1</td>
            <td><a href="oneauthor.php?authorid=9">某作者</a></td>
            <td><a href="onebook.php?novelid=123456" title="测试书" rel="文案一<br>文案二">测试书</a></td>
        </tr></table>"#;
        let items = parse_jjwxc(html);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "测试书");
        assert_eq!(items[0].novel_id, "123456");
        assert_eq!(items[0].author, "某作者");
        assert!(items[0].intro.contains("文案一"));
        assert_eq!(items[0].url, "https://www.jjwxc.net/onebook.php?novelid=123456");
    }

    #[test]
    fn fanqie_parser_decrypts_pua_title_and_author() {
        // 实测 2026-12 榜单卡片：书名 / 作者 / 文案被私用区字体混淆。
        let html = "<div class=\"book-item-text\">\
            <div class=\"title\"><a href=\"/page/7682836637625093182\">探\u{e44f}郎，\u{e547}\u{e41e}\u{e48d}\u{e3fc}\u{e489}！</a></div>\
            <div class=\"author\"><a href=\"/author-page/1\"><span>\u{e521}\u{e52a}\u{e41e}\u{e48d}侠</span></a></div>\
            <div class=\"desc abstract\">江南\u{e521}\u{e52a}</div>\
            </div>";
        let items = parse_fanqie(html);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "探花郎，她是女儿身！");
        assert_eq!(items[0].author, "我不是女侠");
        assert_eq!(items[0].intro, "江南我不");
    }

    #[test]
    fn qimao_parser_reads_nuxt_fields() {
        let html = r#"window.__NUXT__={data:[{book_id:"88",title:"七猫书",author:"作者乙",intro:"简介",category2_name:"都市",words_num:"12万字"}]}"#;
        let items = parse_qimao(html);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "七猫书");
        assert_eq!(items[0].meta.as_deref(), Some("12万字"));
    }

    #[test]
    fn qidian_parser_extracts_mobile_cards() {
        let html = r#"<a href="//m.qidian.com/book/1045678/" title="起点书最新章节在线阅读" class="_bookItem_x"><div class="_bookItemRight_x"><div class="_topTitle_x"><div class="_ranking_x">1</div><h2 class="_title_x">起点书</h2><div><div class="_bookTitleR_x">4.53万月票</div></div></div><p class="_bookDesc_x">简介丙</p></div></a>"#;
        let items = parse_qidian(html);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "起点书");
        assert_eq!(items[0].meta.as_deref(), Some("4.53万月票"));
        assert_eq!(items[0].intro, "简介丙");
        assert_eq!(items[0].url, "https://m.qidian.com/book/1045678/");
    }

    #[test]
    fn entities_decode() {
        assert_eq!(decode_entities("a&amp;b&#39;c&#x4E2D;"), "a&b'c中");
    }
}
