//! 正文编辑器 JS 引擎桥接（TipTap vanilla，spike）。
//!
//! JS 侧：`apps/web-rs/js/editor.ts` → esbuild → `dist/assets/nm-engine.js`。
//! 该 IIFE 加载后同步挂 `window.__nmEngine`，Rust 通过 `js_sys::Reflect` 取全局
//! 函数并调用，**不使用** `#[wasm_bindgen(module = ...)]`，因此不需要 import map，
//! 也不要求引擎 bundle 是 ESM。协调者接线时只需在 wasm 之前放：
//!
//! ```html
//! <script src="/assets/nm-engine.js"></script>
//! ```
//!
//! 本模块不接到 `app.rs` / `project.rs`；对外暴露 `EditorHost` 组件。
//!
//! 生命周期：`EditorHost` 用 `NodeRef::on_load` 挂载，在 `on_cleanup` 里
//! `flush() → destroy()`，随后 drop 引擎回调 `Closure`。**不使用 `forget()`**。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use leptos::prelude::*;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::HtmlElement;

// 批注对话框由协调者挂载；接线前其内部符号暂时“未使用”。
#[allow(dead_code)]
pub mod annotation_dialog;
pub mod chapter_diff;
pub mod annotation_layer;
pub mod earmark_dialog;
pub mod find_replace;
pub mod inline_ai;
#[allow(dead_code)]
pub mod page_view;
pub mod selection_menu;

#[allow(unused_imports)]
pub use annotation_dialog::AnnotationDialog;
#[allow(unused_imports)]
pub use chapter_diff::{ChapterDiffButton, ChapterDiffPanel};
#[allow(unused_imports)]
pub use annotation_layer::AnnotationLayer;
#[allow(unused_imports)]
pub use earmark_dialog::EarmarkDialog;
pub use find_replace::FindReplaceBar;
pub use inline_ai::GhostText;
#[allow(unused_imports)]
pub use page_view::{use_page_view, PageView, PageViewToggle};
pub use selection_menu::SelectionMenu;

/// 项目页（协调者接线）写入的当前选中章节 id；批注对话框与选区菜单共用。
pub(crate) const CURRENT_CHAPTER_STORAGE_KEY: &str = "nm:web-rs:current-chapter";

/// 读取 `localStorage` 里的当前章节 id；缺失时返回空串。
pub(crate) fn stored_current_chapter_id() -> String {
    web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|storage| storage.get_item(CURRENT_CHAPTER_STORAGE_KEY).ok().flatten())
        .unwrap_or_default()
}

/// 在 `window` 上派发带 `detail` 的 `CustomEvent`（detail 应为对象 / 数组等）。
///
/// 本模块的 `nm:selection-annotate` / `nm:annotations-changed` 都通过它发出，
/// 保证事件构造方式一致（`detail` 用 `CustomEventInit` 设置）。
pub(crate) fn dispatch_custom_event(event_name: &str, detail: &JsValue) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let init = web_sys::CustomEventInit::new();
    init.set_detail(detail);
    if let Ok(event) = web_sys::CustomEvent::new_with_event_init_dict(event_name, &init) {
        let event: &web_sys::Event = event.unchecked_ref();
        let _ = window.dispatch_event(event);
    }
}

/// 实体集合发生变化（选区建伏笔 / 书角标记等）时派发。
///
/// `detail.kind` 与 [`EntityKind::slug`](crate::features::entities::model::EntityKind::slug)
/// 对齐；实体面板据此只刷新自己那一类，避免整页重载。
pub(crate) fn dispatch_entities_changed(kind: &str) {
    let detail = js_sys::Object::new();
    let _ = js_sys::Reflect::set(
        &detail,
        &JsValue::from_str("kind"),
        &JsValue::from_str(kind),
    );
    dispatch_custom_event("nm:entities-changed", detail.as_ref());
}

/// 当前章节在项目里的 order（1 起）。选区建伏笔 / 书角标记时写 `seedChapter`；
/// 章节列表拉取失败或找不到时回落到 1（与 React 版 `currentChapter?.order ?? 1` 一致）。
pub(crate) async fn chapter_order(project_id: &str, chapter_id: &str) -> i64 {
    crate::features::writing::api::list_chapters(project_id)
        .await
        .ok()
        .and_then(|list| {
            list.into_iter()
                .find(|chapter| chapter.id == chapter_id)
                .map(|chapter| chapter.order)
        })
        .unwrap_or(1)
}

/// 引擎回传的内容变更（与 JS `EditorUpdatePayload` 对应）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorChange {
    pub chapter_id: String,
    pub html: String,
    /// 旧版口径：htmlToText(html).length
    pub text_length: u32,
    pub composing: bool,
    /// 单调递增；协调者可用它丢弃过期更新
    pub revision: u32,
}

/// 引擎回传的选区信息（与 JS `EditorSelectionPayload` 对应；rect 暂不解析）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorSelection {
    /// ProseMirror 文档位置（不是字符串下标）
    pub from: u32,
    pub to: u32,
    pub empty: bool,
    pub text: String,
}

/// 选区在视口中的矩形（对应 JS `EditorSelectionRect`）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SelectionRect {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub width: f64,
    pub height: f64,
}

/// 带 rect 的选区快照（选区气泡菜单用它定位）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditorSelectionSnapshot {
    pub from: u32,
    pub to: u32,
    pub empty: bool,
    pub text: String,
    /// `window.getSelection().getRangeAt(0).getBoundingClientRect()`；
    /// 折叠选区 / 不可测量时为 `None`。
    pub rect: Option<SelectionRect>,
}

/// 内联草稿快照（对应 JS `InlineDraft`）：AI 文本在采纳前只存在于 Decoration。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InlineDraftSnapshot {
    pub id: String,
    /// `ghost` | `insert` | `replace`
    pub kind: String,
    pub from: u32,
    pub to: u32,
    pub text: String,
    /// `streaming` | `ready`
    pub status: String,
}

/// 编辑器按光标 / 选区截取的局部上下文（`getContext`）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EditorContextSnapshot {
    pub before: String,
    pub after: String,
    pub paragraph: String,
}

/// 对 JS `EditorHandle` 的轻量封装。
///
/// 持有 `JsValue`；方法通过 `Reflect` 动态查找。`Drop` 会调用 `destroy()`，
/// JS 侧 destroy 幂等，可安全重复调用。
pub struct EditorHandle {
    js: JsValue,
}

impl EditorHandle {
    fn method(&self, name: &str) -> Result<js_sys::Function, JsValue> {
        let value = js_sys::Reflect::get(&self.js, &JsValue::from_str(name))?;
        value.dyn_into::<js_sys::Function>().map_err(|_| {
            JsValue::from_str(&format!("nm-engine: EditorHandle 缺少方法 {name}"))
        })
    }

    fn call0(&self, name: &str) -> Result<JsValue, JsValue> {
        self.method(name)?.call0(&self.js)
    }

    fn call1(&self, name: &str, a: &JsValue) -> Result<JsValue, JsValue> {
        self.method(name)?.call1(&self.js, a)
    }

    fn call2(&self, name: &str, a: &JsValue, b: &JsValue) -> Result<JsValue, JsValue> {
        self.method(name)?.call2(&self.js, a, b)
    }

    fn call3(
        &self,
        name: &str,
        a: &JsValue,
        b: &JsValue,
        c: &JsValue,
    ) -> Result<JsValue, JsValue> {
        self.method(name)?.call3(&self.js, a, b, c)
    }

    fn call_bool(&self, name: &str) -> bool {
        self.call0(name)
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }

    pub fn get_html(&self) -> String {
        self.call0("getHTML")
            .ok()
            .and_then(|v| v.as_string())
            .unwrap_or_default()
    }

    /// 内容回填。默认 `emit_update = false`（禁止回环）。
    pub fn set_content(&self, html: &str, emit_update: bool) {
        let _ = self.call2(
            "setContent",
            &JsValue::from_str(html),
            &JsValue::from_bool(emit_update),
        );
    }

    pub fn focus(&self) {
        let _ = self.call0("focus");
    }

    pub fn get_word_count(&self) -> u32 {
        self.call0("getWordCount")
            .ok()
            .and_then(|v| v.as_f64())
            .map(|n| n.max(0.0) as u32)
            .unwrap_or(0)
    }

    pub fn is_composing(&self) -> bool {
        self.call0("isComposing")
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }

    /// 在光标处插入纯文本（快捷短语等）。
    pub fn insert_text(&self, text: &str) -> bool {
        self.call1("insertText", &JsValue::from_str(text))
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }

    /// 纯文本正文（Ghost Text 取上下文用）。
    pub fn get_text(&self) -> String {
        self.call0("getText")
            .ok()
            .and_then(|v| v.as_string())
            .unwrap_or_default()
    }

    // ---- 查找替换 ----

    pub fn find_matches(&self, query: &str) -> u32 {
        self.call1("findMatches", &JsValue::from_str(query))
            .ok()
            .and_then(|v| v.as_f64())
            .map(|n| n.max(0.0) as u32)
            .unwrap_or(0)
    }

    /// 返回实际选中的索引；无匹配返回 -1。
    pub fn focus_match(&self, query: &str, index: u32) -> i32 {
        self.call2(
            "focusMatch",
            &JsValue::from_str(query),
            &JsValue::from_f64(index as f64),
        )
        .ok()
        .and_then(|v| v.as_f64())
        .map(|n| n as i32)
        .unwrap_or(-1)
    }

    /// 替换一个或全部匹配，返回替换次数。
    pub fn replace_match(&self, query: &str, replacement: &str, all: bool) -> u32 {
        self.call3(
            "replaceMatch",
            &JsValue::from_str(query),
            &JsValue::from_str(replacement),
            &JsValue::from_bool(all),
        )
        .ok()
        .and_then(|v| v.as_f64())
        .map(|n| n.max(0.0) as u32)
        .unwrap_or(0)
    }

    pub fn clear_search(&self) {
        let _ = self.call0("clearSearch");
    }

    // ---- 批注高亮 ----

    /// 渲染批注区间。`list` 为 JS 数组，元素形如
    /// `{ id, from, to, color, description }`（from/to 是 ProseMirror 位置）。
    pub fn set_annotations(&self, list: &JsValue) {
        let _ = self.call1("setAnnotations", list);
    }

    /// 移除全部批注高亮。
    pub fn clear_annotations(&self) {
        let _ = self.call0("clearAnnotations");
    }

    // ---- 选区格式化 ----

    pub fn toggle_bold(&self) -> bool {
        self.call_bool("toggleBold")
    }

    pub fn toggle_italic(&self) -> bool {
        self.call_bool("toggleItalic")
    }

    pub fn toggle_underline(&self) -> bool {
        self.call_bool("toggleUnderline")
    }

    pub fn toggle_highlight(&self, color: &str) -> bool {
        self.call1("toggleHighlight", &JsValue::from_str(color))
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }

    // ---- 内联草稿（Ghost / 内联续写） ----

    /// 设置 / 替换当前草稿。`kind` 为 `ghost` | `insert` | `replace`。
    pub fn set_inline_draft(
        &self,
        id: &str,
        kind: &str,
        from: u32,
        to: u32,
        text: &str,
        status: &str,
    ) {
        let draft = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&draft, &JsValue::from_str("id"), &JsValue::from_str(id));
        let _ = js_sys::Reflect::set(&draft, &JsValue::from_str("kind"), &JsValue::from_str(kind));
        let _ = js_sys::Reflect::set(&draft, &JsValue::from_str("from"), &JsValue::from_f64(from as f64));
        let _ = js_sys::Reflect::set(&draft, &JsValue::from_str("to"), &JsValue::from_f64(to as f64));
        let _ = js_sys::Reflect::set(&draft, &JsValue::from_str("text"), &JsValue::from_str(text));
        let _ = js_sys::Reflect::set(&draft, &JsValue::from_str("status"), &JsValue::from_str(status));
        let _ = self.call1("setInlineDraft", draft.as_ref());
    }

    pub fn update_inline_draft(&self, id: &str, text: &str, status: &str) -> bool {
        self.call3(
            "updateInlineDraft",
            &JsValue::from_str(id),
            &JsValue::from_str(text),
            &JsValue::from_str(status),
        )
        .ok()
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    }

    pub fn commit_inline_draft(&self, id: Option<&str>) -> bool {
        match id {
            Some(id) => self
                .call1("commitInlineDraft", &JsValue::from_str(id))
                .ok()
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            None => self.call_bool("commitInlineDraft"),
        }
    }

    pub fn clear_inline_draft(&self, id: Option<&str>) {
        match id {
            Some(id) => {
                let _ = self.call1("clearInlineDraft", &JsValue::from_str(id));
            }
            None => {
                let _ = self.call0("clearInlineDraft");
            }
        }
    }

    pub fn get_inline_draft(&self) -> Option<InlineDraftSnapshot> {
        let value = self.call0("getInlineDraft").ok()?;
        if value.is_null() || value.is_undefined() {
            return None;
        }
        Some(InlineDraftSnapshot {
            id: js_get_string(&value, "id"),
            kind: js_get_string(&value, "kind"),
            from: js_get_u32(&value, "from"),
            to: js_get_u32(&value, "to"),
            text: js_get_string(&value, "text"),
            status: js_get_string(&value, "status"),
        })
    }

    pub fn get_context(&self, max_before: u32, max_after: u32) -> EditorContextSnapshot {
        let value = match self.call2(
            "getContext",
            &JsValue::from_f64(max_before as f64),
            &JsValue::from_f64(max_after as f64),
        ) {
            Ok(value) if !value.is_null() && !value.is_undefined() => value,
            _ => return EditorContextSnapshot::default(),
        };
        EditorContextSnapshot {
            before: js_get_string(&value, "before"),
            after: js_get_string(&value, "after"),
            paragraph: js_get_string(&value, "paragraph"),
        }
    }

    // ---- Ghost Text（兼容旧接口，等价于 kind='ghost' 的草稿） ----

    pub fn insert_ghost_text(&self, text: &str) {
        let _ = self.call1("insertGhostText", &JsValue::from_str(text));
    }

    pub fn accept_ghost_text(&self) -> bool {
        self.call_bool("acceptGhostText")
    }

    pub fn clear_ghost_text(&self) {
        let _ = self.call0("clearGhostText");
    }

    pub fn has_ghost_text(&self) -> bool {
        self.call_bool("hasGhostText")
    }

    /// 读取完整选区快照（含视口矩形）。
    pub fn selection_snapshot(&self) -> EditorSelectionSnapshot {
        let value = match self.call0("getSelection") {
            Ok(value) if !value.is_null() && !value.is_undefined() => value,
            _ => return EditorSelectionSnapshot::default(),
        };
        let rect = js_sys::Reflect::get(&value, &JsValue::from_str("rect"))
            .ok()
            .filter(|v| !v.is_null() && !v.is_undefined())
            .map(|v| SelectionRect {
                left: js_get_f64(&v, "left"),
                top: js_get_f64(&v, "top"),
                right: js_get_f64(&v, "right"),
                bottom: js_get_f64(&v, "bottom"),
                width: js_get_f64(&v, "width"),
                height: js_get_f64(&v, "height"),
            });
        EditorSelectionSnapshot {
            from: js_get_u32(&value, "from"),
            to: js_get_u32(&value, "to"),
            empty: js_get_bool(&value, "empty"),
            text: js_get_string(&value, "text"),
            rect,
        }
    }

    pub fn flush(&self) {
        let _ = self.call0("flush");
    }

    pub fn destroy(&self) {
        let _ = self.call0("destroy");
    }
}

impl Drop for EditorHandle {
    fn drop(&mut self) {
        self.destroy();
    }
}

fn engine_namespace() -> Result<JsValue, JsValue> {
    let window = web_sys::window().ok_or_else(|| JsValue::from_str("缺少 window"))?;
    let ns = js_sys::Reflect::get(&window, &JsValue::from_str("__nmEngine"))?;
    if ns.is_undefined() || ns.is_null() {
        return Err(JsValue::from_str(
            "window.__nmEngine 不存在（请先加载 /assets/nm-engine.js）",
        ));
    }
    Ok(ns)
}

fn engine_function(name: &str) -> Result<js_sys::Function, JsValue> {
    let ns = engine_namespace()?;
    let value = js_sys::Reflect::get(&ns, &JsValue::from_str(name))?;
    value
        .dyn_into::<js_sys::Function>()
        .map_err(|_| JsValue::from_str(&format!("window.__nmEngine.{name} 不是函数")))
}

/// 引擎 bundle 是否已加载（供 UI 提前给出降级提示）。
pub fn engine_available() -> bool {
    engine_namespace()
        .and_then(|ns| js_sys::Reflect::get(&ns, &JsValue::from_str("mountEditor")))
        .map(|f| f.is_function())
        .unwrap_or(false)
}

/// 调用 `window.__nmEngine.mountEditor(container, options)`，返回 Rust 句柄。
pub fn mount_editor(container: &HtmlElement, options: JsValue) -> Result<EditorHandle, JsValue> {
    let mount = engine_function("mountEditor")?;
    let container: &JsValue = container.as_ref();
    let js = mount.call2(&JsValue::UNDEFINED, container, &options)?;
    if js.is_undefined() || js.is_null() {
        return Err(JsValue::from_str("mountEditor 返回空句柄"));
    }
    Ok(EditorHandle { js })
}

/// 纯文本 → 段落 HTML；已是 HTML 原样返回。引擎缺失时原样返回。
pub fn normalize_content(raw: &str) -> String {
    engine_function("normalizeContent")
        .and_then(|f| f.call1(&JsValue::UNDEFINED, &JsValue::from_str(raw)))
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_else(|| raw.to_string())
}

/// 旧版字数口径。引擎缺失时返回 0（挂载后由 handle 校正）。
pub fn html_to_text_length(html: &str) -> u32 {
    engine_function("htmlToTextLength")
        .and_then(|f| f.call1(&JsValue::UNDEFINED, &JsValue::from_str(html)))
        .ok()
        .and_then(|v| v.as_f64())
        .map(|n| n.max(0.0) as u32)
        .unwrap_or(0)
}

fn js_get_string(target: &JsValue, key: &str) -> String {
    js_sys::Reflect::get(target, &JsValue::from_str(key))
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_default()
}

fn js_get_f64(target: &JsValue, key: &str) -> f64 {
    js_sys::Reflect::get(target, &JsValue::from_str(key))
        .ok()
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0)
}

fn js_get_u32(target: &JsValue, key: &str) -> u32 {
    js_sys::Reflect::get(target, &JsValue::from_str(key))
        .ok()
        .and_then(|v| v.as_f64())
        .map(|n| n.max(0.0) as u32)
        .unwrap_or(0)
}

fn js_get_bool(target: &JsValue, key: &str) -> bool {
    js_sys::Reflect::get(target, &JsValue::from_str(key))
        .ok()
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

fn js_error_message(err: &JsValue) -> String {
    err.as_string()
        .unwrap_or_else(|| format!("{err:?}"))
}

struct MountedEditor {
    handle: EditorHandle,
    _on_change: Closure<dyn FnMut(JsValue)>,
    _on_selection: Option<Closure<dyn FnMut(JsValue)>>,
    /// 聚焦时把该编辑器标为「活动编辑器」，供查找/气泡/Ghost 组件取句柄。
    _on_focus: Option<Closure<dyn FnMut()>>,
}

/// 文档级事件监听器（主线程 thread_local 持有，Drop 时自动解绑）。
struct DocumentListener {
    target: web_sys::EventTarget,
    event: String,
    callback: Closure<dyn FnMut(web_sys::Event)>,
}

impl Drop for DocumentListener {
    fn drop(&mut self) {
        let _ = self.target.remove_event_listener_with_callback(
            &self.event,
            self.callback.as_ref().unchecked_ref(),
        );
    }
}

/// 注册 `document` 监听器（`selectionchange` 等不保证冒泡到 window 的事件）。
/// 返回 u64 id；组件卸载时用 [`remove_document_listener`] 解绑。
pub(crate) fn add_document_listener(
    event: &str,
    callback: impl Fn(web_sys::Event) + 'static,
) -> Option<u64> {
    let window = web_sys::window()?;
    let document = window.document()?;
    let target: web_sys::EventTarget = document.unchecked_into();
    let callback = Closure::wrap(Box::new(callback) as Box<dyn FnMut(web_sys::Event)>);
    target
        .add_event_listener_with_callback(event, callback.as_ref().unchecked_ref())
        .ok()?;
    let id = NEXT_LISTENER_ID.with(|cell| {
        let id = cell.get();
        cell.set(id.wrapping_add(1));
        id
    });
    DOC_LISTENERS.with(|map| {
        map.borrow_mut().insert(
            id,
            DocumentListener {
                target,
                event: event.to_string(),
                callback,
            },
        );
    });
    Some(id)
}

pub(crate) fn remove_document_listener(id: u64) {
    DOC_LISTENERS.with(|map| {
        let _ = map.borrow_mut().remove(&id);
    });
}

// `EditorHandle` 内含 `JsValue`（!Send/!Sync），而 `on_cleanup` 要求 `Send + Sync`。
// 因此句柄与 Closure 存进主线程 thread_local，组件卸载只按 u32 id 清理
//（与设计稿 §4.3 的 PANEL_MOUNTS 同思路）。不使用 `forget()`。
thread_local! {
    static MOUNTS: RefCell<HashMap<u32, MountedEditor>> = RefCell::new(HashMap::new());
    static NEXT_MOUNT_ID: Cell<u32> = const { Cell::new(1) };
    /// 最近挂载 / 聚焦的编辑器；独立组件（查找条、气泡菜单、Ghost Text）
    /// 通过它拿到句柄，无需把 mount_id 逐层透传。
    static ACTIVE_MOUNT: Cell<Option<u32>> = const { Cell::new(None) };
    /// 文档级监听器（selectionchange 等不冒泡到 window 的事件）。
    /// Closure 是 !Send/!Sync，不能塞进 `on_cleanup`，因此按 u64 id 存主线程表。
    static DOC_LISTENERS: RefCell<HashMap<u64, DocumentListener>> = RefCell::new(HashMap::new());
    static NEXT_LISTENER_ID: Cell<u64> = const { Cell::new(1) };
}

fn next_mount_id() -> u32 {
    NEXT_MOUNT_ID.with(|c| {
        let id = c.get();
        c.set(id.wrapping_add(1));
        id
    })
}

fn register_mount(id: u32, mounted: MountedEditor) {
    MOUNTS.with(|m| {
        m.borrow_mut().insert(id, mounted);
    });
    set_active_mount(id);
}

fn with_mount<R>(id: u32, f: impl FnOnce(&MountedEditor) -> R) -> Option<R> {
    MOUNTS.with(|m| m.borrow().get(&id).map(f))
}

fn set_active_mount(id: u32) {
    ACTIVE_MOUNT.with(|cell| cell.set(Some(id)));
}

fn cleanup_mount(id: u32) {
    ACTIVE_MOUNT.with(|cell| {
        if cell.get() == Some(id) {
            cell.set(None);
        }
    });
    if let Some(editor) = MOUNTS.with(|m| m.borrow_mut().remove(&id)) {
        editor.handle.flush();
        editor.handle.destroy();
        drop(editor); // drop Closure：必须在 JS 引擎 destroy 之后
    }
}

/// 当前活动编辑器句柄（最近挂载 / 聚焦的那个）。
pub(crate) fn with_active_editor<R>(f: impl FnOnce(&EditorHandle) -> R) -> Option<R> {
    let id = ACTIVE_MOUNT.with(|cell| cell.get())?;
    with_mount(id, |mounted| f(&mounted.handle))
}

/// 给「创作助手 / 抽卡」写入正文用：直接往当前活动编辑器插入文本。
///
/// ★ 刻意**不返回** `EditorHandle`：它的 `Drop` 会 destroy 编辑器，
///   一旦调用方持有副本并在作用域结束时 drop，整章编辑器就被销毁了。
///   这里只在闭包里用一次引用，写入后由编辑器自身的 update 回调触发自动保存。
///   编辑器未挂载时返回 `false`。
pub fn insert_into_active_editor(text: &str) -> bool {
    with_active_editor(|handle| handle.insert_text(text)).unwrap_or(false)
}

/// 活动编辑器的完整选区快照（含 rect）。
pub(crate) fn active_selection_snapshot() -> Option<EditorSelectionSnapshot> {
    with_active_editor(|handle| handle.selection_snapshot())
}

/// 当前活动编辑器是否有非空选区。
pub(crate) fn editor_has_focus() -> bool {
    web_sys::window()
        .and_then(|w| w.document())
        .and_then(|doc| doc.query_selector(".ProseMirror:focus").ok().flatten())
        .is_some()
}

/// 焦点是否在输入框里（查找条 / 表单），用于避免选区气泡菜单误弹。
pub(crate) fn focus_in_input() -> bool {
    web_sys::window()
        .and_then(|w| w.document())
        .and_then(|doc| {
            doc.query_selector("input:focus, textarea:focus, select:focus")
                .ok()
                .flatten()
        })
        .is_some()
}

/// 查找条是否打开（由 `FindReplaceBar` 在 documentElement 上打标记）。
pub(crate) fn find_bar_open() -> bool {
    web_sys::window()
        .and_then(|w| w.document())
        .and_then(|doc| doc.document_element())
        .and_then(|root| root.get_attribute("data-nm-find-open"))
        .is_some()
}

/// 简易异步 sleep（setTimeout → Promise），用于停顿防抖。
pub(crate) async fn sleep_ms(ms: i32) {
    let promise = js_sys::Promise::new(&mut |resolve, _reject| {
        if let Some(window) = web_sys::window() {
            let _ = window
                .set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

/// 正文编辑器宿主：一个可滚动 div + 字数显示。
///
/// - `content`：章节 HTML 的真源；外部 `set` 后通过 `setContent(..., false)` 回填。
/// - `on_change`：防抖后的内容变更；同时把 `content` 更新为最新 HTML。
/// - `on_selection`：选区变化（可选）。
/// - 卸载时保证 `flush() → destroy()`；不调用 `forget()`。
#[component]
pub fn EditorHost(
    content: RwSignal<String>,
    #[prop(optional)] chapter_id: Option<String>,
    #[prop(optional)] on_change: Option<Callback<EditorChange>>,
    #[prop(optional)] on_selection: Option<Callback<EditorSelection>>,
    #[prop(optional)] placeholder: Option<String>,
    #[prop(default = true)] editable: bool,
    #[prop(default = 120)] update_debounce_ms: u32,
) -> impl IntoView {
    let chapter_id = chapter_id.unwrap_or_default();
    let host = NodeRef::<leptos::html::Div>::new();
    let error = RwSignal::new(None::<String>);
    let word_count = RwSignal::new(0u32);

    let mount_id = next_mount_id();
    // 记录最近一次来自 JS 的 HTML，避免 onChange → content.set → setContent 回环。
    let last_from_js: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));

    // ---- 挂载 / 销毁 ----
    {
        let last_from_js = Rc::clone(&last_from_js);
        let chapter_id = chapter_id.clone();
        let placeholder = placeholder.clone();
        let on_change_cb = on_change.clone();
        let on_selection_cb = on_selection.clone();

        host.on_load(move |el| {
            if !engine_available() {
                error.set(Some(
                    "编辑器引擎未加载：请先引入 /assets/nm-engine.js".to_string(),
                ));
                return;
            }

            let options = js_sys::Object::new();
            let set = |key: &str, value: &JsValue| {
                let _ = js_sys::Reflect::set(&options, &JsValue::from_str(key), value);
            };
            set("chapterId", &JsValue::from_str(&chapter_id));
            set(
                "content",
                &JsValue::from_str(&content.get_untracked()),
            );
            set("editable", &JsValue::from_bool(editable));
            set(
                "updateDebounceMs",
                &JsValue::from_f64(update_debounce_ms as f64),
            );
            if let Some(p) = placeholder.as_deref() {
                set("placeholder", &JsValue::from_str(p));
            }

            let on_change_closure = Closure::<dyn FnMut(JsValue)>::new({
                let last_from_js = Rc::clone(&last_from_js);
                let cb = on_change_cb.clone();
                move |payload: JsValue| {
                    let html = js_get_string(&payload, "html");
                    let text_length = js_get_u32(&payload, "textLength");
                    let composing = js_get_bool(&payload, "composing");
                    let revision = js_get_u32(&payload, "revision");
                    let chapter_id = js_get_string(&payload, "chapterId");

                    *last_from_js.borrow_mut() = Some(html.clone());
                    word_count.set(text_length);
                    content.set(html.clone());

                    if let Some(cb) = cb.clone() {
                        cb.run(EditorChange {
                            chapter_id,
                            html,
                            text_length,
                            composing,
                            revision,
                        });
                    }
                }
            });
            let _ = js_sys::Reflect::set(
                &options,
                &JsValue::from_str("onChange"),
                on_change_closure.as_ref().unchecked_ref(),
            );

            let on_selection_closure = on_selection_cb.map(|cb| {
                Closure::<dyn FnMut(JsValue)>::new(move |payload: JsValue| {
                    cb.run(EditorSelection {
                        from: js_get_u32(&payload, "from"),
                        to: js_get_u32(&payload, "to"),
                        empty: js_get_bool(&payload, "empty"),
                        text: js_get_string(&payload, "text"),
                    });
                })
            });
            if let Some(closure) = &on_selection_closure {
                let _ = js_sys::Reflect::set(
                    &options,
                    &JsValue::from_str("onSelection"),
                    closure.as_ref().unchecked_ref(),
                );
            }

            // 聚焦时把该编辑器标为活动编辑器（多分屏时供独立浮层取句柄）。
            let on_focus_closure = Closure::<dyn FnMut()>::new(move || set_active_mount(mount_id));
            let _ = js_sys::Reflect::set(
                &options,
                &JsValue::from_str("onFocus"),
                on_focus_closure.as_ref().unchecked_ref(),
            );

            let container: &HtmlElement = el.unchecked_ref();
            match mount_editor(container, options.into()) {
                Ok(handle) => {
                    word_count.set(handle.get_word_count());
                    error.set(None);
                    register_mount(
                        mount_id,
                        MountedEditor {
                            handle,
                            _on_change: on_change_closure,
                            _on_selection: on_selection_closure,
                            _on_focus: Some(on_focus_closure),
                        },
                    );
                }
                Err(err) => {
                    error.set(Some(format!("编辑器挂载失败：{}", js_error_message(&err))));
                }
            }
        });
    }

    // ---- 外部 content → JS ----
    {
        let last_from_js = Rc::clone(&last_from_js);
        Effect::new(move |_| {
            let html = content.get();
            let _ = with_mount(mount_id, |editor| {
                if editor.handle.is_composing() {
                    return;
                }
                if last_from_js.borrow().as_deref() == Some(html.as_str()) {
                    return;
                }
                editor.handle.set_content(&html, false);
                // 外部切章后同步字数显示（setContent 不回传 update）。
                word_count.set(editor.handle.get_word_count());
            });
        });
    }

    // ---- 卸载：先 flush 再 destroy，最后 drop Closure ----
    // 只捕获 u32（Send + Sync），句柄保存在主线程 thread_local 中。
    on_cleanup(move || cleanup_mount(mount_id));

    view! {
        <div class="nm-editor-panel flex h-full min-h-0 flex-col">
            // 标题下的字数统计已移除（字数统一看底部状态栏），这里只留错误提示，
            // 没有错误时不占一条 meta 行的高度。
            <Show when=move || error.get().is_some()>
                <div class="nm-editor-meta flex items-center justify-end gap-2 px-2 py-1 text-xs">
                    <span class="nm-editor-error text-red-500">
                        {move || error.get().unwrap_or_default()}
                    </span>
                </div>
            </Show>
            <div
                node_ref=host
                class="nm-editor-host flex-1 overflow-y-auto"
                style="min-height: 0;"
            ></div>
        </div>
    }
}
