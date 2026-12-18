//! Provider 配置。
//!
//! 对应 TS：
//!   - `apps/server/src/ai/providers/provider-factory.ts`（环境变量 + baseUrl 规范化）
//!   - `apps/server/src/ai/user-config-loader.ts`（`user_settings.ai_provider_config` JSON）
//!
//! 设计要点：
//!   1. 只面向 **OpenAI 兼容接口**，所以 OpenAI / DeepSeek / Ollama / Magpie / 自定义
//!      只有默认地址与鉴权头不同，请求路径统一是 `{base_url}/chat/completions`。
//!   2. `AiConfig::from_env()` 保留，行为与原骨架一致；新增
//!      [`AiConfig::from_user_settings`] 把数据库里存的 JSON 覆盖到环境变量默认值之上。
//!   3. `baseUrl` 规范化规则与 TS 版一致：只有裸域名（路径为空或 `/`）才补 `/v1`，
//!      `/v1`、`/api`、`/openai`、`/relay/v1` 等路径原样保留。

use std::env;

use serde::{Deserialize, Serialize};

/// AI 服务商类型。
///
/// TS 版只有 `openai | ollama | custom`；DeepSeek 走的是 OpenAI 兼容通道。
/// Rust 版显式加一个 `Deepseek`，仅为 env/JSON 里能识别并给出默认地址，
/// 请求格式与其他 OpenAI 兼容服务完全相同。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    #[default]
    Openai,
    Deepseek,
    Ollama,
    /// 本机 Magpie 模型网关（默认 http://127.0.0.1:3425/v1，无需 API Key）。
    Magpie,
    Custom,
}

impl ProviderKind {
    /// 宽松解析：大小写不敏感，未知值回落到 OpenAI（与 TS 的 default 分支一致）。
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "deepseek" => ProviderKind::Deepseek,
            "ollama" => ProviderKind::Ollama,
            "magpie" => ProviderKind::Magpie,
            "custom" => ProviderKind::Custom,
            _ => ProviderKind::Openai,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ProviderKind::Openai => "openai",
            ProviderKind::Deepseek => "deepseek",
            ProviderKind::Ollama => "ollama",
            ProviderKind::Magpie => "magpie",
            ProviderKind::Custom => "custom",
        }
    }

    /// Ollama / Magpie 不需要（也不校验）API Key。
    pub fn requires_api_key(self) -> bool {
        !matches!(self, ProviderKind::Ollama | ProviderKind::Magpie)
    }
}

/// 统一 AI 配置。
///
/// 采样参数全部是 `Option`：`None` 表示**不发送该字段**，由服务商默认值兜底。
/// 这是 TS 版刻意保持的行为（见 `provider-factory.ts` 注释），避免给死值改变既有输出。
#[derive(Debug, Clone)]
pub struct AiConfig {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub provider: ProviderKind,
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub frequency_penalty: Option<f64>,
    pub presence_penalty: Option<f64>,
    pub max_tokens: Option<u32>,
}

impl AiConfig {
    /// 从环境变量构造（保留旧 API）。
    ///
    /// `AI_PROVIDER` 决定默认地址/模型前缀：
    ///   - openai   → `OPENAI_*`
    ///   - deepseek → `DEEPSEEK_*`
    ///   - ollama   → `OLLAMA_*`（API Key 固定为 `ollama`）
    ///   - custom   → `CUSTOM_AI_*`，缺省回落到 `OPENAI_*`
    pub fn from_env() -> Self {
        let provider = env::var("AI_PROVIDER")
            .ok()
            .map(|value| ProviderKind::parse(&value))
            .unwrap_or_default();
        let (base_url, api_key, model) = env_defaults(provider);

        let mut config = Self {
            base_url: normalize_base_url(&base_url),
            api_key,
            model,
            provider,
            temperature: env_f64(&["AI_TEMPERATURE"]),
            top_p: env_f64(&["AI_TOP_P"]),
            frequency_penalty: env_f64(&["AI_FREQUENCY_PENALTY"]),
            presence_penalty: env_f64(&["AI_PRESENCE_PENALTY"]),
            max_tokens: env_u32(&["AI_MAX_TOKENS"]),
        };
        // 显式 temperature 环境变量优于其它来源；未设置则保持 None。
        if let Some(value) = env_f64(&["TEMPERATURE"]) {
            config.temperature = Some(value);
        }
        config
    }

    /// 从 `user_settings.ai_provider_config` JSON 构造。
    ///
    /// 语义与 `user-config-loader.ts` 一致：JSON 里有值就覆盖，
    /// 没有值就回落到**对应 provider 的环境变量默认值**。
    /// 支持字段：`baseUrl` / `apiKey` / `model` / `provider` /
    /// `temperature` / `topP` / `frequencyPenalty` / `presencePenalty`。
    pub fn from_user_settings(value: &serde_json::Value) -> Self {
        let provider = value
            .get("provider")
            .and_then(serde_json::Value::as_str)
            .map(ProviderKind::parse)
            .unwrap_or_else(|| {
                env::var("AI_PROVIDER")
                    .ok()
                    .map(|value| ProviderKind::parse(&value))
                    .unwrap_or_default()
            });
        let (default_base_url, default_api_key, default_model) = env_defaults(provider);

        let mut config = Self {
            base_url: default_base_url,
            api_key: default_api_key,
            model: default_model,
            provider,
            temperature: None,
            top_p: None,
            frequency_penalty: None,
            presence_penalty: None,
            max_tokens: None,
        };

        if let Some(value) = json_str(value, "baseUrl") {
            config.base_url = value;
        }
        if let Some(value) = json_str(value, "apiKey") {
            config.api_key = value;
        }
        if let Some(value) = json_str(value, "model") {
            config.model = value;
        }
        // 生成参数：number = 设置；null / 缺失 = 不发送（JSON 里 null 表示恢复默认）。
        config.temperature = json_f64(value, "temperature");
        config.top_p = json_f64(value, "topP");
        config.frequency_penalty = json_f64(value, "frequencyPenalty");
        config.presence_penalty = json_f64(value, "presencePenalty");
        config.max_tokens = json_u32(value, "maxTokens");

        config.base_url = normalize_base_url(&config.base_url);
        config
    }

    /// 数据库配置优先、环境变量兜底。`None` 等价于 `from_env()`。
    pub fn from_user_settings_or_env(value: Option<&serde_json::Value>) -> Self {
        match value {
            Some(value) => Self::from_user_settings(value),
            None => Self::from_env(),
        }
    }

    /// 以当前配置为底，叠加一份用户配置（可用于运行中热更新）。
    pub fn merged_with_user_settings(&self, value: &serde_json::Value) -> Self {
        let mut merged = self.clone();
        if let Some(provider) = value.get("provider").and_then(serde_json::Value::as_str) {
            merged.provider = ProviderKind::parse(provider);
        }
        if let Some(value) = json_str(value, "baseUrl") {
            merged.base_url = normalize_base_url(&value);
        }
        if let Some(value) = json_str(value, "apiKey") {
            merged.api_key = value;
        }
        if let Some(value) = json_str(value, "model") {
            merged.model = value;
        }
        if let Some(value) = json_f64(value, "temperature") {
            merged.temperature = Some(value);
        }
        if let Some(value) = json_f64(value, "topP") {
            merged.top_p = Some(value);
        }
        if let Some(value) = json_f64(value, "frequencyPenalty") {
            merged.frequency_penalty = Some(value);
        }
        if let Some(value) = json_f64(value, "presencePenalty") {
            merged.presence_penalty = Some(value);
        }
        if let Some(value) = json_u32(value, "maxTokens") {
            merged.max_tokens = Some(value);
        }
        merged
    }

    /// `{base_url}/chat/completions`。
    pub fn chat_completions_url(&self) -> String {
        format!("{}/chat/completions", self.base_url.trim_end_matches('/'))
    }

    /// `{base_url}/models`。
    pub fn models_url(&self) -> String {
        format!("{}/models", self.base_url.trim_end_matches('/'))
    }

    /// 是否需要附带 `Authorization: Bearer ...`。
    ///
    /// Magpie 默认不鉴权；只有用户显式填了 Key 时才附带（兼容带 token 的网关部署）。
    pub fn uses_bearer_auth(&self) -> bool {
        match self.provider {
            ProviderKind::Magpie => !self.api_key.trim().is_empty(),
            _ => self.provider.requires_api_key(),
        }
    }

    /// 是否已经配置了可用的 Key（Ollama 视为已配置）。
    pub fn has_api_key(&self) -> bool {
        !self.uses_bearer_auth() || !self.api_key.trim().is_empty()
    }

    /// 脱敏后的 Key，仅用于日志/接口展示（只露后 4 位）。
    pub fn masked_api_key(&self) -> String {
        let key = self.api_key.trim();
        if key.is_empty() {
            return String::new();
        }
        let tail: String = key
            .chars()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        format!("***{tail}")
    }
}

/// 各 provider 的环境变量默认值。
fn env_defaults(provider: ProviderKind) -> (String, String, String) {
    match provider {
        ProviderKind::Openai => (
            env_or("OPENAI_BASE_URL", "https://api.openai.com/v1"),
            env_or("OPENAI_API_KEY", ""),
            env_or("OPENAI_MODEL", "gpt-4-turbo"),
        ),
        ProviderKind::Deepseek => (
            env_or("DEEPSEEK_BASE_URL", "https://api.deepseek.com/v1"),
            env_or("DEEPSEEK_API_KEY", ""),
            env_or("DEEPSEEK_MODEL", "deepseek-chat"),
        ),
        ProviderKind::Ollama => (
            env_or("OLLAMA_BASE_URL", "http://localhost:11434/v1"),
            "ollama".to_string(),
            env_or("OLLAMA_MODEL", "qwen2.5:7b"),
        ),
        ProviderKind::Magpie => (
            env_or("MAGPIE_BASE_URL", "http://127.0.0.1:3425/v1"),
            env_or("MAGPIE_API_KEY", ""),
            env_or("MAGPIE_MODEL", ""),
        ),
        ProviderKind::Custom => (
            env::var("CUSTOM_AI_BASE_URL")
                .ok()
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| env_or("OPENAI_BASE_URL", "https://api.openai.com/v1")),
            env::var("CUSTOM_AI_API_KEY")
                .ok()
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| env_or("OPENAI_API_KEY", "")),
            env::var("CUSTOM_AI_MODEL")
                .ok()
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| env_or("OPENAI_MODEL", "gpt-4-turbo")),
        ),
    }
}

fn env_or(key: &str, default: &str) -> String {
    env::var(key)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| default.to_string())
}

fn env_f64(keys: &[&str]) -> Option<f64> {
    for key in keys {
        if let Ok(raw) = env::var(key) {
            if let Ok(value) = raw.trim().parse::<f64>() {
                return Some(value);
            }
        }
    }
    None
}

fn env_u32(keys: &[&str]) -> Option<u32> {
    for key in keys {
        if let Ok(raw) = env::var(key) {
            if let Ok(value) = raw.trim().parse::<u32>() {
                return Some(value);
            }
        }
    }
    None
}

fn json_str(value: &serde_json::Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
}

fn json_f64(value: &serde_json::Value, key: &str) -> Option<f64> {
    value.get(key).and_then(serde_json::Value::as_f64)
}

fn json_u32(value: &serde_json::Value, key: &str) -> Option<u32> {
    value
        .get(key)
        .and_then(serde_json::Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
}

/// 规范化 OpenAI 兼容 API 的 baseUrl。
///
/// 规则（与 `provider-factory.ts::normalizeBaseUrlV1` 对齐）：
///   - `https://api.openai.com`        → 补 `/v1`
///   - `http://localhost:11434`        → 补 `/v1`
///   - `https://api.deepseek.com/v1`   → 保留
///   - `http://localhost:11434/api`    → 保留
///   - `https://x.com/relay/v1`        → 保留（尊重用户输入，绝不二次补 `/v1`）
pub fn normalize_base_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }

    // 取 scheme://host 之后的路径部分。
    let path = match trimmed.find("://") {
        Some(index) => {
            let rest = &trimmed[index + 3..];
            match rest.find('/') {
                Some(slash) => &rest[slash..],
                None => "",
            }
        }
        None => match trimmed.find('/') {
            Some(slash) => &trimmed[slash..],
            None => "",
        },
    };

    // 只有裸域名（无路径或仅 `/`）才补 `/v1`；其它路径一律原样保留。
    if path.is_empty() || path == "/" {
        format!("{trimmed}/v1")
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_bare_hosts() {
        assert_eq!(normalize_base_url("https://api.openai.com"), "https://api.openai.com/v1");
        assert_eq!(normalize_base_url("http://localhost:11434/"), "http://localhost:11434/v1");
    }

    #[test]
    fn keeps_versioned_paths() {
        assert_eq!(
            normalize_base_url("https://api.deepseek.com/v1/"),
            "https://api.deepseek.com/v1"
        );
        assert_eq!(
            normalize_base_url("https://x.com/relay/v1"),
            "https://x.com/relay/v1"
        );
        assert_eq!(
            normalize_base_url("http://localhost:11434/api"),
            "http://localhost:11434/api"
        );
    }

    #[test]
    fn magpie_provider_defaults_and_parse() {
        assert_eq!(ProviderKind::parse("magpie"), ProviderKind::Magpie);
        assert_eq!(ProviderKind::parse("Magpie"), ProviderKind::Magpie);
        assert_eq!(ProviderKind::Magpie.as_str(), "magpie");
        assert!(!ProviderKind::Magpie.requires_api_key());

        let json = serde_json::json!({ "provider": "magpie" });
        let config = AiConfig::from_user_settings(&json);
        assert_eq!(config.provider, ProviderKind::Magpie);
        assert_eq!(config.base_url, "http://127.0.0.1:3425/v1");
        assert!(config.has_api_key());
        assert!(!config.uses_bearer_auth());

        let with_key = serde_json::json!({ "provider": "magpie", "apiKey": "magpie" });
        let config = AiConfig::from_user_settings(&with_key);
        assert!(config.uses_bearer_auth());
    }

    #[test]
    fn parses_user_settings_overrides() {
        let json = serde_json::json!({
            "provider": "ollama",
            "baseUrl": "http://localhost:11434",
            "model": "qwen2.5:14b",
            "temperature": 0.2,
            "topP": 0.9
        });
        let config = AiConfig::from_user_settings(&json);
        assert_eq!(config.provider, ProviderKind::Ollama);
        assert_eq!(config.base_url, "http://localhost:11434/v1");
        assert_eq!(config.model, "qwen2.5:14b");
        assert_eq!(config.temperature, Some(0.2));
        assert_eq!(config.top_p, Some(0.9));
    }
}
