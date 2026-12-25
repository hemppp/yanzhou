//! 番茄匿名设备 APP 网关协议。
//!
//! 这里只实现公开协议行为：匿名设备注册、正文密钥交换、`batch_full/v`
//! 请求和解密。实现不依赖业务层，也不会把设备密钥写入日志。

use std::{
    collections::{HashMap, HashSet, VecDeque},
    fmt,
    fs,
    io::{Read, Write},
    panic::AssertUnwindSafe,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use base64::Engine;
use flate2::{Compression, GzBuilder};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::{
    crypto::{aes_cbc_decrypt, aes_cbc_encrypt, decrypt_chapter, md5_hex_upper, tt_encrypt},
    http::{self, HttpClient, UserAgent},
    signer::{now_millis, sign_request, SignedRequest},
    ProtocolError,
};

const API_BASE: &str = "https://api5-normal-sinfonlinea.fqnovel.com";
const READING_BASE: &str = "https://reading.snssdk.com";
const REGISTER_HOST: &str = "https://log5-applog-lq.fqnovel.com";
const REGISTER_DEVICE_PATH: &str = "/service/2/device_register/";
const REGISTER_KEY_PATH: &str = "/reading/crypt/registerkey";
const BATCH_PATH: &str = "/reading/reader/batch_full/v";
const VERSION_NAME: &str = "6.1.7.32";
const VERSION_CODE: &str = "61732";
const APP_ID: &str = "1967";
const CHANNEL: &str = "xiaomi_1967_64";
const DEVICE_MODEL: &str = "23127PN0CC";
const DEVICE_BRAND: &str = "Xiaomi";
const DEVICE_OS_VERSION: &str = "14";
const DEVICE_OS_API: i64 = 34;
const DEVICE_RESOLUTION: &str = "1200*2670";
const DEVICE_DPI: &str = "460";
const REGISTER_KEY: [u8; 16] = [
    0xac, 0x25, 0xc6, 0x7d, 0xdd, 0x8f, 0x38, 0xc1, 0xb3, 0x7a, 0x23, 0x48, 0x82, 0x8e, 0x22,
    0x2e,
];
const BATCH_SIZE: usize = 30;
const MAX_DEVICES: usize = 3;
/// 整本下载的默认最大尝试轮数。
pub const DEFAULT_MAX_ROUNDS: usize = 3;
const RETRY_INTERVAL: Duration = Duration::from_secs(8);
const EMPTY_RETRY_DELAY: Duration = Duration::from_secs(15);

/// 每批正文解出后的回调，参数为请求的 itemId 列表和本批已解出的正文。
pub type AppBatchCallback =
    Arc<dyn Fn(&[String], &HashMap<String, String>) + Send + Sync>;

/// 匿名设备身份字段。字段名与缓存格式保持稳定，方便业务层在旧缓存上恢复。
#[derive(Clone, Serialize, Deserialize)]
struct DeviceIdentity {
    cdid: String,
    openudid: String,
    clientudid: String,
    oaid: String,
    #[serde(rename = "reqId")]
    req_id: String,
}

impl DeviceIdentity {
    fn new() -> Self {
        Self {
            cdid: Uuid::new_v4().to_string(),
            openudid: Uuid::new_v4().simple().to_string()[..16].to_string(),
            clientudid: Uuid::new_v4().to_string(),
            oaid: Uuid::new_v4().to_string(),
            req_id: Uuid::new_v4().to_string(),
        }
    }

    fn is_valid(&self) -> bool {
        !self.cdid.is_empty()
            && !self.openudid.is_empty()
            && !self.clientudid.is_empty()
            && !self.oaid.is_empty()
            && !self.req_id.is_empty()
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct DeviceInfo {
    device_id: String,
    install_id: String,
    identity: DeviceIdentity,
}

impl DeviceInfo {
    fn is_valid(&self) -> bool {
        !self.device_id.is_empty()
            && self.device_id != "0"
            && !self.install_id.is_empty()
            && self.install_id != "0"
            && self.identity.is_valid()
    }
}

impl fmt::Debug for DeviceIdentity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DeviceIdentity")
            .field("cdid", &"[redacted]")
            .field("openudid", &"[redacted]")
            .field("clientudid", &"[redacted]")
            .field("oaid", &"[redacted]")
            .field("req_id", &"[redacted]")
            .finish()
    }
}

impl fmt::Debug for DeviceInfo {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DeviceInfo")
            .field("device_id", &"[redacted]")
            .field("install_id", &"[redacted]")
            .field("identity", &self.identity)
            .finish()
    }
}

#[derive(Deserialize)]
struct DeviceCache {
    version: u32,
    device: Option<DeviceInfo>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    key_version: i64,
    #[serde(default)]
    #[serde(rename = "updated_at")]
    _updated_at: i64,
}

impl fmt::Debug for DeviceCache {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DeviceCache")
            .field("version", &self.version)
            .field("device", &self.device)
            .field("key", &self.key.as_ref().map(|_| "[redacted]"))
            .field("key_version", &self.key_version)
            .field("updated_at", &self._updated_at)
            .finish()
    }
}

#[derive(Serialize)]
struct DeviceCacheWrite<'a> {
    version: u32,
    device: &'a DeviceInfo,
    key: Option<&'a str>,
    key_version: i64,
    updated_at: i64,
}

#[derive(Clone, Default)]
struct Session {
    device: Option<DeviceInfo>,
    key: Option<String>,
    key_version: i64,
    devices_created: usize,
}

/// 一次请求使用的设备与正文密钥快照。
#[derive(Clone)]
struct Credentials {
    device: DeviceInfo,
    key: String,
}

/// 匿名设备 APP 正文客户端。
#[derive(Clone)]
pub struct AppApi {
    cache_path: PathBuf,
    timeout: Duration,
    batch_interval: Duration,
    client: HttpClient,
    state: Arc<Mutex<Session>>,
    /// 设备注册/密钥交换/恢复的单飞闸门：锁内只做状态读写，网络与退避在锁外。
    auth: Arc<Mutex<()>>,
    throttle: Arc<Mutex<Option<Instant>>>,
    #[cfg(test)]
    hooks: Arc<TestHooks>,
}

#[cfg(test)]
#[derive(Default)]
struct TestHooks {
    /// 测试用：按顺序返回预置的正文批次结果，避免访问真实上游。
    batch_results:
        std::sync::Mutex<VecDeque<Result<HashMap<String, String>, ProtocolError>>>,
    /// 测试用：空响应恢复开始退避时唤醒等待者。
    recovery_started: tokio::sync::Notify,
}

impl AppApi {
    /// `cache_path` 由业务层传入，例如 `data/fanqie-device.json`。
    ///
    /// `batch_interval` 是同一轮内相邻正文批次的最小间隔；轮间等待取
    /// `max(8s, batch_interval)`。
    pub fn new(
        cache_path: PathBuf,
        timeout: Duration,
        batch_interval: Duration,
    ) -> Result<Self, ProtocolError> {
        if timeout.is_zero() {
            return Err(ProtocolError::InvalidInput(
                "APP API timeout must be greater than zero".to_string(),
            ));
        }
        Ok(Self {
            cache_path,
            timeout,
            batch_interval,
            client: HttpClient::new(timeout)?,
            state: Arc::new(Mutex::new(Session::default())),
            auth: Arc::new(Mutex::new(())),
            throttle: Arc::new(Mutex::new(None)),
            #[cfg(test)]
            hooks: Arc::new(TestHooks::default()),
        })
    }

    /// 设备缓存路径。
    pub fn cache_path(&self) -> &Path {
        &self.cache_path
    }

    /// 请求超时。
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// 配置的批间隔。
    pub fn batch_interval(&self) -> Duration {
        self.batch_interval
    }

    /// 批量获取正文：设备注册/密钥交换/分批/节流/恢复由实现内部完成。
    pub async fn fetch_chapters(
        &self,
        book_id: &str,
        item_ids: &[String],
    ) -> Result<HashMap<String, String>, ProtocolError> {
        self.fetch_chapters_with_options(book_id, item_ids, DEFAULT_MAX_ROUNDS, None)
            .await
    }

    /// 批量获取正文，并在每个成功的批次后同步回调。
    ///
    /// 回调的 `item_ids` 是本次请求的批次（最多 30 个），正文 map 只包含
    /// 该批次已解出的章节。回调异常会被隔离，不会中断后续批次。
    pub async fn fetch_chapters_with_callback(
        &self,
        book_id: &str,
        item_ids: &[String],
        on_batch: Option<AppBatchCallback>,
    ) -> Result<HashMap<String, String>, ProtocolError> {
        self.fetch_chapters_with_options(book_id, item_ids, DEFAULT_MAX_ROUNDS, on_batch)
            .await
    }

    /// 批量获取正文，并允许调用方限制最大尝试轮数。
    ///
    /// 单章预览应传 `1`，整本下载传 `DEFAULT_MAX_ROUNDS`（3）。`max_rounds`
    /// 为 0 时返回 `InvalidInput`。
    pub async fn fetch_chapters_with_options(
        &self,
        book_id: &str,
        item_ids: &[String],
        max_rounds: usize,
        on_batch: Option<AppBatchCallback>,
    ) -> Result<HashMap<String, String>, ProtocolError> {
        let book_id = book_id.trim();
        if book_id.is_empty() {
            return Err(ProtocolError::InvalidInput("book_id is empty".into()));
        }
        if max_rounds == 0 {
            return Err(ProtocolError::InvalidInput(
                "max_rounds must be at least 1".into(),
            ));
        }

        let mut pending = dedupe_item_ids(item_ids);
        if pending.is_empty() {
            return Ok(HashMap::new());
        }

        self.ensure_ready().await?;

        let mut result = HashMap::new();
        let mut last_error: Option<ProtocolError> = None;

        for round in 0..max_rounds {
            if pending.is_empty() {
                break;
            }
            if round > 0 {
                tokio::time::sleep(round_delay(self.batch_interval)).await;
            }

            let mut missing = Vec::new();
            for (position, batch) in pending.chunks(BATCH_SIZE).enumerate() {
                if position > 0 {
                    self.throttle().await;
                }

                let fetched = self.fetch_batch_with_recovery(book_id, batch).await;
                match fetched {
                    Ok(got) => {
                        merge_batch(
                            &mut result,
                            batch,
                            &got,
                            on_batch.as_ref(),
                            &mut missing,
                        );
                    }
                    Err(ProtocolError::CaptchaRequired) => {
                        return Err(ProtocolError::CaptchaRequired);
                    }
                    Err(error) => {
                        last_error = Some(error);
                        missing.extend(batch.iter().cloned());
                    }
                }
            }
            pending = missing;
        }

        if result.is_empty() {
            return Err(last_error.unwrap_or_else(|| {
                ProtocolError::EmptyResponse("APP 接口没有返回任何正文".into())
            }));
        }
        Ok(result)
    }

    /// 返回可用凭据；缺失时在 `auth` 闸门内单飞完成设备/密钥初始化。
    async fn credentials(&self) -> Result<Credentials, ProtocolError> {
        if let Some(credentials) = self.cached_credentials().await {
            return Ok(credentials);
        }
        self.ensure_ready().await?;
        self.cached_credentials()
            .await
            .ok_or_else(|| ProtocolError::Upstream("匿名设备凭据不可用".into()))
    }

    async fn cached_credentials(&self) -> Option<Credentials> {
        let state = self.state.lock().await;
        match (&state.device, &state.key) {
            (Some(device), Some(key)) if valid_key_hex(key) => Some(Credentials {
                device: device.clone(),
                key: key.clone(),
            }),
            _ => None,
        }
    }

    async fn ensure_ready(&self) -> Result<(), ProtocolError> {
        if self.cached_credentials().await.is_some() {
            return Ok(());
        }
        let _gate = self.auth.lock().await;
        if self.cached_credentials().await.is_some() {
            return Ok(());
        }
        // Work on a private snapshot: the shared session is only touched for
        // the snapshot above and the write-back below, never across network
        // calls or sleeps. All writers hold `auth`, so the write-back cannot
        // race with another registration.
        let mut session = { self.state.lock().await.clone() };
        if session.device.is_none() {
            if let Some(cache) = self.read_cache().await {
                session.device = cache.device;
                session.key = cache.key;
                session.key_version = cache.key_version;
            }
        }
        if session.device.is_none() {
            self.register_device(&mut session).await?;
        }
        if session
            .key
            .as_deref()
            .map_or(true, |key| !valid_key_hex(key))
        {
            session.key = None;
            self.register_key(&mut session).await?;
        }
        *self.state.lock().await = session;
        Ok(())
    }

    async fn register_device(&self, state: &mut Session) -> Result<(), ProtocolError> {
        if state.devices_created >= MAX_DEVICES {
            return Err(ProtocolError::RateLimited);
        }

        let mut last_error = None;
        for attempt in 0..3 {
            if state.devices_created >= MAX_DEVICES {
                break;
            }
            state.devices_created += 1;
            match self.register_device_once().await {
                Ok(device) => {
                    state.device = Some(device);
                    state.key = None;
                    state.key_version = 0;
                    self.persist_cache(state);
                    return Ok(());
                }
                Err(error) => {
                    last_error = Some(error);
                    if attempt < 2 {
                        tokio::time::sleep(Duration::from_secs(4)).await;
                    }
                }
            }
        }
        Err(last_error.unwrap_or_else(|| ProtocolError::Upstream("匿名设备注册失败".into())))
    }

    async fn register_device_once(&self) -> Result<DeviceInfo, ProtocolError> {
        let identity = DeviceIdentity::new();
        let timestamp = now_millis();
        let body = build_register_body(&identity, timestamp)?;
        let request_id = identity.req_id.clone();
        let url =
            format!("{REGISTER_HOST}{REGISTER_DEVICE_PATH}?req_id={request_id}&tt_data=a");
        let headers = vec![
            (
                "Content-Type".to_string(),
                "application/octet-stream;tt-data=a".to_string(),
            ),
            ("log-encode-type".to_string(), "gzip".to_string()),
            ("sdk-version".to_string(), "2".to_string()),
            ("passport-sdk-version".to_string(), "5051452".to_string()),
            (
                "x-vc-bdturing-sdk-version".to_string(),
                "4.0.3.cn".to_string(),
            ),
            ("x-ss-dp".to_string(), APP_ID.to_string()),
            ("X-SS-STUB".to_string(), md5_hex_upper(&body)),
        ];
        let raw = self
            .client
            .request_bytes(
                Method::POST,
                &url,
                UserAgent::Mobile,
                &headers,
                Some(&body),
                http::PAGE_LIMIT,
                http::PAGE_LIMIT,
            )
            .await?;
        let payload = parse_json(&raw, "device_register")?;
        let device_id = json_id(&payload, "device_id_str").or_else(|| json_id(&payload, "device_id"));
        let install_id =
            json_id(&payload, "install_id_str").or_else(|| json_id(&payload, "install_id"));
        match (device_id, install_id) {
            (Some(device_id), Some(install_id)) if device_id != "0" && install_id != "0" => {
                Ok(DeviceInfo {
                    device_id,
                    install_id,
                    identity,
                })
            }
            _ => Err(ProtocolError::EmptyResponse(
                "匿名设备注册响应缺少 device_id / install_id".into(),
            )),
        }
    }

    async fn register_key(&self, state: &mut Session) -> Result<(), ProtocolError> {
        let device = state
            .device
            .clone()
            .ok_or_else(|| ProtocolError::Upstream("尚未注册匿名设备".into()))?;
        let body = build_register_key_body(&device.device_id)?;
        let pairs = device_pairs(&device);
        let signed = sign_request(
            REGISTER_KEY_PATH,
            &pairs,
            now_millis(),
            &device.device_id,
            VERSION_NAME,
            Some(&body),
            None,
        );
        let headers = request_headers(&device, &signed, true);
        let url = format!("{READING_BASE}{REGISTER_KEY_PATH}?{}", signed.query);
        let raw = self
            .client
            .request_bytes(
                Method::POST,
                &url,
                UserAgent::Mobile,
                &headers,
                Some(&body),
                http::PAGE_LIMIT,
                http::PAGE_LIMIT,
            )
            .await?;
        let payload = parse_json(&raw, "registerkey")?;
        check_code(&payload, "registerkey")?;
        let data = payload
            .get("data")
            .and_then(Value::as_object)
            .ok_or_else(|| ProtocolError::EmptyResponse("registerkey 缺少 data".into()))?;
        let encoded = data
            .get("key")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or(ProtocolError::KeyInvalid)?;
        let raw_key = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|_| ProtocolError::KeyInvalid)?;
        if raw_key.len() <= 16 {
            return Err(ProtocolError::KeyInvalid);
        }
        let key = aes_cbc_decrypt(&raw_key[16..], &REGISTER_KEY, &raw_key[..16])?;
        if !matches!(key.len(), 16 | 24 | 32) {
            return Err(ProtocolError::KeyInvalid);
        }
        state.key = Some(hex::encode_upper(key));
        state.key_version = data.get("keyver").and_then(value_to_i64).unwrap_or(0);
        self.persist_cache(state);
        Ok(())
    }

    async fn fetch_batch_with_recovery(
        &self,
        book_id: &str,
        item_ids: &[String],
    ) -> Result<HashMap<String, String>, ProtocolError> {
        let credentials = self.credentials().await?;
        match self.fetch_batch(&credentials, book_id, item_ids).await {
            Ok(got) => Ok(got),
            Err(ProtocolError::EmptyResponse(_)) => {
                // The backoff and the device rotation deliberately happen
                // outside the session lock so previews can keep reading.
                #[cfg(test)]
                self.hooks.recovery_started.notify_one();
                tokio::time::sleep(EMPTY_RETRY_DELAY).await;
                self.recover_device(&credentials).await?;
                let credentials = self.credentials().await?;
                self.fetch_batch(&credentials, book_id, item_ids).await
            }
            Err(ProtocolError::KeyInvalid) => {
                self.recover_key(&credentials).await?;
                let credentials = self.credentials().await?;
                self.fetch_batch(&credentials, book_id, item_ids).await
            }
            Err(error) => Err(error),
        }
    }

    /// Rotate the anonymous device once per stale credential.
    ///
    /// Callers that observed the same stale device wait on `auth` and then
    /// reuse the rotation performed by the first caller instead of burning
    /// another device slot.
    async fn recover_device(&self, stale: &Credentials) -> Result<(), ProtocolError> {
        let _gate = self.auth.lock().await;
        let mut session = { self.state.lock().await.clone() };
        if session
            .device
            .as_ref()
            .is_some_and(|device| device.device_id != stale.device.device_id)
        {
            return Ok(());
        }
        self.register_device(&mut session).await?;
        *self.state.lock().await = session;
        Ok(())
    }

    /// Re-register the content key once per stale key.
    async fn recover_key(&self, stale: &Credentials) -> Result<(), ProtocolError> {
        let _gate = self.auth.lock().await;
        let mut session = { self.state.lock().await.clone() };
        if session
            .key
            .as_deref()
            .is_some_and(|key| key != stale.key && valid_key_hex(key))
        {
            return Ok(());
        }
        session.key = None;
        self.register_key(&mut session).await?;
        *self.state.lock().await = session;
        Ok(())
    }

    async fn fetch_batch(
        &self,
        credentials: &Credentials,
        book_id: &str,
        item_ids: &[String],
    ) -> Result<HashMap<String, String>, ProtocolError> {
        #[cfg(test)]
        if let Some(result) = self
            .hooks
            .batch_results
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .pop_front()
        {
            return result;
        }

        let device = &credentials.device;
        let key = &credentials.key;
        let mut pairs = device_pairs(device);
        pairs.push(("book_id".to_string(), book_id.to_string()));
        pairs.push(("item_ids".to_string(), item_ids.join(",")));
        pairs.push(("novel_text_type".to_string(), "1".to_string()));
        pairs.push(("req_type".to_string(), "1".to_string()));
        let signed = sign_request(
            BATCH_PATH,
            &pairs,
            now_millis(),
            &device.device_id,
            VERSION_NAME,
            None,
            None,
        );
        let headers = request_headers(device, &signed, true);
        let url = format!("{API_BASE}{BATCH_PATH}?{}", signed.query);
        let raw = self
            .client
            .request_bytes(
                Method::GET,
                &url,
                UserAgent::Mobile,
                &headers,
                None,
                http::BATCH_LIMIT,
                http::DECOMPRESSED_LIMIT,
            )
            .await?;
        let text = String::from_utf8(raw)
            .map_err(|_| ProtocolError::Upstream("正文接口返回非 UTF-8 数据".into()))?;
        if looks_like_captcha(&text) {
            return Err(ProtocolError::CaptchaRequired);
        }
        if text.trim().is_empty() {
            return Err(ProtocolError::EmptyResponse(
                "正文接口返回空响应（设备可能被作废）".into(),
            ));
        }
        let payload: Value = serde_json::from_str(&text)
            .map_err(|_| ProtocolError::Upstream("正文接口返回非 JSON".into()))?;
        check_code(&payload, "正文接口")?;
        let data = payload
            .get("data")
            .ok_or_else(|| ProtocolError::EmptyResponse("正文接口缺少 data".into()))?;
        if is_empty_data(data) {
            return Err(ProtocolError::EmptyResponse(
                "正文接口返回空数据（设备可能被作废）".into(),
            ));
        }

        let nodes = collect_content_nodes(data);
        if nodes.is_empty() {
            return Ok(HashMap::new());
        }

        let mut result = HashMap::new();
        let mut invalid = 0usize;
        let mut decrypt_failed = 0usize;
        let mut unassigned: VecDeque<String> = item_ids.iter().cloned().collect();
        for node in nodes {
            let item_id = node
                .item_id
                .or_else(|| unassigned.pop_front())
                .unwrap_or_default();
            if item_id.is_empty() {
                continue;
            }
            if node.content == "Invalid" {
                invalid += 1;
                continue;
            }
            match decrypt_chapter(&node.content, key, node.compress_status) {
                Ok(plain) if !plain.is_empty() => {
                    result.insert(item_id, plain);
                }
                Ok(_) => {}
                Err(_) => {
                    decrypt_failed += 1;
                }
            }
        }
        if result.is_empty() && (invalid > 0 || decrypt_failed > 0) {
            return Err(ProtocolError::KeyInvalid);
        }
        Ok(result)
    }

    async fn throttle(&self) {
        let mut last_request = self.throttle.lock().await;
        if let Some(last) = *last_request {
            let elapsed = last.elapsed();
            if elapsed < self.batch_interval {
                tokio::time::sleep(self.batch_interval - elapsed).await;
            }
        }
        *last_request = Some(Instant::now());
    }

    async fn read_cache(&self) -> Option<DeviceCache> {
        let path = self.cache_path.clone();
        tokio::task::spawn_blocking(move || read_cache_sync(&path))
            .await
            .ok()
            .flatten()
    }

    fn persist_cache(&self, state: &Session) {
        let Some(device) = state.device.as_ref() else {
            return;
        };
        let cache = DeviceCacheWrite {
            version: 2,
            device,
            key: state.key.as_deref(),
            key_version: state.key_version,
            updated_at: unix_seconds(),
        };
        let raw = match serde_json::to_vec_pretty(&cache) {
            Ok(raw) => raw,
            Err(error) => {
                tracing::warn!(%error, "failed to serialize fanqie device cache");
                return;
            }
        };
        if let Err(error) = write_private_atomic(&self.cache_path, &raw) {
            tracing::warn!(%error, "failed to persist fanqie device cache");
        }
    }
}

fn read_cache_sync(path: &Path) -> Option<DeviceCache> {
    const MAX_CACHE_BYTES: u64 = 64 * 1024;
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_CACHE_BYTES {
        return None;
    }
    let mut file = fs::File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > MAX_CACHE_BYTES {
        return None;
    }
    let mut raw = Vec::new();
    Read::by_ref(&mut file)
        .take(MAX_CACHE_BYTES + 1)
        .read_to_end(&mut raw)
        .ok()?;
    if raw.len() as u64 > MAX_CACHE_BYTES {
        return None;
    }
    let cache: DeviceCache = serde_json::from_slice(&raw).ok()?;
    if cache.version != 2 {
        return None;
    }
    let device = cache.device.as_ref()?;
    if !device.is_valid() {
        return None;
    }
    if let Some(key) = cache.key.as_deref() {
        if !valid_key_hex(key) {
            return None;
        }
    }
    Some(cache)
}

fn dedupe_item_ids(item_ids: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    item_ids
        .iter()
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
        .filter(|id| seen.insert(id.clone()))
        .collect()
}

fn merge_batch(
    result: &mut HashMap<String, String>,
    batch: &[String],
    got: &HashMap<String, String>,
    on_batch: Option<&AppBatchCallback>,
    missing: &mut Vec<String>,
) {
    if let Some(on_batch) = on_batch {
        let _ = std::panic::catch_unwind(AssertUnwindSafe(|| on_batch(batch, got)));
    }
    result.extend(got.iter().map(|(id, text)| (id.clone(), text.clone())));
    missing.extend(batch.iter().filter(|id| !got.contains_key(*id)).cloned());
}

fn valid_key_hex(key: &str) -> bool {
    let key = key.trim();
    if !matches!(key.len(), 32 | 48 | 64) {
        return false;
    }
    key.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn value_to_i64(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number.as_i64().or_else(|| number.as_f64().map(|v| v as i64)),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn json_id(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(|value| match value {
            Value::String(text) => Some(text.trim().to_string()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        })
        .filter(|value| !value.is_empty())
}

fn parse_json(raw: &[u8], context: &str) -> Result<Value, ProtocolError> {
    if raw.is_empty() {
        return Err(ProtocolError::EmptyResponse(format!("{context} 返回空响应")));
    }
    serde_json::from_slice(raw)
        .map_err(|_| ProtocolError::Upstream(format!("{context} 返回非 JSON")))
}

/// 轮间等待：至少 `RETRY_INTERVAL`，且不短于配置的批间隔。
fn round_delay(batch_interval: Duration) -> Duration {
    RETRY_INTERVAL.max(batch_interval)
}

fn check_code(payload: &Value, context: &str) -> Result<(), ProtocolError> {
    let Some(code) = payload.get("code") else {
        return Ok(());
    };
    let ok = match code {
        Value::Null => true,
        Value::Number(number) => number.as_i64() == Some(0),
        Value::String(text) => text == "0",
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        let message = payload
            .get("message")
            .or_else(|| payload.get("msg"))
            .and_then(Value::as_str)
            .unwrap_or("unknown error");
        Err(ProtocolError::Upstream(format!(
            "{context} 返回 code={code} {message}"
        )))
    }
}

fn is_empty_data(data: &Value) -> bool {
    match data {
        Value::Null => true,
        Value::Object(map) => map.is_empty(),
        Value::Array(items) => items.is_empty(),
        _ => false,
    }
}

fn looks_like_captcha(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("captcha") || text.contains("验证码") || text.contains("风控验证")
}

#[derive(Debug)]
struct ContentNode {
    item_id: Option<String>,
    content: String,
    compress_status: i64,
}

fn collect_content_nodes(data: &Value) -> Vec<ContentNode> {
    let mut nodes = Vec::new();
    collect_nodes(data, None, &mut nodes);
    nodes
}

fn collect_nodes(value: &Value, fallback_item_id: Option<&str>, out: &mut Vec<ContentNode>) {
    match value {
        Value::Object(map) => {
            let own_id = map
                .get("itemId")
                .or_else(|| map.get("item_id"))
                .and_then(value_as_string);
            let item_id = own_id.or_else(|| fallback_item_id.map(ToString::to_string));
            if let Some(content) = map.get("content").and_then(Value::as_str) {
                if !content.is_empty() {
                    out.push(ContentNode {
                        item_id,
                        content: content.to_string(),
                        compress_status: map
                            .get("compressStatus")
                            .or_else(|| map.get("compress_status"))
                            .and_then(value_to_i64)
                            .unwrap_or(0),
                    });
                }
                return;
            }
            for (key, child) in map {
                let next_fallback = if fallback_item_id.is_some() {
                    fallback_item_id
                } else if key.chars().all(|ch| ch.is_ascii_digit()) {
                    Some(key.as_str())
                } else {
                    None
                };
                collect_nodes(child, next_fallback, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_nodes(item, fallback_item_id, out);
            }
        }
        _ => {}
    }
}

fn value_as_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.trim().to_string()).filter(|text| !text.is_empty()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn device_pairs(device: &DeviceInfo) -> Vec<(String, String)> {
    vec![
        ("iid".to_string(), device.install_id.clone()),
        ("device_id".to_string(), device.device_id.clone()),
        ("ac".to_string(), "wifi".to_string()),
        ("channel".to_string(), CHANNEL.to_string()),
        ("aid".to_string(), APP_ID.to_string()),
        ("app_name".to_string(), "novelapp".to_string()),
        ("cdid".to_string(), device.identity.cdid.clone()),
        ("version_code".to_string(), VERSION_CODE.to_string()),
        ("version_name".to_string(), VERSION_NAME.to_string()),
        ("device_platform".to_string(), "android".to_string()),
        ("os".to_string(), "android".to_string()),
        ("ssmix".to_string(), "a".to_string()),
        ("device_type".to_string(), DEVICE_MODEL.to_string()),
        ("device_brand".to_string(), DEVICE_BRAND.to_string()),
        ("language".to_string(), "zh".to_string()),
        ("os_api".to_string(), DEVICE_OS_API.to_string()),
        ("os_version".to_string(), DEVICE_OS_VERSION.to_string()),
        (
            "manifest_version_code".to_string(),
            VERSION_CODE.to_string(),
        ),
        ("resolution".to_string(), DEVICE_RESOLUTION.to_string()),
        ("dpi".to_string(), DEVICE_DPI.to_string()),
        ("update_version_code".to_string(), VERSION_CODE.to_string()),
        ("host_abi".to_string(), "arm64-v8a".to_string()),
        ("dragon_device_type".to_string(), "phone".to_string()),
        ("pv_player".to_string(), VERSION_CODE.to_string()),
        ("compliance_status".to_string(), "0".to_string()),
        ("need_personal_recommend".to_string(), "1".to_string()),
        ("player_so_load".to_string(), "1".to_string()),
        ("is_android_pad_screen".to_string(), "0".to_string()),
        ("openudid".to_string(), device.identity.openudid.clone()),
    ]
}

fn request_headers(
    device: &DeviceInfo,
    signed: &SignedRequest,
    with_reading_request: bool,
) -> Vec<(String, String)> {
    let mut headers = Vec::with_capacity(signed.headers.len() + 4);
    headers.push(("x-ss-dp".to_string(), APP_ID.to_string()));
    headers.push(("lc".to_string(), "101".to_string()));
    headers.push((
        "Cookie".to_string(),
        format!(
            "store-region=; store-region-src=; install_id={}; ttreq=",
            device.install_id
        ),
    ));
    headers.push(("Accept-Encoding".to_string(), "gzip".to_string()));
    headers.extend(
        signed
            .headers
            .iter()
            .map(|(key, value)| (key.clone(), value.clone())),
    );
    if with_reading_request {
        let ticket = signed.ticket.max(0);
        headers.push((
            "x-reading-request".to_string(),
            format!("{ticket}-{}", ticket % 2_147_483_647),
        ));
    }
    headers
}

fn build_register_key_body(device_id: &str) -> Result<Vec<u8>, ProtocolError> {
    let device_id: u64 = device_id
        .parse()
        .map_err(|_| ProtocolError::InvalidInput("device_id must be an integer".into()))?;
    let mut plain = Vec::with_capacity(16);
    plain.extend_from_slice(&device_id.to_le_bytes());
    plain.extend_from_slice(&0u64.to_le_bytes());

    let uuid = Uuid::new_v4().simple().to_string();
    let iv = uuid[..16].as_bytes();
    let ciphertext = aes_cbc_encrypt(&plain, &REGISTER_KEY, iv)?;
    let mut wrapped = Vec::with_capacity(16 + ciphertext.len());
    wrapped.extend_from_slice(iv);
    wrapped.extend_from_slice(&ciphertext);
    let content = base64::engine::general_purpose::STANDARD.encode(wrapped);
    serde_json::to_vec(&json!({ "content": content, "keyver": 0i64 }))
        .map_err(|_| ProtocolError::Upstream("registerkey 请求体序列化失败".into()))
}

fn build_register_body(
    identity: &DeviceIdentity,
    timestamp: i64,
) -> Result<Vec<u8>, ProtocolError> {
    let header = RegisterHeader {
        display_name: "番茄免费小说".to_string(),
        update_version_code: VERSION_CODE.parse().unwrap_or(0),
        manifest_version_code: VERSION_CODE.parse().unwrap_or(0),
        app_version_minor: VERSION_NAME.to_string(),
        aid: APP_ID.parse().unwrap_or(0),
        channel: CHANNEL.to_string(),
        package: "com.dragon.read".to_string(),
        app_version: VERSION_NAME.to_string(),
        version_code: VERSION_CODE.parse().unwrap_or(0),
        os: "Android".to_string(),
        os_version: DEVICE_OS_VERSION.to_string(),
        os_api: DEVICE_OS_API,
        device_model: DEVICE_MODEL.to_string(),
        device_brand: DEVICE_BRAND.to_string(),
        device_manufacturer: DEVICE_BRAND.to_string(),
        cpu_abi: "arm64-v8a".to_string(),
        language: "zh".to_string(),
        timezone: 8,
        access: "wifi".to_string(),
        region: "CN".to_string(),
        tz_name: "Asia/Shanghai".to_string(),
        tz_offset: 28800,
        cdid: identity.cdid.clone(),
        openudid: identity.openudid.clone(),
        clientudid: identity.clientudid.clone(),
        ipv6_list: Vec::new(),
        sim_serial_number: Vec::new(),
        oaid: OaidHeader {
            req_id: identity.oaid.clone(),
            hw_id_version_code: "0".to_string(),
            take_ms: "6".to_string(),
            is_track_limited: "false".to_string(),
            query_times: "1".to_string(),
            id: identity.oaid.clone(),
            time: timestamp.saturating_sub(200).to_string(),
        },
        oaid_may_support: true,
        req_id: identity.req_id.clone(),
        device_platform: "android".to_string(),
        guest_mode: 0,
        is_system_app: 0,
        sdk_flavor: "china".to_string(),
        device_id: "0".to_string(),
        install_id: "0".to_string(),
    };
    let header = serde_json::to_string(&header)
        .map_err(|_| ProtocolError::Upstream("设备注册 header 序列化失败".into()))?;
    let plain = format!(
        "{{\"magic_tag\":\"ss_app_log\",\"header\":{header},\"_gen_time\":{timestamp}}}"
    );

    let mut encoder = GzBuilder::new()
        .mtime(0)
        .write(Vec::new(), Compression::new(6));
    encoder
        .write_all(plain.as_bytes())
        .map_err(|error| ProtocolError::Upstream(format!("设备注册 gzip 失败: {error}")))?;
    let compressed = encoder
        .finish()
        .map_err(|error| ProtocolError::Upstream(format!("设备注册 gzip 失败: {error}")))?;
    Ok(tt_encrypt(&compressed))
}

#[derive(Serialize)]
struct RegisterHeader {
    display_name: String,
    update_version_code: i64,
    manifest_version_code: i64,
    app_version_minor: String,
    aid: i64,
    channel: String,
    package: String,
    app_version: String,
    version_code: i64,
    os: String,
    os_version: String,
    os_api: i64,
    device_model: String,
    device_brand: String,
    device_manufacturer: String,
    cpu_abi: String,
    language: String,
    timezone: i64,
    access: String,
    region: String,
    tz_name: String,
    tz_offset: i64,
    cdid: String,
    openudid: String,
    clientudid: String,
    ipv6_list: Vec<String>,
    sim_serial_number: Vec<String>,
    oaid: OaidHeader,
    oaid_may_support: bool,
    req_id: String,
    device_platform: String,
    guest_mode: i64,
    is_system_app: i64,
    sdk_flavor: String,
    device_id: String,
    install_id: String,
}

#[derive(Serialize)]
struct OaidHeader {
    req_id: String,
    hw_id_version_code: String,
    take_ms: String,
    is_track_limited: String,
    query_times: String,
    id: String,
    time: String,
}

fn unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn write_private_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    ensure_private_parent(path)?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("fanqie-device");
    let temporary = path.with_file_name(format!(
        ".{file_name}.{}.tmp",
        Uuid::new_v4().simple()
    ));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| {
        let mut file = options.open(&temporary)?;
        file.write_all(data)?;
        file.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600))?;
        }
        if fs::rename(&temporary, path).is_err() {
            // On Windows, rename does not replace an existing destination.
            // Keep the same-directory temporary file and use a best-effort
            // replace.
            fs::remove_file(path)?;
            fs::rename(&temporary, path)?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn ensure_private_parent(path: &Path) -> std::io::Result<()> {
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    if parent.as_os_str().is_empty() {
        return Ok(());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        use std::os::unix::fs::PermissionsExt;
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder.create(parent)?;
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(parent)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn device() -> DeviceInfo {
        DeviceInfo {
            device_id: "7350000000000000001".to_string(),
            install_id: "7350000000000000002".to_string(),
            identity: DeviceIdentity {
                cdid: "cdid".to_string(),
                openudid: "openudid".to_string(),
                clientudid: "clientudid".to_string(),
                oaid: "oaid".to_string(),
                req_id: "req-id".to_string(),
            },
        }
    }

    fn temp_cache_path(label: &str) -> (PathBuf, PathBuf) {
        let directory = std::env::temp_dir().join(format!(
            "fanqie-protocol-{label}-{}",
            Uuid::new_v4().simple()
        ));
        let path = directory.join("device.json");
        (directory, path)
    }

    #[test]
    fn device_pairs_keep_signing_order() {
        let pairs = device_pairs(&device());
        assert_eq!(pairs[0].0, "iid");
        assert_eq!(pairs[1].0, "device_id");
        assert_eq!(pairs[2].0, "ac");
        assert_eq!(pairs.last().unwrap().0, "openudid");
    }

    #[test]
    fn register_header_serializes_in_protocol_order() {
        let body = build_register_body(
            &DeviceIdentity {
                cdid: "cdid".to_string(),
                openudid: "openudid".to_string(),
                clientudid: "clientudid".to_string(),
                oaid: "oaid".to_string(),
                req_id: "req-id".to_string(),
            },
            1_700_000_000_000,
        )
        .unwrap();
        assert!(body.len() > 32);
        assert_eq!(&body[..6], &[0x74, 0x63, 0x05, 0x10, 0x00, 0x00]);
    }

    #[test]
    fn collects_item_nodes_from_keyed_and_list_payloads() {
        let payload = json!({
            "111": {"content": "first", "compressStatus": 1},
            "nested": {"items": [{"item_id": "222", "content": "second"}]}
        });
        let nodes = collect_content_nodes(&payload);
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0].item_id.as_deref(), Some("111"));
        assert_eq!(nodes[1].item_id.as_deref(), Some("222"));
    }

    #[test]
    fn batch_callback_reports_each_batch_with_decrypted_content() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let recorded = calls.clone();
        let callback: AppBatchCallback = Arc::new(move |ids, got| {
            recorded
                .lock()
                .unwrap()
                .push((ids.to_vec(), got.clone()));
        });
        let mut result = HashMap::new();
        let mut missing = Vec::new();
        let first = vec!["1".to_string(), "2".to_string()];
        let first_got = HashMap::from([("1".to_string(), "正文一".to_string())]);
        merge_batch(
            &mut result,
            &first,
            &first_got,
            Some(&callback),
            &mut missing,
        );
        let second = vec!["3".to_string()];
        let second_got = HashMap::from([("3".to_string(), "正文三".to_string())]);
        merge_batch(
            &mut result,
            &second,
            &second_got,
            Some(&callback),
            &mut missing,
        );

        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].0, first);
        assert_eq!(calls[0].1.len(), 1);
        assert_eq!(calls[0].1.get("1").map(String::as_str), Some("正文一"));
        assert_eq!(calls[1].0, second);
        assert_eq!(calls[1].1.get("3").map(String::as_str), Some("正文三"));
        assert_eq!(result.len(), 2);
        assert_eq!(missing, vec!["2".to_string()]);
    }

    #[test]
    fn cache_round_trip_uses_private_file() {
        let (directory, path) = temp_cache_path("cache");
        let api = AppApi::new(path.clone(), Duration::from_secs(1), Duration::from_secs(6))
            .unwrap();
        let state = Session {
            device: Some(device()),
            key: Some("00112233445566778899aabbccddeeff".to_string()),
            key_version: 2,
            ..Session::default()
        };
        api.persist_cache(&state);
        let loaded = read_cache_sync(&path).expect("cache should be readable");
        assert_eq!(loaded.version, 2);
        let debug = format!("{loaded:?}");
        assert!(!debug.contains("00112233445566778899aabbccddeeff"));
        assert!(debug.contains("cdid: \"[redacted]\""));
        assert_eq!(
            loaded.device.as_ref().unwrap().device_id,
            "7350000000000000001"
        );
        assert_eq!(loaded.key_version, 2);
        let _ = fs::remove_dir_all(directory);
    }

    #[cfg(unix)]
    #[test]
    fn cache_and_parent_are_private_on_unix() {
        use std::os::unix::fs::PermissionsExt;

        let directory = std::env::temp_dir().join(format!(
            "fanqie-protocol-cache-dir-{}",
            Uuid::new_v4().simple()
        ));
        let path = directory.join("device.json");
        let api = AppApi::new(path.clone(), Duration::from_secs(1), Duration::from_secs(6))
            .unwrap();
        let state = Session {
            device: Some(device()),
            ..Session::default()
        };
        api.persist_cache(&state);

        let file_mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        let directory_mode = fs::metadata(&directory)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(file_mode, 0o600);
        assert_eq!(directory_mode, 0o700);
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn invalid_cached_key_is_ignored() {
        let (directory, path) = temp_cache_path("cache-invalid");
        let api = AppApi::new(path.clone(), Duration::from_secs(1), Duration::from_secs(6))
            .unwrap();
        let state = Session {
            device: Some(device()),
            key: Some("not-a-key".to_string()),
            ..Session::default()
        };
        api.persist_cache(&state);
        assert!(read_cache_sync(&path).is_none());
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn oversized_cached_file_is_ignored() {
        let (directory, path) = temp_cache_path("cache-oversized");
        fs::create_dir_all(&directory).unwrap();
        fs::write(&path, vec![b'x'; 64 * 1024 + 1]).unwrap();
        assert!(read_cache_sync(&path).is_none());
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn configured_batch_interval_is_exposed() {
        let (directory, path) = temp_cache_path("interval");
        let api = AppApi::new(path, Duration::from_secs(1), Duration::from_secs(1)).unwrap();
        assert_eq!(api.batch_interval(), Duration::from_secs(1));
        assert_eq!(round_delay(api.batch_interval()), Duration::from_secs(8));
        assert_eq!(
            round_delay(Duration::from_secs(10)),
            Duration::from_secs(10)
        );
        let _ = fs::remove_dir_all(directory);
    }

    #[tokio::test]
    async fn zero_rounds_are_rejected() {
        let (directory, path) = temp_cache_path("rounds-zero");
        let api = AppApi::new(path, Duration::from_secs(1), Duration::from_secs(6)).unwrap();
        let error = api
            .fetch_chapters_with_options("book", &["1".to_string()], 0, None)
            .await
            .unwrap_err();
        assert!(matches!(error, ProtocolError::InvalidInput(_)));
        let _ = fs::remove_dir_all(directory);
    }

    #[tokio::test]
    async fn single_round_option_returns_empty_without_network() {
        let (directory, path) = temp_cache_path("rounds-empty");
        let api = AppApi::new(path, Duration::from_secs(1), Duration::from_secs(6)).unwrap();
        let result = api
            .fetch_chapters_with_options("book", &[], 1, None)
            .await
            .unwrap();
        assert!(result.is_empty());
        let _ = fs::remove_dir_all(directory);
    }

    #[tokio::test]
    async fn recovery_backoff_does_not_block_other_calls() {
        let (directory, path) = temp_cache_path("recovery-lock");
        let api = AppApi::new(path, Duration::from_secs(1), Duration::from_secs(6)).unwrap();
        {
            let mut state = api.state.lock().await;
            state.device = Some(device());
            state.key = Some("00112233445566778899AABBCCDDEEFF".to_string());
        }
        {
            let mut results = api.hooks.batch_results.lock().unwrap();
            results.push_back(Err(ProtocolError::EmptyResponse("设备疑似作废".into())));
            results.push_back(Ok(HashMap::from([(
                "preview".to_string(),
                "预览正文".to_string(),
            )])));
        }

        let slow = tokio::spawn({
            let api = api.clone();
            async move {
                api.fetch_chapters_with_options("book-a", &["slow".to_string()], 1, None)
                    .await
            }
        });

        tokio::time::timeout(Duration::from_secs(2), api.hooks.recovery_started.notified())
            .await
            .expect("first call should reach the empty-response backoff");

        let preview = tokio::time::timeout(
            Duration::from_secs(2),
            api.fetch_chapters_with_options("book-b", &["preview".to_string()], 1, None),
        )
        .await
        .expect("preview must not wait for the 15s recovery backoff")
        .expect("preview should complete during the backoff");
        assert_eq!(
            preview.get("preview").map(String::as_str),
            Some("预览正文")
        );
        assert!(!slow.is_finished(), "first call should still be backing off");

        slow.abort();
        let _ = slow.await;
        let _ = fs::remove_dir_all(directory);
    }
}
