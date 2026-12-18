//! 设置 → AI 设置。
//!
//! 数据源与 React 版 `AIConfigPanel.tsx` 一致：
//! - `GET  /api/ai/config`       当前用户配置（Key 只回脱敏提示）
//! - `POST /api/ai/config`       保存配置
//! - `POST /api/ai/config/test`  用**已保存**配置试连一次
//!
//! 采样参数三态与后端一致：数字 = 设置，`null` = 显式清除，缺省 = 不改。

use leptos::prelude::*;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use wasm_bindgen_futures::spawn_local;

use crate::components::{ErrorBanner, Spinner};
use crate::services::{api_get, api_post, ApiError};

// ============================================================
// 合同
// ============================================================

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiConfigDto {
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub api_key_configured: bool,
    #[serde(default)]
    pub api_key_hint: String,
    #[serde(default, rename = "_source")]
    pub source: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub temperature: Option<f64>,
    #[serde(default)]
    pub top_p: Option<f64>,
    #[serde(default)]
    pub frequency_penalty: Option<f64>,
    #[serde(default)]
    pub presence_penalty: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiTestResult {
    #[serde(default)]
    pub connected: bool,
    #[serde(default)]
    pub latency_ms: Option<i64>,
    #[serde(default)]
    pub response: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

/// 读取当前 AI 配置（对话面板预检「是否配了 Key」用）。
pub async fn fetch_config() -> Result<AiConfigDto, ApiError> {
    get_ai_config().await
}

/// 模型列表项（`GET /api/ai/models` → `{ ok, models: [{ id, name }] }`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct AiModelItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
}

impl AiModelItem {
    /// 下拉里展示的文字：展示名与 id 不同时并排显示，便于对照。
    fn label(&self) -> String {
        let name = self.name.trim();
        if name.is_empty() || name == self.id {
            self.id.clone()
        } else {
            format!("{name}（{}）", self.id)
        }
    }
}

#[derive(Debug, Deserialize)]
struct ModelsResponse {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    models: Vec<AiModelItem>,
    #[serde(default)]
    error: Option<String>,
}

/// 拉取可用模型列表（基于**已保存**配置；响应体没有 `{data}` 包装，故不走 api_get）。
async fn fetch_models() -> Result<Vec<AiModelItem>, String> {
    let response = gloo_net::http::Request::get("/api/ai/models")
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|error| format!("拉取失败：{error}"))?;
    if !response.ok() {
        return Err(format!("拉取失败（HTTP {}）", response.status()));
    }
    let body: ModelsResponse = response
        .json()
        .await
        .map_err(|error| format!("拉取失败：响应解析失败（{error}）"))?;
    if body.ok {
        Ok(body.models)
    } else {
        Err(body.error.unwrap_or_else(|| "拉取失败".to_string()))
    }
}

fn provider_needs_key(provider: &str) -> bool {
    !matches!(provider, "ollama" | "magpie")
}

async fn get_ai_config() -> Result<AiConfigDto, ApiError> {
    api_get("/ai/config").await
}

async fn save_ai_config(patch: &Value) -> Result<AiConfigDto, ApiError> {
    api_post("/ai/config", patch).await
}

async fn test_ai_connection() -> Result<AiTestResult, ApiError> {
    api_post("/ai/config/test", &json!({})).await
}

// ============================================================
// 展示元数据
// ============================================================

#[derive(Clone, Copy)]
struct ProviderPreset {
    key: &'static str,
    label: &'static str,
    placeholder: &'static str,
    hint: &'static str,
}

const PROVIDERS: &[ProviderPreset] = &[
    ProviderPreset {
        key: "openai",
        label: "OpenAI",
        placeholder: "https://api.openai.com/v1",
        hint: "官方 API，或任何兼容 /v1 的中转站",
    },
    ProviderPreset {
        key: "ollama",
        label: "Ollama（本地）",
        placeholder: "http://localhost:11434/v1",
        hint: "本地模型，通常不需要 API Key",
    },
    ProviderPreset {
        key: "magpie",
        label: "Magpie（本地网关）",
        placeholder: "http://127.0.0.1:3425/v1",
        hint: "本机 Magpie 模型网关（默认 127.0.0.1:3425/v1），无需 API Key；保存后点「拉取列表」从 Magpie 已接入的模型里挑一个",
    },
    ProviderPreset {
        key: "custom",
        label: "自定义",
        placeholder: "https://your-endpoint.example.com/v1",
        hint: "任意 OpenAI 兼容端点（含局域网地址）",
    },
];

fn preset_for(key: &str) -> &'static ProviderPreset {
    PROVIDERS
        .iter()
        .find(|preset| preset.key == key)
        .unwrap_or(&PROVIDERS[0])
}

struct SamplingSpec {
    key: &'static str,
    label: &'static str,
    hint: &'static str,
    min: f64,
    max: f64,
    step: f64,
}

const SAMPLING_SPEC: &[SamplingSpec] = &[
    SamplingSpec {
        key: "temperature",
        label: "temperature",
        hint: "随机性，越高越发散",
        min: 0.0,
        max: 2.0,
        step: 0.05,
    },
    SamplingSpec {
        key: "topP",
        label: "top_p",
        hint: "核采样，与温度二选一调",
        min: 0.0,
        max: 1.0,
        step: 0.05,
    },
    SamplingSpec {
        key: "frequencyPenalty",
        label: "频率惩罚",
        hint: "压制复读用词",
        min: -2.0,
        max: 2.0,
        step: 0.1,
    },
    SamplingSpec {
        key: "presencePenalty",
        label: "存在惩罚",
        hint: "鼓励引入新内容",
        min: -2.0,
        max: 2.0,
        step: 0.1,
    },
];

const MUTED: &str = "hsl(var(--muted-foreground))";
const INPUT_CLASS: &str = "nm-input-sm w-full px-3 py-2 text-sm";
const BTN_PRIMARY: &str =
    "nm-btn-mist-primary inline-flex items-center gap-1.5 rounded-md px-4 py-1.5 text-sm font-medium disabled:opacity-40";
const BTN_SOFT: &str =
    "nm-btn-mist-soft inline-flex items-center gap-1.5 rounded-md px-4 py-1.5 text-sm font-medium disabled:opacity-40";
const BTN_TINY: &str = "nm-btn-mist-soft rounded-md px-3 py-1 text-xs disabled:opacity-40";

// ============================================================
// 表单信号
// ============================================================

#[derive(Clone, Copy)]
struct AiFormSignals {
    provider: RwSignal<String>,
    base_url: RwSignal<String>,
    model: RwSignal<String>,
    api_key: RwSignal<String>,
    clear_api_key: RwSignal<bool>,
    temperature: RwSignal<String>,
    top_p: RwSignal<String>,
    frequency_penalty: RwSignal<String>,
    presence_penalty: RwSignal<String>,
}

impl AiFormSignals {
    fn apply(&self, cfg: &AiConfigDto) {
        self.provider.set(normalize_provider(&cfg.provider));
        self.base_url.set(cfg.base_url.clone());
        self.model.set(cfg.model.clone());
        self.api_key.set(String::new());
        self.clear_api_key.set(false);
        self.temperature.set(opt_num(cfg.temperature));
        self.top_p.set(opt_num(cfg.top_p));
        self.frequency_penalty.set(opt_num(cfg.frequency_penalty));
        self.presence_penalty.set(opt_num(cfg.presence_penalty));
    }

    fn sampling_signal(&self, key: &str) -> RwSignal<String> {
        match key {
            "temperature" => self.temperature,
            "topP" => self.top_p,
            "frequencyPenalty" => self.frequency_penalty,
            "presencePenalty" => self.presence_penalty,
            _ => self.temperature,
        }
    }
}

fn normalize_provider(provider: &str) -> String {
    if provider.is_empty() {
        "openai".to_string()
    } else {
        provider.to_string()
    }
}

fn opt_num(value: Option<f64>) -> String {
    value.map(|number| format!("{number}")).unwrap_or_default()
}

fn baseline_sampling(cfg: &AiConfigDto, key: &str) -> Option<f64> {
    match key {
        "temperature" => cfg.temperature,
        "topP" => cfg.top_p,
        "frequencyPenalty" => cfg.frequency_penalty,
        "presencePenalty" => cfg.presence_penalty,
        _ => None,
    }
}

fn is_dirty(form: &AiFormSignals, baseline: Option<&AiConfigDto>) -> bool {
    let Some(cfg) = baseline else {
        return true;
    };
    if form.provider.get() != normalize_provider(&cfg.provider) {
        return true;
    }
    if form.base_url.get().trim() != cfg.base_url.trim() {
        return true;
    }
    if form.model.get().trim() != cfg.model.trim() {
        return true;
    }
    if !form.api_key.get().trim().is_empty() || form.clear_api_key.get() {
        return true;
    }
    SAMPLING_SPEC.iter().any(|spec| {
        let form_value = form.sampling_signal(spec.key).get();
        let baseline_value = opt_num(baseline_sampling(cfg, spec.key));
        form_value.trim() != baseline_value.trim()
    })
}

/// 表单 → 请求体。三态语义收口在该函数：
/// - baseUrl / model / provider 始终提交
/// - apiKey 仅在非空且未勾选清除时提交；clearApiKey 互斥
/// - 采样参数：非空 → number；空且服务端原本有值 → null；否则省略
fn collect_patch(
    form: &AiFormSignals,
    baseline: Option<&AiConfigDto>,
) -> Result<Value, Vec<String>> {
    let mut errors = Vec::new();
    let mut map = Map::new();

    map.insert("provider".to_string(), json!(form.provider.get()));

    let base_url = form.base_url.get();
    let base_url = base_url.trim();
    if !base_url.is_empty()
        && !(base_url.starts_with("http://") || base_url.starts_with("https://"))
    {
        errors.push("服务地址需以 http:// 或 https:// 开头".to_string());
    }
    map.insert("baseUrl".to_string(), json!(base_url));
    map.insert("model".to_string(), json!(form.model.get().trim()));

    if form.clear_api_key.get() {
        map.insert("clearApiKey".to_string(), json!(true));
    } else {
        let api_key = form.api_key.get();
        let api_key = api_key.trim();
        if !api_key.is_empty() {
            map.insert("apiKey".to_string(), json!(api_key));
        }
    }

    for spec in SAMPLING_SPEC {
        let raw = form.sampling_signal(spec.key).get();
        let text = raw.trim();
        if text.is_empty() {
            if baseline.and_then(|cfg| baseline_sampling(cfg, spec.key)).is_some() {
                map.insert(spec.key.to_string(), Value::Null);
            }
            continue;
        }
        match text.parse::<f64>() {
            Ok(value) if value >= spec.min && value <= spec.max => {
                map.insert(spec.key.to_string(), json!(value));
            }
            Ok(_) => errors.push(format!(
                "{} 超出范围（{} ~ {}）",
                spec.label, spec.min, spec.max
            )),
            Err(_) => errors.push(format!("{} 需要填数字", spec.label)),
        }
    }

    if errors.is_empty() {
        Ok(Value::Object(map))
    } else {
        Err(errors)
    }
}

fn describe_config_source(cfg: &AiConfigDto) -> Option<String> {
    match cfg.source.as_str() {
        "user_db" | "" => None,
        "server_env" => {
            Some("当前使用服务端环境变量里的默认配置（本机尚未保存过自己的配置）".to_string())
        }
        other => Some(format!("当前配置来源：{other}")),
    }
}

fn describe_ai_error(err: &ApiError) -> String {
    if err.code == "TIMEOUT" {
        return "请求超时：模型服务响应太慢，请检查服务地址后重试".to_string();
    }
    match err.status {
        401 => "登录状态已失效，请重新登录后再试".to_string(),
        403 => "没有权限修改 AI 配置".to_string(),
        _ if err.message.is_empty() => format!("请求失败（HTTP {}）", err.status),
        _ => err.message.clone(),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum NoticeKind {
    Ok,
    Err,
}

#[derive(Clone)]
struct Notice {
    kind: NoticeKind,
    text: String,
}

impl Notice {
    fn ok(text: impl Into<String>) -> Self {
        Self { kind: NoticeKind::Ok, text: text.into() }
    }

    fn err(text: impl Into<String>) -> Self {
        Self { kind: NoticeKind::Err, text: text.into() }
    }
}

fn notice_style(kind: NoticeKind) -> &'static str {
    match kind {
        NoticeKind::Err => "color: hsl(var(--destructive) / 0.9)",
        NoticeKind::Ok => "color: hsl(var(--primary))",
    }
}

// ============================================================
// 面板
// ============================================================

#[component]
pub fn AiSettingsPanel() -> impl IntoView {
    let reload = RwSignal::new(0u32);
    let form = AiFormSignals {
        provider: RwSignal::new("openai".to_string()),
        base_url: RwSignal::new(String::new()),
        model: RwSignal::new(String::new()),
        api_key: RwSignal::new(String::new()),
        clear_api_key: RwSignal::new(false),
        temperature: RwSignal::new(String::new()),
        top_p: RwSignal::new(String::new()),
        frequency_penalty: RwSignal::new(String::new()),
        presence_penalty: RwSignal::new(String::new()),
    };
    let baseline = RwSignal::new(None::<AiConfigDto>);
    let saving = RwSignal::new(false);
    let testing = RwSignal::new(false);
    let notice = RwSignal::new(None::<Notice>);

    let config = LocalResource::new(move || {
        let _ = reload.get();
        async move {
            let result = get_ai_config().await;
            if let Ok(cfg) = &result {
                form.apply(cfg);
                baseline.set(Some(cfg.clone()));
            }
            result
        }
    });

    view! {
        {move || match config.get() {
            None => view! { <Spinner/> }.into_any(),
            Some(Err(err)) => {
                view! {
                    <section class="nm-card p-6">
                        <h2 class="nm-section-title">"AI 设置"</h2>
                        <ErrorBanner error=err/>
                        <button
                            type="button"
                            class=format!("{BTN_SOFT} mt-4")
                            on:click=move |_| reload.update(|value| *value += 1)
                        >
                            "重试"
                        </button>
                    </section>
                }
                    .into_any()
            }
            Some(Ok(_)) => {
                view! {
                    <AiFormPanel
                        form=form
                        baseline=baseline
                        saving=saving
                        testing=testing
                        notice=notice
                    />
                }
                    .into_any()
            }
        }}
    }
}

#[component]
fn AiFormPanel(
    form: AiFormSignals,
    baseline: RwSignal<Option<AiConfigDto>>,
    saving: RwSignal<bool>,
    testing: RwSignal<bool>,
    notice: RwSignal<Option<Notice>>,
) -> impl IntoView {
    let models = RwSignal::new(Vec::<AiModelItem>::new());
    let model_list_error = RwSignal::new(None::<String>);
    let fetching_models = RwSignal::new(false);
    let busy = move || saving.get() || testing.get() || fetching_models.get();

    let handle_save = move |_| {
        notice.set(None);
        let patch = match collect_patch(&form, baseline.get().as_ref()) {
            Ok(patch) => patch,
            Err(errors) => {
                notice.set(Some(Notice::err(errors.join("；"))));
                return;
            }
        };
        saving.set(true);
        spawn_local(async move {
            match save_ai_config(&patch).await {
                Ok(cfg) => {
                    baseline.set(Some(cfg.clone()));
                    form.apply(&cfg);
                    notice.set(Some(Notice::ok("已保存")));
                }
                Err(err) => {
                    notice.set(Some(Notice::err(format!(
                        "保存失败：{}",
                        describe_ai_error(&err)
                    ))));
                }
            }
            saving.set(false);
        });
    };

    let handle_test = move |_| {
        notice.set(None);
        let dirty = is_dirty(&form, baseline.get().as_ref());
        let patch = if dirty {
            match collect_patch(&form, baseline.get().as_ref()) {
                Ok(patch) => Some(patch),
                Err(errors) => {
                    notice.set(Some(Notice::err(errors.join("；"))));
                    return;
                }
            }
        } else {
            None
        };
        testing.set(true);
        spawn_local(async move {
            if let Some(patch) = patch {
                match save_ai_config(&patch).await {
                    Ok(cfg) => {
                        baseline.set(Some(cfg.clone()));
                        form.apply(&cfg);
                    }
                    Err(err) => {
                        notice.set(Some(Notice::err(format!(
                            "保存失败：{}",
                            describe_ai_error(&err)
                        ))));
                        testing.set(false);
                        return;
                    }
                }
            }
            match test_ai_connection().await {
                Ok(result) if result.connected => {
                    notice.set(Some(Notice::ok(format!(
                        "连接成功（{} ms）",
                        result.latency_ms.unwrap_or(0)
                    ))));
                }
                Ok(result) => {
                    notice.set(Some(Notice::err(format!(
                        "连接失败：{}",
                        result.error.unwrap_or_else(|| "未知错误".to_string())
                    ))));
                }
                Err(err) => {
                    notice.set(Some(Notice::err(format!(
                        "测试失败：{}",
                        describe_ai_error(&err)
                    ))));
                }
            }
            testing.set(false);
        });
    };

    let handle_fetch_models = move |_| {
        notice.set(None);
        model_list_error.set(None);
        let dirty = is_dirty(&form, baseline.get().as_ref());
        let patch = if dirty {
            match collect_patch(&form, baseline.get().as_ref()) {
                Ok(patch) => Some(patch),
                Err(errors) => {
                    notice.set(Some(Notice::err(errors.join("；"))));
                    return;
                }
            }
        } else {
            None
        };
        fetching_models.set(true);
        spawn_local(async move {
            if let Some(patch) = patch {
                match save_ai_config(&patch).await {
                    Ok(cfg) => {
                        baseline.set(Some(cfg.clone()));
                        form.apply(&cfg);
                    }
                    Err(err) => {
                        notice.set(Some(Notice::err(format!(
                            "保存失败：{}",
                            describe_ai_error(&err)
                        ))));
                        fetching_models.set(false);
                        return;
                    }
                }
            }
            match fetch_models().await {
                Ok(list) => {
                    if list.is_empty() {
                        models.set(Vec::new());
                        model_list_error
                            .set(Some("服务端返回了空模型列表，请手动填写模型名".to_string()));
                    } else {
                        // 当前模型为空、或不在拉到的列表里（如刚切到 Magpie 还留着
                        // 上一个服务商的默认模型名）时，自动选第一个。
                        let first_id = list[0].id.clone();
                        let current = form.model.get_untracked();
                        let current = current.trim();
                        let should_auto_pick = current.is_empty()
                            || !list.iter().any(|item| item.id == current);
                        models.set(list);
                        if should_auto_pick && !first_id.is_empty() {
                            form.model.set(first_id);
                        }
                    }
                }
                Err(error) => {
                    models.set(Vec::new());
                    model_list_error.set(Some(error));
                }
            }
            fetching_models.set(false);
        });
    };

    view! {
        <section class="nm-card p-6">
            <h2 class="nm-section-title flex items-center gap-2">"🤖 模型提供商"</h2>
            <p class="text-xs leading-relaxed" style=format!("color: {MUTED}")>
                "配置保存在本机数据库。API Key 只存服务端、从不回传明文 —— 界面上的 ***xxxx 是后 4 位脱敏提示。"
            </p>

            {move || {
                let cfg = baseline.get();
                let source_note = cfg.as_ref().and_then(describe_config_source);
                let key_missing = cfg
                    .as_ref()
                    .map(|cfg| !cfg.api_key_configured)
                    .unwrap_or(false)
                    && !form.clear_api_key.get()
                    && provider_needs_key(&form.provider.get());
                (source_note.is_some() || key_missing)
                    .then(|| {
                        view! {
                            <div
                                class="mt-4 rounded-lg px-3 py-2 text-xs leading-relaxed"
                                style="background: rgb(var(--glass-tint) / 0.35); border: 0.5px solid hsl(var(--border) / 0.7); color: hsl(var(--muted-foreground))"
                            >
                                {source_note.map(|note| {
                                    view! { <div class="flex items-start gap-1.5"><span>"⚠"</span><span>{note}</span></div> }
                                })}
                                {key_missing
                                    .then(|| {
                                        view! {
                                            <div class="mt-1 flex items-start gap-1.5">
                                                <span>"⚠"</span>
                                                <span>"未配置 API Key —— 除本地 Ollama / Magpie 外，AI 调用会以 401 失败。"</span>
                                            </div>
                                        }
                                    })}
                            </div>
                        }
                    })
            }}

            <div class="mt-5">
                <span class="nm-label">"提供商"</span>
                <div class="flex flex-wrap items-center gap-2">
                    {PROVIDERS
                        .iter()
                        .map(|preset| {
                            let preset = *preset;
                            view! {
                                <button
                                    type="button"
                                    class="inline-flex items-center gap-1.5 rounded-lg px-3 py-2 text-xs transition-colors"
                                    style=move || {
                                        if form.provider.get() == preset.key {
                                            "background: rgb(var(--glass-tint) / 0.6); border: 1px solid hsl(var(--ring) / 0.7); color: hsl(var(--ink)); cursor: pointer;"
                                        } else {
                                            "background: transparent; border: 0.5px solid hsl(var(--border) / 0.7); color: hsl(var(--ink)); cursor: pointer;"
                                        }
                                    }
                                    on:click=move |_| {
                                        form.provider.set(preset.key.to_string());
                                        // 切到 Magpie 且地址为空（或还是别的预设的默认地址）时，
                                        // 自动填入本机网关地址，省得手敲 127.0.0.1:3425/v1。
                                        if preset.key == "magpie" {
                                            let current = form.base_url.get_untracked();
                                            let trimmed = current.trim();
                                            let is_other_default = PROVIDERS
                                                .iter()
                                                .any(|other| other.key != "magpie" && other.placeholder == trimmed);
                                            if trimmed.is_empty() || is_other_default {
                                                form.base_url.set(preset.placeholder.to_string());
                                            }
                                        }
                                    }
                                >
                                    {move || (form.provider.get() == preset.key).then_some("✓ ")}
                                    {preset.label}
                                </button>
                            }
                        })
                        .collect_view()}
                </div>
                <span class="mt-1.5 block text-xs" style=format!("color: {MUTED}")>
                    {move || preset_for(&form.provider.get()).hint}
                </span>
            </div>

            <div class="mt-4">
                <span class="nm-label">"服务地址（baseUrl）"</span>
                <input
                    type="text"
                    class=INPUT_CLASS
                    prop:value=move || form.base_url.get()
                    on:input=move |ev| form.base_url.set(event_target_value(&ev))
                    placeholder=move || preset_for(&form.provider.get()).placeholder
                    spellcheck="false"
                    autocomplete="off"
                />
                <span class="mt-1 block text-xs" style=format!("color: {MUTED}")>
                    "留空则回落到服务端默认地址；被服务端 SSRF 校验拦截的地址会直接拒绝保存"
                </span>
            </div>

            <div class="mt-4">
                <span class="nm-label">"API Key"</span>
                <div class="flex items-center gap-2">
                    <input
                        type="password"
                        class=INPUT_CLASS
                        prop:value=move || form.api_key.get()
                        on:input=move |ev| form.api_key.set(event_target_value(&ev))
                        disabled=move || form.clear_api_key.get()
                        placeholder=move || {
                            if baseline
                                .get()
                                .map(|cfg| cfg.api_key_configured)
                                .unwrap_or(false)
                            {
                                "留空 = 保持现有密钥"
                            } else {
                                "sk-..."
                            }
                        }
                        spellcheck="false"
                        autocomplete="off"
                    />
                    {move || {
                        let configured = baseline
                            .get()
                            .map(|cfg| cfg.api_key_configured)
                            .unwrap_or(false);
                        (configured && !form.clear_api_key.get())
                            .then(|| {
                                view! {
                                    <button
                                        type="button"
                                        class="nm-btn-danger-outline shrink-0 rounded-md px-3 py-2 text-xs"
                                        on:click=move |_| {
                                            form.clear_api_key.set(true);
                                            form.api_key.set(String::new());
                                        }
                                    >
                                        "清除"
                                    </button>
                                }
                            })
                    }}
                    {move || {
                        form.clear_api_key
                            .get()
                            .then(|| {
                                view! {
                                    <button
                                        type="button"
                                        class=format!("{BTN_TINY} shrink-0")
                                        on:click=move |_| form.clear_api_key.set(false)
                                    >
                                        "撤消"
                                    </button>
                                }
                            })
                    }}
                </div>
                <span class="mt-1 block text-xs" style=format!("color: {MUTED}")>
                    {move || {
                        let configured = baseline
                            .get()
                            .map(|cfg| {
                                (cfg.api_key_configured, cfg.api_key_hint.clone())
                            })
                            .unwrap_or((false, String::new()));
                        if form.clear_api_key.get() {
                            "已勾选清除：保存后会删除服务端已存密钥".to_string()
                        } else if configured.0 {
                            format!("已配置 {}；留空表示不改动", configured.1)
                        } else if !provider_needs_key(&form.provider.get()) {
                            "本地 Ollama / Magpie 通常不需要 API Key".to_string()
                        } else {
                            "Ollama / Magpie 通常不需要；其它提供商必填".to_string()
                        }
                    }}
                </span>
            </div>

            <div class="mt-4">
                <span class="nm-label">"模型"</span>
                <div class="flex items-center gap-2">
                    <input
                        type="text"
                        class=INPUT_CLASS
                        prop:value=move || form.model.get()
                        on:input=move |ev| form.model.set(event_target_value(&ev))
                        placeholder=move || {
                            if form.provider.get() == "magpie" {
                                "点右侧「拉取列表」挑一个 Magpie 模型"
                            } else {
                                "gpt-4o-mini"
                            }
                        }
                        spellcheck="false"
                        autocomplete="off"
                    />
                    <button
                        type="button"
                        class=format!("{BTN_TINY} shrink-0")
                        on:click=handle_fetch_models
                        disabled=move || busy()
                    >
                        {move || {
                            let count = models.get().len();
                            let suffix = if count > 0 { format!("（{count}）") } else { String::new() };
                            if fetching_models.get() {
                                format!("拉取中…{suffix}")
                            } else {
                                format!("拉取列表{suffix}")
                            }
                        }}
                    </button>
                </div>
                {move || {
                    let list = models.get();
                    (!list.is_empty()).then(|| {
                        view! {
                            <select
                                aria-label="选择模型"
                                class=format!("{INPUT_CLASS} mt-2")
                                prop:value=move || form.model.get()
                                on:change=move |ev| form.model.set(event_target_value(&ev))
                            >
                                <option value="">"从列表选择模型…"</option>
                                {list
                                    .iter()
                                    .map(|item| {
                                        view! {
                                            <option value=item.id.clone()>{item.label()}</option>
                                        }
                                    })
                                    .collect_view()}
                            </select>
                        }
                    })
                }}
                {move || {
                    model_list_error
                        .get()
                        .map(|error| {
                            view! {
                                <span
                                    class="mt-1 block text-xs"
                                    style="color: hsl(var(--destructive) / 0.9)"
                                >
                                    {error}
                                </span>
                            }
                        })
                }}
                <span class="mt-1 block text-xs" style=format!("color: {MUTED}")>
                    {move || {
                        let count = models.get().len();
                        if count > 0 && model_list_error.get().is_none() {
                            format!("已拉取 {count} 个模型 —— 从下拉里挑一个，或直接手填")
                        } else if form.provider.get() == "magpie" {
                            "Magpie 需要明确指定模型：点「拉取列表」从网关已接入的模型里挑".to_string()
                        } else {
                            "拉取列表失败时可直接手填（部分中转站不开放 /models）".to_string()
                        }
                    }}
                </span>
            </div>

            <div class="mt-6 flex flex-wrap items-center gap-2">
                <button
                    type="button"
                    class=BTN_PRIMARY
                    on:click=handle_save
                    disabled=move || busy()
                >
                    {move || if saving.get() { "保存中…" } else { "保存" }}
                </button>
                <button
                    type="button"
                    class=BTN_SOFT
                    on:click=handle_test
                    disabled=move || busy()
                >
                    {move || {
                        if testing.get() {
                            "测试中…"
                        } else if is_dirty(&form, baseline.get().as_ref()) {
                            "保存并测试连接"
                        } else {
                            "测试连接"
                        }
                    }}
                </button>
                {move || {
                    is_dirty(&form, baseline.get().as_ref())
                        .then(|| {
                            view! {
                                <span class="text-xs" style=format!("color: {MUTED}")>
                                    "有未保存的改动"
                                </span>
                            }
                        })
                }}
            </div>

            {move || {
                notice
                    .get()
                    .map(|notice| {
                        view! {
                            <p
                                class="mt-3 text-xs leading-relaxed"
                                style=notice_style(notice.kind)
                            >
                                {notice.text}
                            </p>
                        }
                    })
            }}
        </section>

        <section class="nm-card mt-6 p-6">
            <h2 class="nm-section-title">"生成参数"</h2>
            <p class="text-xs leading-relaxed" style=format!("color: {MUTED}")>
                "留空 = 不干预，由服务商默认值决定（不是 0）。已填的数值保存后对所有 AI 请求生效。"
            </p>

            <div class="mt-4 grid gap-4 sm:grid-cols-2">
                {SAMPLING_SPEC
                    .iter()
                    .map(|spec| {
                        let spec = spec;
                        let value_signal = form.sampling_signal(spec.key);
                        let input_signal = form.sampling_signal(spec.key);
                        let clear_signal = form.sampling_signal(spec.key);
                        view! {
                            <div>
                                <span class="nm-label">
                                    {spec.label}
                                    <span class="ml-1.5 text-xs font-normal" style=format!("color: {MUTED}")>
                                        {spec.hint}
                                    </span>
                                </span>
                                <div class="flex items-center gap-2">
                                    <input
                                        type="number"
                                        inputmode="decimal"
                                        min=spec.min.to_string()
                                        max=spec.max.to_string()
                                        step=spec.step.to_string()
                                        class=INPUT_CLASS
                                        prop:value=move || value_signal.get()
                                        on:input=move |ev| input_signal.set(event_target_value(&ev))
                                        placeholder="服务商默认"
                                    />
                                    <button
                                        type="button"
                                        class=format!("{BTN_TINY} shrink-0")
                                        on:click=move |_| clear_signal.set(String::new())
                                        disabled=move || clear_signal.get().is_empty()
                                    >
                                        "清空"
                                    </button>
                                </div>
                                <span class="mt-1 block text-xs" style=format!("color: {MUTED}")>
                                    {format!("范围 {} ~ {}", spec.min, spec.max)}
                                </span>
                            </div>
                        }
                    })
                    .collect_view()}
            </div>

            <div class="mt-6 flex flex-wrap items-center gap-2">
                <button
                    type="button"
                    class=BTN_PRIMARY
                    on:click=handle_save
                    disabled=move || busy()
                >
                    {move || if saving.get() { "保存中…" } else { "保存" }}
                </button>
                {move || {
                    is_dirty(&form, baseline.get().as_ref())
                        .then(|| {
                            view! {
                                <span class="text-xs" style=format!("color: {MUTED}")>
                                    "有未保存的改动"
                                </span>
                            }
                        })
                }}
            </div>
        </section>
    }
}
