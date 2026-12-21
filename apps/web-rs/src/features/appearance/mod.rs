//! 外观扩展：自定义背景图 + 完成提示音。
//!
//! 两项都只落 localStorage（与主题、字体同一套「本机偏好」口径），不经过服务端：
//!
//! | 项 | 键 | 值 |
//! |---|---|---|
//! | 背景图 | `novelmuse:wallpaper` | `{image: dataURL, blur: 0-20, dim: 0-80, enabled: bool}` |
//! | 提示音 | `novelmuse:sound` | `{src: dataURL 或空串, enabled: bool}` |
//!
//! ## 背景图
//! 上传的图片读成 data URL 存 localStorage（上限约 4MB，图片过大时明确报错，
//! 不做静默降级）。渲染用一个固定在 `<body>` 最前面的 `.nm-wallpaper` 层：
//! 既有设计里 `html/body` 是透明的，所以这层天然能透出来，不需要改主题变量。
//!
//! ## 提示音
//! 「完成提示音」在 AI 对话流结束时播放。默认是**内置合成音**（Web Audio 振荡器），
//! 不依赖任何音频文件；用户可以上传自己的音频替换。

use std::cell::RefCell;
use std::rc::Rc;

pub mod sections;

pub use sections::{SoundSection, WallpaperSection};

use serde::{Deserialize, Serialize};
use wasm_bindgen::{JsCast, JsValue};

pub const WALLPAPER_KEY: &str = "novelmuse:wallpaper";
pub const SOUND_KEY: &str = "novelmuse:sound";

/// localStorage 单键上限（浏览器普遍 5MB；留余量给其它键）。
const MAX_DATA_URL_BYTES: usize = 4 * 1024 * 1024;

// ============================================================
// 背景图
// ============================================================

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Wallpaper {
    /// data URL；空串表示未设置。
    pub image: String,
    /// 模糊半径（px），0–20。
    pub blur: u32,
    /// 暗色遮罩强度（0–80，百分比）。
    pub dim: u32,
    pub enabled: bool,
}

impl Default for Wallpaper {
    fn default() -> Self {
        Self {
            image: String::new(),
            blur: 4,
            dim: 20,
            enabled: false,
        }
    }
}

impl Wallpaper {
    fn normalized(mut self) -> Self {
        self.blur = self.blur.min(20);
        self.dim = self.dim.min(80);
        self.enabled = self.enabled && !self.image.is_empty();
        self
    }
}

pub fn read_wallpaper() -> Wallpaper {
    let Some(raw) = storage_get(WALLPAPER_KEY) else {
        return Wallpaper::default();
    };
    serde_json::from_str::<Wallpaper>(&raw)
        .map(Wallpaper::normalized)
        .unwrap_or_default()
}

pub fn write_wallpaper(wallpaper: &Wallpaper) {
    let normalized = wallpaper.clone().normalized();
    if let Ok(json) = serde_json::to_string(&normalized) {
        storage_set(WALLPAPER_KEY, &json);
    }
    apply_wallpaper(&normalized);
}

/// 把背景图应用到 `.nm-wallpaper` 层（不存在则创建）。
pub fn apply_wallpaper(wallpaper: &Wallpaper) {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let Some(body) = document.body() else { return };

    let layer = match document.get_element_by_id("nm-wallpaper") {
        Some(element) => element,
        None => {
            let Ok(element) = document.create_element("div") else {
                return;
            };
            let _ = element.set_attribute("id", "nm-wallpaper");
            let _ = element.set_attribute("aria-hidden", "true");
            let _ = body.insert_before(&element, body.first_child().as_ref());
            element
        }
    };

    let Some(html) = layer.dyn_ref::<web_sys::HtmlElement>() else {
        return;
    };
    let style = html.style();
    if !wallpaper.enabled || wallpaper.image.is_empty() {
        let _ = style.set_property("display", "none");
        let _ = style.set_property("background-image", "none");
        return;
    }
    let _ = style.set_property("display", "block");
    let _ = style.set_property(
        "background-image",
        &format!("url(\"{}\")", wallpaper.image.replace('"', "%22")),
    );
    let _ = style.set_property("filter", &format!("blur({}px)", wallpaper.blur));
    let _ = style.set_property(
        "background-color",
        &format!("rgba(0,0,0,{})", wallpaper.dim as f64 / 100.0),
    );
    let _ = style.set_property("background-blend-mode", "multiply");
}

/// 启动时应用已保存的背景（与字体一样，进页面就要生效）。
pub fn apply_saved_wallpaper() {
    apply_wallpaper(&read_wallpaper());
}

// ============================================================
// 提示音
// ============================================================

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SoundPrefs {
    /// 自定义音频 data URL；空串 = 用内置合成音。
    pub src: String,
    pub enabled: bool,
}

impl Default for SoundPrefs {
    fn default() -> Self {
        Self {
            src: String::new(),
            enabled: true,
        }
    }
}

pub fn read_sound() -> SoundPrefs {
    let Some(raw) = storage_get(SOUND_KEY) else {
        return SoundPrefs::default();
    };
    serde_json::from_str::<SoundPrefs>(&raw).unwrap_or_default()
}

pub fn write_sound(prefs: &SoundPrefs) {
    if let Ok(json) = serde_json::to_string(prefs) {
        storage_set(SOUND_KEY, &json);
    }
}

/// 播放完成提示音（AI 对话流结束时调用）。
///
/// 自定义音频用 `new Audio(src)`（CSP 允许 `data:`）；内置音用 Web Audio
/// 合成一段短促的双音（C5 → E♭5），不依赖任何资源文件。
pub fn play_done_sound() {
    let prefs = read_sound();
    if !prefs.enabled {
        return;
    }
    if !prefs.src.is_empty() {
        play_custom_audio(&prefs.src);
        return;
    }
    play_builtin_chime();
}

fn play_custom_audio(src: &str) {
    let Some(window) = web_sys::window() else { return };
    let Ok(ctor) = js_sys::Reflect::get(&window, &"Audio".into()) else {
        return;
    };
    let Ok(ctor) = ctor.dyn_into::<js_sys::Function>() else {
        return;
    };
    let Ok(audio) = ctor.call0(&window) else { return };
    let _ = js_sys::Reflect::set(&audio, &"src".into(), &src.into());
    let _ = js_sys::Reflect::set(&audio, &"volume".into(), &0.6f64.into());
    if let Ok(play) = js_sys::Reflect::get(&audio, &"play".into()) {
        if let Some(play) = play.dyn_ref::<js_sys::Function>() {
            let _ = play.call0(&audio);
        }
    }
}

/// 内置双音（C5 → E♭5），约 220ms。
fn play_builtin_chime() {
    let Some(window) = web_sys::window() else { return };
    let ctor = js_sys::Reflect::get(&window, &"AudioContext".into()).or_else(|_| {
        js_sys::Reflect::get(&window, &"webkitAudioContext".into())
    });
    let Ok(ctor) = ctor else { return };
    let Ok(ctor) = ctor.dyn_into::<js_sys::Function>() else {
        return;
    };
    let Ok(context) = ctor.call0(&window) else {
        return;
    };
    let _ = schedule_tone(&context, 523.25, 0.0);
    let _ = schedule_tone(&context, 622.25, 0.09);
    // 单次提示音不值得常驻一个音频上下文。
    if let Ok(close) = js_sys::Reflect::get(&context, &"close".into()) {
        if let Some(close) = close.dyn_ref::<js_sys::Function>() {
            let _ = close.call0(&context);
        }
    }
}

fn schedule_tone(context: &JsValue, frequency: f64, delay: f64) -> Result<(), JsValue> {
    let call0 = |name: &str| -> Result<JsValue, JsValue> {
        js_sys::Reflect::get(context, &name.into())?
            .dyn_into::<js_sys::Function>()?
            .call0(context)
    };
    let oscillator = call0("createOscillator")?;
    let gain = call0("createGain")?;
    let _ = js_sys::Reflect::set(&oscillator, &"type".into(), &"sine".into());
    set_param(&oscillator, "frequency", frequency)?;
    set_param(&gain, "gain", 0.12)?;
    js_sys::Reflect::get(&oscillator, &"connect".into())?
        .dyn_into::<js_sys::Function>()?
        .call1(&oscillator, &gain)?;
    let destination = js_sys::Reflect::get(context, &"destination".into())?;
    js_sys::Reflect::get(&gain, &"connect".into())?
        .dyn_into::<js_sys::Function>()?
        .call1(&gain, &destination)?;
    let start = js_sys::Reflect::get(&oscillator, &"start".into())?.dyn_into::<js_sys::Function>()?;
    let stop = js_sys::Reflect::get(&oscillator, &"stop".into())?.dyn_into::<js_sys::Function>()?;
    let now = js_sys::Reflect::get(context, &"currentTime".into())?
        .as_f64()
        .unwrap_or(0.0);
    start.call1(&oscillator, &(now + delay).into())?;
    stop.call1(&oscillator, &(now + delay + 0.18).into())?;
    Ok(())
}

fn set_param(target: &JsValue, key: &str, value: f64) -> Result<(), JsValue> {
    let param = js_sys::Reflect::get(target, &key.into())?;
    js_sys::Reflect::set(&param, &"value".into(), &value.into())?;
    Ok(())
}

// ============================================================
// 文件读取（上传背景图 / 提示音共用）
// ============================================================

/// 把 `<input type="file">` 选中的文件读成 data URL。
///
/// `expect_prefix` 是 MIME 前缀（`image/`、`audio/`）；用户可以从「所有文件」
/// 里硬选一个，所以这里再兜一次类型校验，报错要能看懂。
pub fn read_file_as_data_url(
    file: &web_sys::File,
    expect_prefix: &str,
    on_done: impl FnOnce(Result<String, String>) + 'static,
) {
    let mime = file.type_();
    if !mime.starts_with(expect_prefix) {
        on_done(Err(format!(
            "文件类型不支持（需要 {expect_prefix}*，实际是 {}）",
            if mime.is_empty() { "未知" } else { &mime }
        )));
        return;
    }
    if file.size() > MAX_DATA_URL_BYTES as f64 {
        on_done(Err(format!(
            "文件过大（上限 {} MB）",
            MAX_DATA_URL_BYTES / 1024 / 1024
        )));
        return;
    }
    let Some(window) = web_sys::window() else {
        on_done(Err("没有 window".into()));
        return;
    };
    let Ok(reader_ctor) = js_sys::Reflect::get(&window, &"FileReader".into()) else {
        on_done(Err("浏览器不支持 FileReader".into()));
        return;
    };
    let Ok(reader_ctor) = reader_ctor.dyn_into::<js_sys::Function>() else {
        on_done(Err("FileReader 不可构造".into()));
        return;
    };
    // FileReader 必须用 `new` 构造；`Function::call0` 等价于普通调用，会抛 Illegal constructor。
    let Ok(reader) = js_sys::Reflect::construct(&reader_ctor, &js_sys::Array::new()) else {
        on_done(Err("无法创建 FileReader".into()));
        return;
    };

    let slot: Rc<RefCell<Option<Box<dyn FnOnce(Result<String, String>)>>>> =
        Rc::new(RefCell::new(Some(Box::new(on_done))));

    let slot_load = Rc::clone(&slot);
    let reader_load = reader.clone();
    let on_load = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || {
        let result = js_sys::Reflect::get(&reader_load, &"result".into())
            .ok()
            .and_then(|value| value.as_string());
        if let Some(callback) = slot_load.borrow_mut().take() {
            match result {
                Some(data) => callback(Ok(data)),
                None => callback(Err("读取文件失败".into())),
            }
        }
    });
    let _ = js_sys::Reflect::set(&reader, &"onload".into(), on_load.as_ref().unchecked_ref());
    on_load.forget();

    let slot_error = Rc::clone(&slot);
    let on_error = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || {
        if let Some(callback) = slot_error.borrow_mut().take() {
            callback(Err("读取文件失败".into()));
        }
    });
    let _ = js_sys::Reflect::set(&reader, &"onerror".into(), on_error.as_ref().unchecked_ref());
    on_error.forget();

    if let Ok(read) = js_sys::Reflect::get(&reader, &"readAsDataURL".into()) {
        if let Some(read) = read.dyn_ref::<js_sys::Function>() {
            let _ = read.call1(&reader, file);
        }
    }
}

/// 从 `change` 事件里取出第一个选中的文件。
pub fn selected_file(event: &web_sys::Event) -> Option<web_sys::File> {
    let input = event
        .target()?
        .dyn_into::<web_sys::HtmlInputElement>()
        .ok()?;
    input.files()?.get(0)
}

// ============================================================
// localStorage 基础（与 settings::storage 同口径，单独一份避免跨模块依赖）
// ============================================================

fn storage_get(key: &str) -> Option<String> {
    web_sys::window()?
        .local_storage()
        .ok()
        .flatten()?
        .get_item(key)
        .ok()
        .flatten()
}

fn storage_set(key: &str, value: &str) {
    if let Some(storage) = web_sys::window().and_then(|window| window.local_storage().ok().flatten()) {
        let _ = storage.set_item(key, value);
    }
}
