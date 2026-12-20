//! 停靠布局宿主（dockview-core 的 Rust 桥）。
//!
//! JS 侧见 `apps/web-rs/js/dock.ts`：`window.__nmEngine.createDock(element, options)`。
//! 本文件负责：
//! - 把面板清单交给 JS；
//! - 在 `init(panelId, element)` 回调里用 Leptos `mount_to` 挂载内容；
//! - 在 `dispose(panelId)` 回调里 drop `UnmountHandle`（**不 forget**）；
//! - 布局 JSON 持久化到 localStorage，下次挂载恢复。
//!
//! 关键约束（与编辑器桥一致）：JS 回调进入 Rust 时没有 current Owner，
//! 必须先在挂载时捕获 `Owner`，再 `owner.with(|| mount_to(...))`；
//! 句柄是 JS 对象，不能放信号，统一存 thread_local。

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use leptos::mount::mount_to;
use leptos::prelude::*;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};

/// 面板规格：`key` 唯一，`title` 是标签文字。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelSpec {
    pub key: String,
    pub title: String,
}

impl PanelSpec {
    pub fn new(key: impl Into<String>, title: impl Into<String>) -> Self {
        Self { key: key.into(), title: title.into() }
    }
}

struct Mounted {
    // mount_to 返回的泛型句柄；这里只关心 Drop 时卸载，故用 impl 泛型擦除。
    handle: Box<dyn std::any::Any>,
}

thread_local! {
    /// panel key → 已挂载的 Leptos 子树。
    static MOUNTS: RefCell<HashMap<String, Mounted>> = RefCell::new(HashMap::new());
    /// 当前 dock 实例（同一时刻只允许一个）。
    static DOCK: RefCell<Option<DockInstance>> = RefCell::new(None);
    /// 回调闭包必须活到 dock 销毁。
    static CLOSURES: RefCell<Closures> = RefCell::new(Closures::default());
}

struct DockInstance {
    handle: JsValue,
}

#[derive(Default)]
struct Closures {
    init: Option<Closure<dyn FnMut(JsValue, JsValue)>>,
    dispose: Option<Closure<dyn FnMut(JsValue)>>,
    layout: Option<Closure<dyn FnMut(JsValue)>>,
    panels: Option<Closure<dyn FnMut(JsValue, JsValue)>>,
}

fn unmount_panel(key: &str) {
    if let Some(mounted) = MOUNTS.with(|map| map.borrow_mut().remove(key)) {
        drop(mounted.handle);
    }
}

fn unmount_all() {
    MOUNTS.with(|map| {
        for (_, mounted) in map.borrow_mut().drain() {
            drop(mounted.handle);
        }
    });
}

fn storage_key(key: &str) -> String {
    format!("nm:web-rs:dock:{key}")
}

fn load_layout(key: &str) -> Option<JsValue> {
    let raw = web_sys::window()?
        .local_storage()
        .ok()
        .flatten()?
        .get_item(&storage_key(key))
        .ok()
        .flatten()?;
    js_sys::JSON::parse(&raw).ok()
}

fn save_layout(key: &str, json: &JsValue) {
    let Ok(text) = js_sys::JSON::stringify(json) else { return };
    let Some(text) = text.as_string() else { return };
    if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        let _ = storage.set_item(&storage_key(key), &text);
    }
}

/// 打开（或聚焦）指定面板。供壳层页签/命令面板调用。
pub fn open_panel(key: &str) {
    DOCK.with(|slot| {
        let handle = match slot.borrow().as_ref() {
            Some(instance) => instance.handle.clone(),
            None => return,
        };
        let Ok(open) = js_sys::Reflect::get(&handle, &JsValue::from_str("openPanel"))
        else {
            return;
        };
        if let Some(open) = open.dyn_ref::<js_sys::Function>() {
            let _ = open.call1(&handle, &JsValue::from_str(key));
        }
    });
}

/// 关闭指定面板（活动栏再次点击已聚焦的面板时收起）。供壳层调用。
pub fn close_panel(key: &str) {
    DOCK.with(|slot| {
        let handle = match slot.borrow().as_ref() {
            Some(instance) => instance.handle.clone(),
            None => return,
        };
        let Ok(close) = js_sys::Reflect::get(&handle, &JsValue::from_str("closePanel"))
        else {
            return;
        };
        if let Some(close) = close.dyn_ref::<js_sys::Function>() {
            let _ = close.call1(&handle, &JsValue::from_str(key));
        }
    });
}

/// 更新面板标签标题（章节名变化时调用）。
pub fn set_panel_title(key: &str, title: &str) {
    DOCK.with(|slot| {
        let handle = match slot.borrow().as_ref() {
            Some(instance) => instance.handle.clone(),
            None => return,
        };
        let Ok(set_title) = js_sys::Reflect::get(&handle, &JsValue::from_str("setTitle")) else {
            return;
        };
        let Some(set_title) = set_title.dyn_ref::<js_sys::Function>() else { return };
        let _ = set_title.call2(&handle, &JsValue::from_str(key), &JsValue::from_str(title));
    });
}

/// 当前已打开的面板 key（用于页签高亮）。
pub fn is_panel_open(key: &str) -> bool {
    DOCK.with(|slot| {
        let handle = match slot.borrow().as_ref() {
            Some(instance) => instance.handle.clone(),
            None => return false,
        };
        let Ok(get) = js_sys::Reflect::get(&handle, &JsValue::from_str("getLayout"))
        else {
            return false;
        };
        let Some(get) = get.dyn_ref::<js_sys::Function>() else { return false };
        let Ok(layout) = get.call0(&handle) else { return false };
        let Ok(text) = js_sys::JSON::stringify(&layout) else { return false };
        text.as_string()
            .map(|text| text.contains(&format!("\"{key}\"")))
            .unwrap_or(false)
    })
}

fn engine() -> Option<JsValue> {
    let engine = js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str("__nmEngine")).ok()?;
    if engine.is_undefined() || engine.is_null() {
        None
    } else {
        Some(engine)
    }
}

/// 停靠宿主组件。
///
/// `render`：给定 panel key 与挂载点，返回该面板的视图；每个面板挂载时调用一次。
#[component]
pub fn DockHost(
    /// localStorage 后缀，区分不同项目/页面。
    #[prop(into)] storage_key: String,
    panels: Vec<PanelSpec>,
    /// 首次挂载就打开的面板 key（其余通过侧栏按钮按需打开）。
    #[prop(optional)] initial: Option<Vec<String>>,
    /// 已打开面板集合 / 活动面板变化时回调（活动栏据此同步开关态与高亮）。
    #[prop(optional)] on_panels_change: Option<Callback<(Vec<String>, Option<String>)>>,
    /// 面板渲染器。用 Rc 而非 Callback：回调在 JS→Rust 边界内同步执行，
    /// 且需要捕获 LocalResource 等非 Send 状态。
    render: Rc<dyn Fn(String, web_sys::HtmlElement) -> AnyView>,
) -> impl IntoView {
    let container = NodeRef::<leptos::html::Div>::new();
    let error = RwSignal::new(None::<String>);
    let storage = StoredValue::new(storage_key);
    let specs = StoredValue::new(panels);
    let started = StoredValue::new(false);
    let initial = StoredValue::new(initial);

    container.on_load(move |element| {
        if started.get_value() {
            return;
        }
        started.set_value(true);

        let Some(engine) = engine() else {
            error.set(Some("停靠引擎未加载（/assets/nm-engine.js）".into()));
            return;
        };
        let create = js_sys::Reflect::get(&engine, &JsValue::from_str("createDock"))
            .ok()
            .and_then(|v| v.dyn_into::<js_sys::Function>().ok());
        let Some(create) = create else {
            error.set(Some("引擎缺少 createDock".into()));
            return;
        };

        let owner = Owner::current();
        let options = js_sys::Object::new();
        let set = |key: &str, value: &JsValue| {
            let _ = js_sys::Reflect::set(&options, &JsValue::from_str(key), value);
        };

        // 面板清单
        let list = js_sys::Array::new();
        for spec in specs.get_value() {
            let item = js_sys::Object::new();
            let _ =
                js_sys::Reflect::set(&item, &JsValue::from_str("id"), &JsValue::from_str(&spec.key));
            let _ = js_sys::Reflect::set(
                &item,
                &JsValue::from_str("title"),
                &JsValue::from_str(&spec.title),
            );
            list.push(&item);
        }
        set("panels", &list);

        let initial_js = js_sys::Array::new();
        for key in initial.get_value().unwrap_or_default() {
            initial_js.push(&JsValue::from_str(&key));
        }
        set("initial", &initial_js);

        // init：JS → Rust 挂载
        let init = Closure::<dyn FnMut(JsValue, JsValue)>::new({
            let render = Rc::clone(&render);
            let owner = owner.clone();
            move |panel: JsValue, element: JsValue| {
                let Some(key) = panel.as_string() else { return };
                let Ok(element) = element.dyn_into::<web_sys::HtmlElement>() else { return };
                // 同一 key 重复 init（dockview 复用组件）时先释放旧子树。
                unmount_panel(&key);
                let Some(owner) = &owner else { return };
                // 每次调用都重新 clone：mount_to 的 FnOnce 会 move 掉捕获值，
                // 若直接 move 外层捕获，外层闭包就退化成 FnOnce。
                let render_for_view = Rc::clone(&render);
                let key_for_render = key.clone();
                let element_for_view = element.clone();
                let handle = owner.with(|| {
                    mount_to(element, move || {
                        render_for_view(key_for_render.clone(), element_for_view.clone())
                    })
                });
                MOUNTS.with(|map| {
                    map.borrow_mut().insert(key, Mounted { handle: Box::new(handle) });
                });
            }
        });
        set("init", init.as_ref().unchecked_ref());

        // dispose：卸载 Leptos 子树
        let dispose = Closure::<dyn FnMut(JsValue)>::new(move |panel: JsValue| {
            if let Some(key) = panel.as_string() {
                unmount_panel(&key);
            }
        });
        set("dispose", dispose.as_ref().unchecked_ref());

        // 布局持久化
        let storage_for_layout = storage.get_value();
        let layout = Closure::<dyn FnMut(JsValue)>::new(move |json: JsValue| {
            save_layout(&storage_for_layout, &json);
        });
        set("onLayoutChange", layout.as_ref().unchecked_ref());

        // 面板开合 / 活动面板同步：open_keys 与 active_key 以 dockview 的真实布局为准。
        let panels = Closure::<dyn FnMut(JsValue, JsValue)>::new(move |open_js: JsValue, active_js: JsValue| {
            let open: Vec<String> = js_sys::Array::from(&open_js)
                .iter()
                .filter_map(|value| value.as_string())
                .collect();
            let active = active_js.as_string();
            if let Some(callback) = on_panels_change {
                callback.run((open, active));
            }
        });
        set("onPanelsChange", panels.as_ref().unchecked_ref());

        if let Some(saved) = load_layout(&storage.get_value()) {
            set("layout", &saved);
        }

        let element_js: &JsValue = element.as_ref();
        match create.call2(&engine, element_js, &options) {
            Ok(handle) => {
                DOCK.with(|slot| *slot.borrow_mut() = Some(DockInstance { handle }));
                CLOSURES.with(|slot| {
                    let mut slot = slot.borrow_mut();
                    slot.init = Some(init);
                    slot.dispose = Some(dispose);
                    slot.layout = Some(layout);
                    slot.panels = Some(panels);
                });
                error.set(None);
            }
            Err(err) => error.set(Some(format!("停靠初始化失败: {err:?}"))),
        }
    });

    on_cleanup(move || {
        // 先释放全部 Leptos 子树，再销毁 dock。
        unmount_all();
        if let Some(instance) = DOCK.with(|slot| slot.borrow_mut().take()) {
            if let Ok(dispose) =
                js_sys::Reflect::get(&instance.handle, &JsValue::from_str("dispose"))
            {
                if let Some(dispose) = dispose.dyn_ref::<js_sys::Function>() {
                    let _ = dispose.call0(&instance.handle);
                }
            }
        }
        CLOSURES.with(|slot| {
            let mut slot = slot.borrow_mut();
            slot.init = None;
            slot.dispose = None;
            slot.layout = None;
            slot.panels = None;
        });
    });

    view! {
        <div class="flex h-full min-h-0 flex-col">
            <Show when=move || error.get().is_some()>
                <div class="border-b border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive">
                    {move || error.get().unwrap_or_default()}
                </div>
            </Show>
            <div node_ref=container class="min-h-0 flex-1"></div>
        </div>
    }
}
