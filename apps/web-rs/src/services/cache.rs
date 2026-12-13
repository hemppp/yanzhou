//! GET 响应缓存：把「跳转后等接口」变成「跳转即渲染」。
//!
//! 为什么需要
//! ----------
//! WASM 前端没有路由分包（整个应用就是一个 wasm 文件），所以页面切换本身
//! 是零成本的。真正让用户看到「加载中」的，是每次进入页面都重新发一遍
//! `GET /api/projects`、`GET /api/chapters/...`。这些请求在本地单机后端上
//! 也要 20–40 ms，串行起来（书架是 1 + N 个请求）就肉眼可见了。
//!
//! 策略
//! ----
//! - **按路径缓存响应体原文**，命中时直接反序列化，不碰网络；
//! - **TTL 30 秒**：本地单机、单用户，数据只会被本应用改动；TTL 只是兜底
//!   （比如 AI sidecar 在后台写了数据），正常路径靠下面的主动失效；
//! - **任何写请求（POST/PUT/DELETE）清空整个缓存**：改动过的数据下一读必刷新，
//!   宁可多拉一次，也不显示过期内容；
//! - **预取**（`prefetch`）：在用户「有意图但还没点击」时（悬停书卡、停在
//!   落地页空闲时）先把数据拉进缓存，点击时就是同步命中。
//!
//! 不做 LRU：单机应用一次会话里涉及的路径有限，几十条字符串不值得。

use std::cell::RefCell;
use std::collections::HashMap;

thread_local! {
    /// 路径 → (响应体 JSON 原文, 写入时刻毫秒)。
    static CACHE: RefCell<HashMap<String, (String, f64)>> = RefCell::new(HashMap::new());
}

/// 缓存有效期。够覆盖「在书架挑书 → 进书 → 回书架」的往返，又不至于
/// 让后台改动长期不可见。
const TTL_MS: f64 = 30_000.0;

fn now_ms() -> f64 {
    js_sys::Date::now()
}

/// 读一条仍在有效期内的响应体。
pub fn get(path: &str) -> Option<String> {
    CACHE.with(|cache| {
        let cache = cache.borrow();
        let (body, stored_at) = cache.get(path)?;
        if now_ms() - stored_at <= TTL_MS {
            Some(body.clone())
        } else {
            None
        }
    })
}

/// 写入一条响应体。
pub fn put(path: &str, body: &str) {
    CACHE.with(|cache| {
        cache
            .borrow_mut()
            .insert(path.to_string(), (body.to_string(), now_ms()));
    });
}

/// 清空全部缓存。任何写请求之后调用。
pub fn invalidate_all() {
    CACHE.with(|cache| cache.borrow_mut().clear());
}

/// 后台预取：把 `path` 的响应填进缓存，忽略错误与并发重复。
///
/// 缓存键与 `api_get` 的 `cache_key` 保持同一口径：默认只用路径，
/// 只有 `/plugins/autowrite/*` 这类靠请求头选数据的接口才带项目前缀。
pub fn prefetch(project_id: Option<&str>, path: &str) {
    let key = if path.starts_with("/plugins/autowrite") {
        match project_id {
            Some(pid) => format!("{pid}:{path}"),
            None => path.to_string(),
        }
    } else {
        path.to_string()
    };
    if get(&key).is_some() {
        return;
    }
    let url = format!("/api{path}");
    let project_id = project_id.map(str::to_string);
    wasm_bindgen_futures::spawn_local(async move {
        let mut builder = gloo_net::http::Request::get(&url).header("Accept", "application/json");
        if let Some(pid) = project_id.as_deref() {
            builder = builder.header("X-Project-Id", pid);
        }
        let Ok(request) = builder.build() else {
            return;
        };
        let Ok(response) = request.send().await else {
            return;
        };
        if !response.ok() {
            return;
        }
        let Ok(text) = response.text().await else {
            return;
        };
        // 只缓存成功响应；错误体（4xx/5xx）不缓存，避免把瞬时故障固化 30 秒。
        put(&key, &text);
    });
}

/// 缓存条目数（调试/自检用）。
pub fn len() -> usize {
    CACHE.with(|cache| cache.borrow().len())
}

/// 预取设置页会用到、但**不是首屏**的几条数据。
///
/// 设置页首屏是「通用」（纯本地项），不拉接口；切到 AI / 插件分区时
/// 才会发请求，于是每次切分区都能看到一下 Spinner。这两条都很轻，提前拉。
pub fn prefetch_settings() {
    for path in ["/ai/config", "/plugin-manager"] {
        prefetch(None, path);
    }
}

/// 预取整个书架：项目列表 + 每本书的章节数。
///
/// 章节数是书架上的 N+1 请求（`/chapters/projects/:id/count`），只预取列表
/// 的话，进书架仍会为每本书各发一次。这里在列表到手后接着把它们也拉完，
/// 书架首屏就完全没有网络等待。
///
/// 只在落地页 / 书架挂载这类「即将展示列表」的时机调用。
pub fn prefetch_bookshelf() {
    if get("/projects").is_some() {
        return;
    }
    wasm_bindgen_futures::spawn_local(async {
        let Ok(request) = gloo_net::http::Request::get("/api/projects")
            .header("Accept", "application/json")
            .build()
        else {
            return;
        };
        let Ok(response) = request.send().await else {
            return;
        };
        if !response.ok() {
            return;
        }
        let Ok(text) = response.text().await else {
            return;
        };
        put("/projects", &text);

        // 从列表里读出项目 id，逐个预取章节数（并发）。
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            return;
        };
        let ids: Vec<String> = value
            .get("data")
            .and_then(|data| data.as_array())
            .map(|list| {
                list.iter()
                    .filter_map(|item| item.get("id").and_then(|id| id.as_str()))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        for id in ids {
            prefetch(None, &format!("/chapters/projects/{id}/count"));
        }
    });
}
