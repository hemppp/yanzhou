//! AI 配置 / 模型列表端点。
//!
//! 对应 TS `modules/ai.ts` 中的：
//!   - `GET  /api/ai/config`
//!   - `POST /api/ai/config`
//!   - `POST /api/ai/config/test`
//!   - `GET  /api/ai/models`
//!
//! 有效配置语义对齐 `ai/user-config-loader.ts`：用户库里的 `ai_provider_config`
//! 优先，缺省字段回落到 `OPENAI_*` 环境变量；采样参数只在用户配置里显式给出时
//! 才生效（`null` = 不发送）。

use std::env;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use novel_ai::{normalize_base_url, AiClient, AiConfig, ChatMessage, ChatOptions, ProviderKind};
use novel_core::{AppError, AppResult};
use serde_json::{json, Map, Value};
use sqlx::SqlitePool;

use crate::ssrf;
use crate::{js_string, local_user_id, now_secs, AiApiState};

pub(crate) fn router() -> Router<AiApiState> {
    Router::new()
        .route("/api/ai/config", get(get_config).post(update_config))
        .route("/api/ai/config/test", post(test_config))
        .route("/api/ai/models", get(list_models))
}

// ============================================================
// 读取 / 解析用户配置
// ============================================================

/// 读取 `user_settings.ai_provider_config`。
///
/// 返回 `(行是否存在, 配置对象)`：行存在但列为 NULL 时配置为 `None`，
/// 与 TS `rows.length > 0 && rows[0]?.aiProviderConfig` 的判定一致。
pub(crate) async fn read_user_config(
    pool: &SqlitePool,
    user_id: &str,
) -> Result<(bool, Option<Value>), String> {
    let raw: Option<Option<String>> = sqlx::query_scalar(
        "SELECT ai_provider_config FROM user_settings WHERE user_id = ?",
    )
    .bind(user_id)
    .fetch_optional(pool)
    .await
    .map_err(|err| format!("数据库错误: {err}"))?;

    match raw {
        None => Ok((false, None)),
        Some(None) => Ok((true, None)),
        Some(Some(text)) => {
            let value: Value =
                serde_json::from_str(&text).map_err(|err| format!("AI 配置 JSON 解析失败: {err}"))?;
            if value.is_null() {
                Ok((true, None))
            } else {
                Ok((true, Some(value)))
            }
        }
    }
}

fn env_non_empty(key: &str) -> Option<String> {
    env::var(key).ok().filter(|value| !value.is_empty())
}

/// 按「用户配置 > 环境变量」解析有效配置。
///
/// 对应 TS `ensureUserConfigLoader` 注册的 loader：
/// `baseUrl/apiKey/model` 缺省时回落到 `OPENAI_*`，provider 缺省 `openai`。
pub(crate) fn effective_config(config: Option<&Value>) -> AiConfig {
    let empty = Map::new();
    let obj = config.and_then(Value::as_object).unwrap_or(&empty);

    let provider = obj
        .get("provider")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(ProviderKind::parse)
        .unwrap_or_default();

    // Magpie 是本地网关：默认指向本机 127.0.0.1:3425/v1，模型由用户在列表里挑
    // （不回落到 OPENAI_* / gpt-4-turbo，否则会把 OpenAI 模型名发给 Magpie）。
    let (default_base_url, default_api_key, default_model) = match provider {
        ProviderKind::Magpie => (
            env_non_empty("MAGPIE_BASE_URL")
                .unwrap_or_else(|| "http://127.0.0.1:3425/v1".to_string()),
            env_non_empty("MAGPIE_API_KEY").unwrap_or_default(),
            env_non_empty("MAGPIE_MODEL").unwrap_or_default(),
        ),
        _ => (
            env_non_empty("OPENAI_BASE_URL")
                .unwrap_or_else(|| "https://api.openai.com/v1".to_string()),
            env_non_empty("OPENAI_API_KEY").unwrap_or_default(),
            env_non_empty("OPENAI_MODEL").unwrap_or_else(|| "gpt-4-turbo".to_string()),
        ),
    };

    let base_url = obj
        .get("baseUrl")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
        .unwrap_or(default_base_url);

    let api_key = obj
        .get("apiKey")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
        .unwrap_or(default_api_key);

    let model = obj
        .get("model")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
        .unwrap_or(default_model);

    AiConfig {
        base_url: normalize_base_url(&base_url),
        api_key,
        model,
        provider,
        temperature: obj.get("temperature").and_then(Value::as_f64),
        top_p: obj.get("topP").and_then(Value::as_f64),
        frequency_penalty: obj.get("frequencyPenalty").and_then(Value::as_f64),
        presence_penalty: obj.get("presencePenalty").and_then(Value::as_f64),
        max_tokens: None,
    }
}

pub(crate) async fn prepare_config(state: &AiApiState, user_id: &str) -> Result<AiConfig, String> {
    let (_exists, config) = read_user_config(state.db.main_pool(), user_id).await?;
    Ok(effective_config(config.as_ref()))
}

// ============================================================
// 对外 DTO
// ============================================================

const SAMPLING_KEYS: &[&str] = &["temperature", "topP", "frequencyPenalty", "presencePenalty"];

fn mask_api_key(api_key: &str) -> String {
    if api_key.is_empty() {
        return String::new();
    }
    let tail: String = api_key
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("***{tail}")
}

fn json_or_empty(value: Option<&Value>) -> Value {
    match value {
        None | Some(Value::Null) => Value::String(String::new()),
        Some(value) => value.clone(),
    }
}

fn sampling_from_map(obj: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for key in SAMPLING_KEYS {
        if let Some(value) = obj.get(*key) {
            if value.as_f64().is_some() {
                out.insert((*key).to_string(), value.clone());
            }
        }
    }
    out
}

fn public_config(
    base_url: &Value,
    model: &Value,
    provider: &Value,
    api_key: &str,
    source: &str,
    sampling: &Map<String, Value>,
) -> Value {
    let mut data = Map::new();
    data.insert("baseUrl".to_string(), base_url.clone());
    data.insert("model".to_string(), model.clone());
    data.insert("provider".to_string(), provider.clone());
    data.insert(
        "apiKeyConfigured".to_string(),
        Value::Bool(!api_key.is_empty()),
    );
    data.insert(
        "apiKeyHint".to_string(),
        Value::String(mask_api_key(api_key)),
    );
    data.insert("_source".to_string(), Value::String(source.to_string()));
    for (key, value) in sampling {
        data.insert(key.clone(), value.clone());
    }
    json!({ "success": true, "data": Value::Object(data) })
}

// ============================================================
// GET /api/ai/config
// ============================================================

async fn get_config(State(state): State<AiApiState>) -> AppResult<Json<Value>> {
    let user_id = local_user_id(&state).await?;
    let (_exists, config) = read_user_config(state.db.main_pool(), &user_id)
        .await
        .map_err(|_| AppError::internal("获取 AI 配置失败"))?;

    if let Some(config) = config {
        let empty = Map::new();
        let obj = config.as_object().unwrap_or(&empty);
        let base_url = json_or_empty(obj.get("baseUrl"));
        let model = json_or_empty(obj.get("model"));
        let provider = obj
            .get("provider")
            .filter(|value| !value.is_null())
            .cloned()
            .unwrap_or_else(|| json!("openai"));
        let api_key = obj.get("apiKey").and_then(Value::as_str).unwrap_or("");
        let sampling = sampling_from_map(obj);
        return Ok(Json(public_config(
            &base_url, &model, &provider, api_key, "user_db", &sampling,
        )));
    }

    // 无用户配置：服务端环境变量默认值（loader 语义，无采样参数）。
    let effective = effective_config(None);
    let empty = Map::new();
    Ok(Json(public_config(
        &Value::String(effective.base_url.clone()),
        &Value::String(effective.model.clone()),
        &Value::String(effective.provider.as_str().to_string()),
        &effective.api_key,
        "server_env",
        &empty,
    )))
}

// ============================================================
// POST /api/ai/config
// ============================================================

enum Sampling {
    Missing,
    Clear,
    Value(f64),
}

fn opt_string(obj: &Map<String, Value>, key: &str) -> AppResult<Option<String>> {
    match obj.get(key) {
        None => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(AppError::bad_request(format!("{key} 必须是字符串"))),
    }
}

fn opt_provider(obj: &Map<String, Value>) -> AppResult<Option<String>> {
    match obj.get("provider") {
        None => Ok(None),
        Some(Value::String(value))
            if matches!(value.as_str(), "openai" | "ollama" | "magpie" | "custom") =>
        {
            Ok(Some(value.clone()))
        }
        Some(_) => Err(AppError::bad_request(
            "provider 必须是 openai、ollama、magpie 或 custom",
        )),
    }
}

fn opt_bool(obj: &Map<String, Value>, key: &str) -> AppResult<bool> {
    match obj.get(key) {
        None => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(AppError::bad_request(format!("{key} 必须是布尔值"))),
    }
}

fn sampling_field(
    obj: &Map<String, Value>,
    key: &str,
    min: f64,
    max: f64,
    message: &str,
) -> AppResult<Sampling> {
    match obj.get(key) {
        None => Ok(Sampling::Missing),
        Some(Value::Null) => Ok(Sampling::Clear),
        Some(value) => match value.as_f64() {
            Some(number) if number >= min && number <= max => Ok(Sampling::Value(number)),
            _ => Err(AppError::bad_request(message)),
        },
    }
}

fn apply_sampling(merged: &mut Map<String, Value>, key: &str, value: &Sampling) {
    match value {
        Sampling::Missing => {}
        Sampling::Clear => {
            merged.remove(key);
        }
        Sampling::Value(number) => {
            merged.insert(key.to_string(), json!(number));
        }
    }
}

async fn update_config(
    State(state): State<AiApiState>,
    body: Bytes,
) -> AppResult<Json<Value>> {
    let user_id = local_user_id(&state).await?;

    let value: Value = serde_json::from_slice(&body)
        .map_err(|_| AppError::bad_request("请求体必须是合法的 JSON"))?;
    let obj = value
        .as_object()
        .ok_or_else(|| AppError::bad_request("请求体必须是 JSON 对象"))?;

    let base_url = opt_string(obj, "baseUrl")?;
    let api_key = opt_string(obj, "apiKey")?;
    let model = opt_string(obj, "model")?;
    let provider = opt_provider(obj)?;
    let temperature = sampling_field(
        obj,
        "temperature",
        0.0,
        2.0,
        "temperature 必须是 0 到 2 之间的数字（或 null 表示清除）",
    )?;
    let top_p = sampling_field(
        obj,
        "topP",
        0.0,
        1.0,
        "topP 必须是 0 到 1 之间的数字（或 null 表示清除）",
    )?;
    let frequency_penalty = sampling_field(
        obj,
        "frequencyPenalty",
        -2.0,
        2.0,
        "frequencyPenalty 必须是 -2 到 2 之间的数字（或 null 表示清除）",
    )?;
    let presence_penalty = sampling_field(
        obj,
        "presencePenalty",
        -2.0,
        2.0,
        "presencePenalty 必须是 -2 到 2 之间的数字（或 null 表示清除）",
    )?;
    let clear_api_key = opt_bool(obj, "clearApiKey")?;

    // 保存前深度 SSRF 校验（同步规则 + DNS 解析）。
    if let Some(url) = &base_url {
        if !url.is_empty() {
            ssrf::assert_safe_outbound_url_deep(url)
                .await
                .map_err(|message| AppError::validation(message))?;
        }
    }

    let pool = state.db.main_pool();
    let (exists, existing) = read_user_config(pool, &user_id)
        .await
        .map_err(|_| AppError::internal("保存 AI 配置失败"))?;

    let mut merged: Map<String, Value> = existing
        .as_ref()
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    if let Some(value) = &base_url {
        merged.insert("baseUrl".to_string(), json!(value));
    }
    if let Some(value) = &model {
        merged.insert("model".to_string(), json!(value));
    }
    if let Some(value) = &provider {
        merged.insert("provider".to_string(), json!(value));
    }
    apply_sampling(&mut merged, "temperature", &temperature);
    apply_sampling(&mut merged, "topP", &top_p);
    apply_sampling(&mut merged, "frequencyPenalty", &frequency_penalty);
    apply_sampling(&mut merged, "presencePenalty", &presence_penalty);

    if clear_api_key {
        merged.remove("apiKey");
    } else if let Some(value) = api_key.as_deref() {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            merged.insert("apiKey".to_string(), json!(trimmed));
        }
    }

    let text = serde_json::to_string(&Value::Object(merged.clone()))
        .unwrap_or_else(|_| "{}".to_string());
    let now = now_secs();

    if exists {
        sqlx::query("UPDATE user_settings SET ai_provider_config = ?, updated_at = ? WHERE user_id = ?")
            .bind(&text)
            .bind(now)
            .bind(&user_id)
            .execute(pool)
            .await
            .map_err(|_| AppError::internal("保存 AI 配置失败"))?;
    } else {
        sqlx::query(
            "INSERT INTO user_settings (user_id, ai_provider_config, ai_features, created_at, updated_at) \
             VALUES (?, ?, '{}', ?, ?)",
        )
        .bind(&user_id)
        .bind(&text)
        .bind(now)
        .bind(now)
        .execute(pool)
        .await
        .map_err(|_| AppError::internal("保存 AI 配置失败"))?;
    }

    let base_url = merged
        .get("baseUrl")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let model = merged
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let provider = merged
        .get("provider")
        .and_then(Value::as_str)
        .unwrap_or("openai")
        .to_string();
    let api_key = merged
        .get("apiKey")
        .and_then(Value::as_str)
        .unwrap_or("");
    let sampling = sampling_from_map(&merged);

    Ok(Json(public_config(
        &json!(base_url),
        &json!(model),
        &json!(provider),
        api_key,
        "user_db",
        &sampling,
    )))
}

// ============================================================
// POST /api/ai/config/test
// ============================================================

async fn test_config(State(state): State<AiApiState>) -> AppResult<Json<Value>> {
    let user_id = local_user_id(&state).await?;

    let config = match prepare_config(&state, &user_id).await {
        Ok(config) => config,
        Err(message) => {
            return Ok(Json(json!({
                "success": false,
                "data": { "connected": false, "error": message }
            })))
        }
    };

    if let Err(message) = ssrf::assert_safe_outbound_url(&config.base_url) {
        return Ok(Json(json!({
            "success": false,
            "data": { "connected": false, "error": message }
        })));
    }

    if config.model.trim().is_empty() {
        return Ok(Json(json!({
            "success": false,
            "data": {
                "connected": false,
                "error": "尚未配置模型：请先在 AI 设置里选择或填写模型（Magpie 可点「拉取列表」挑一个）"
            }
        })));
    }

    let base_url = config.base_url.clone();
    let client = AiClient::new(config);
    let options = ChatOptions {
        temperature: Some(0.1),
        max_tokens: Some(256),
        ..ChatOptions::default()
    };

    let start = Instant::now();
    match client
        .complete_chat(vec![ChatMessage::user("Hi")], options)
        .await
    {
        Ok(response) => {
            let latency_ms = start.elapsed().as_millis() as i64;
            let snippet: String = response
                .content
                .unwrap_or_default()
                .chars()
                .take(100)
                .collect();
            Ok(Json(json!({
                "success": true,
                "data": {
                    "connected": true,
                    "latencyMs": latency_ms,
                    "response": snippet,
                }
            })))
        }
        Err(error) => {
            let message = diagnose_text(&error.to_string(), &base_url);
            Ok(Json(json!({
                "success": false,
                "data": { "connected": false, "error": message }
            })))
        }
    }
}

// ============================================================
// GET /api/ai/models
// ============================================================

async fn list_models(State(state): State<AiApiState>) -> AppResult<Json<Value>> {
    let user_id = local_user_id(&state).await?;

    let config = match prepare_config(&state, &user_id).await {
        Ok(config) => config,
        Err(message) => return Ok(Json(json!({ "ok": false, "error": message }))),
    };

    if let Err(message) = ssrf::assert_safe_outbound_url(&config.base_url) {
        return Ok(Json(json!({ "ok": false, "error": message })));
    }

    let models_url = config.models_url();
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            return Ok(Json(json!({
                "ok": false,
                "error": format!("网络请求失败：{error}")
            })))
        }
    };

    let mut request = client.get(&models_url);
    if config.uses_bearer_auth() {
        request = request.bearer_auth(&config.api_key);
    }

    match request.send().await {
        Ok(response) => {
            let status = response.status();
            let text = response.text().await.unwrap_or_default();
            if !status.is_success() {
                let detail = if text.is_empty() {
                    String::new()
                } else {
                    format!(": {}", text.chars().take(200).collect::<String>())
                };
                let hint = match status.as_u16() {
                    401 | 403 => "（API Key 无效或无权访问该端点，请检查密钥是否正确）",
                    404 => "（路径不存在：中转站可能不支持 /models 端点，或 baseUrl 缺少 /v1 路径前缀）",
                    405 => "（方法不允许：该端点可能不开放 GET /models，请改用手动输入模型名）",
                    _ => "",
                };
                let error = format!(
                    "AI API 错误 {}{}{}（请求地址：{}）",
                    status.as_u16(),
                    detail,
                    hint,
                    models_url
                );
                return Ok(Json(json!({
                    "ok": false,
                    "status": status.as_u16(),
                    "error": error,
                })));
            }

            match parse_models(&text) {
                Ok(models) => Ok(Json(json!({ "ok": true, "models": models }))),
                Err(error) => Ok(Json(json!({ "ok": false, "error": error }))),
            }
        }
        Err(error) => Ok(Json(json!({
            "ok": false,
            "error": diagnose_fetch_error(&error, &config.base_url)
        }))),
    }
}

/// 兼容 OpenAI `{data:[...]}` / 中转站 `{models:[...]}` / 纯数组 / Ollama `{models:[{name}]}`。
fn parse_models(text: &str) -> Result<Vec<Value>, String> {
    let raw: Value =
        serde_json::from_str(text).map_err(|err| format!("AI /models 解析失败: {err}"))?;
    let items: Vec<Value> = match &raw {
        Value::Array(items) => items.clone(),
        Value::Object(obj) => obj
            .get("data")
            .and_then(Value::as_array)
            .or_else(|| obj.get("models").and_then(Value::as_array))
            .cloned()
            .unwrap_or_default(),
        _ => Vec::new(),
    };

    let mut models = Vec::new();
    for item in items {
        let id = model_item_id(&item);
        if !id.is_empty() {
            // Magpie / 部分网关会返回 display_name（如 "DeepSeek V4.1 Flash"），
            // 展示名优先用它；没有就与 id 相同。
            let display = item
                .get("display_name")
                .or_else(|| item.get("displayName"))
                .map(js_string)
                .unwrap_or_default();
            let name = if display.is_empty() { id.clone() } else { display };
            models.push(json!({ "id": id, "name": name }));
        }
    }
    Ok(models)
}

fn model_item_id(item: &Value) -> String {
    let Some(obj) = item.as_object() else {
        return String::new();
    };
    let id = obj.get("id").map(js_string).unwrap_or_default();
    if !id.is_empty() {
        return id;
    }
    obj.get("name").map(js_string).unwrap_or_default()
}

// ============================================================
// 网络错误诊断（对应 TS `diagnoseFetchError` 的可读提示）
// ============================================================

fn diagnose_fetch_error(error: &reqwest::Error, base_url: &str) -> String {
    if error.is_timeout() {
        return "请求超时：AI 服务在 15 秒内未响应，可能服务过载或网络不通".to_string();
    }
    let mut detail = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        let text = cause.to_string();
        if !text.is_empty() {
            detail.push_str(": ");
            detail.push_str(&text);
        }
        source = cause.source();
    }
    diagnose_text(&detail, base_url)
}

fn diagnose_text(detail: &str, base_url: &str) -> String {
    let lower = detail.to_ascii_lowercase();
    let host = reqwest::Url::parse(base_url)
        .ok()
        .and_then(|url| {
            url.host_str()
                .map(|host| host.trim_start_matches('[').trim_end_matches(']').to_string())
        })
        .unwrap_or_default();

    if lower.contains("timed out") || lower.contains("timeout") {
        return "请求超时：AI 服务在 15 秒内未响应，可能服务过载或网络不通".to_string();
    }
    if lower.contains("dns")
        || lower.contains("failed to lookup")
        || lower.contains("name or service not known")
        || lower.contains("getaddrinfo")
        || lower.contains("enotfound")
        || lower.contains("no such host")
        || lower.contains("11001")
        || lower.contains("不知道这样的主机")
    {
        return if host.is_empty() {
            "无法解析域名：请检查 API 地址拼写是否正确".to_string()
        } else {
            format!("无法解析域名「{host}」：请检查 API 地址拼写是否正确")
        };
    }
    // Windows 本地化后的错误（reqlocalized OS error 10061 / “积极拒绝”）也归入连接被拒绝。
    if lower.contains("connection refused")
        || lower.contains("econnrefused")
        || lower.contains("10061")
        || lower.contains("积极拒绝")
        || lower.contains("actively refused")
    {
        return "连接被拒绝：目标服务未启动或端口未监听（如 Ollama 未运行，请确认服务已启动）"
            .to_string();
    }
    if lower.contains("connection reset") || lower.contains("econnreset") {
        return "连接被重置：目标服务强制断开了连接（可能被防火墙拦截，请检查网络或代理设置）"
            .to_string();
    }
    if lower.contains("certificate") || lower.contains("tls") || lower.contains("ssl") {
        return format!("SSL 证书错误：目标服务 HTTPS 证书无效或已过期（{detail}）");
    }
    if lower.contains("error sending request") || lower.contains("error connecting") {
        return format!("网络请求失败：{detail}（请检查 API 地址、网络连接、防火墙设置）");
    }
    detail.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opt_provider_accepts_magpie() {
        let mut obj = Map::new();
        obj.insert("provider".to_string(), json!("magpie"));
        assert_eq!(opt_provider(&obj).unwrap().as_deref(), Some("magpie"));

        obj.insert("provider".to_string(), json!("unknown"));
        assert!(opt_provider(&obj).is_err());
    }

    #[test]
    fn parses_magpie_models_with_display_name() {
        let raw = r#"{"data":[
            {"id":"custom/DeepSeek-V4.1-Flash","display_name":"DeepSeek V4.1 Flash","owned_by":"custom"},
            {"id":"custom/glm-5.3"}
        ]}"#;
        let models = parse_models(raw).unwrap();
        assert_eq!(models[0]["id"], "custom/DeepSeek-V4.1-Flash");
        assert_eq!(models[0]["name"], "DeepSeek V4.1 Flash");
        assert_eq!(models[1]["id"], "custom/glm-5.3");
        assert_eq!(models[1]["name"], "custom/glm-5.3");
    }

    #[test]
    fn effective_config_magpie_uses_local_defaults() {
        let config = effective_config(Some(&json!({
            "provider": "magpie",
            "baseUrl": "http://127.0.0.1:3425",
            "model": "custom/DeepSeek-V4.1-Flash"
        })));
        assert_eq!(config.provider, ProviderKind::Magpie);
        assert_eq!(config.base_url, "http://127.0.0.1:3425/v1");
        assert_eq!(config.model, "custom/DeepSeek-V4.1-Flash");
        assert!(config.has_api_key());
        assert!(!config.uses_bearer_auth());

        let empty = effective_config(Some(&json!({ "provider": "magpie" })));
        assert_eq!(empty.provider, ProviderKind::Magpie);
        assert_eq!(empty.base_url, "http://127.0.0.1:3425/v1");
        assert!(empty.has_api_key());
    }
}
