//! 新手引导：聚光灯式分步导览，把书架与创作台的功能逐条介绍一遍。
//!
//! 结构
//! ----
//! - [`TourHost`] 挂在应用根部（`app.rs`），渲染遮罩 + 镂空高亮 + 提示卡；
//! - 步骤是静态表（[`Step`]），每步给出若干候选选择器，取第一个**可见**的
//!   （`width/height > 1`）元素作为锚点 —— 窄屏下搜索框折叠成图标时，
//!   候选表里的 `.bs-search-toggle` 会自动接替；
//! - 元素不存在 / 不可见则自动跳过该步，不会卡住。
//!
//! 触发
//! ----
//! - **只有创作台那套会自动播放**：首次进入任意作品的写作界面时播一次；
//! - 首页、书架两套只作为手动导览（设置 → 通用 / 命令面板），
//!   跨页点击时会先跳到对应页面再播（`resume_pending`）。
//!
//! 持久化：`nm:web-rs:tour:{home|bookshelf|project}` = `1`。
//! 自动播放的那一套在**开始播放时**就写标记（跳过、刷新、直接关标签都算看过）；
//! 手动重看不会清标记，也不会因为重看而改变「已看过」的状态。

use std::cell::RefCell;

use leptos::prelude::*;
use wasm_bindgen::JsCast;

use crate::features::shell::open_panel;

// ---------------------------------------------------------------------------
// 对外 API
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TourId {
    /// 首页（落地页）导览：**唯一**会自动播放的一套，只播一次。
    Home,
    Bookshelf,
    Project,
}

impl TourId {
    fn storage_key(self) -> &'static str {
        match self {
            Self::Home => "nm:web-rs:tour:home",
            Self::Bookshelf => "nm:web-rs:tour:bookshelf",
            Self::Project => "nm:web-rs:tour:project",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Home => "首页导览",
            Self::Bookshelf => "书架导览",
            Self::Project => "创作台导览",
        }
    }

    /// 用于 `nm:web-rs:tour:pending` 的短标识。
    fn key(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Bookshelf => "bookshelf",
            Self::Project => "project",
        }
    }

    fn from_key(value: &str) -> Option<Self> {
        match value {
            "home" => Some(Self::Home),
            "bookshelf" => Some(Self::Bookshelf),
            "project" => Some(Self::Project),
            _ => None,
        }
    }
}

thread_local! {
    /// `TourHost` 挂载后写入；其它模块通过它请求播放。
    static HOST: RefCell<Option<RwSignal<Option<TourId>>>> = const { RefCell::new(None) };
    /// `TourHost` 尚未挂载时的挂起请求。
    static PENDING: RefCell<Option<TourId>> = const { RefCell::new(None) };
    /// 当前正在播放的导览（避免两个导览叠在一起）。
    static ACTIVE: RefCell<Option<TourId>> = const { RefCell::new(None) };
}

fn storage() -> Option<web_sys::Storage> {
    web_sys::window().and_then(|w| w.local_storage().ok().flatten())
}

pub fn has_seen(id: TourId) -> bool {
    storage()
        .and_then(|s| s.get_item(id.storage_key()).ok().flatten())
        .is_some()
}

fn mark_seen(id: TourId) {
    if let Some(storage) = storage() {
        let _ = storage.set_item(id.storage_key(), "1");
    }
}

/// 是否已经有一个导览在播放。
///
/// 以宿主信号的实际状态为准，而不是只看 `ACTIVE`：`ACTIVE` 只是一份缓存，
/// 一旦某条路径忘了清（例如窗口在播放中被刷新前），它会让后续「重新观看」
/// 永远被拒绝。
fn running() -> bool {
    HOST.with(|host| match host.borrow().as_ref() {
        Some(signal) => signal.get_untracked().is_some(),
        None => PENDING.with(|pending| pending.borrow().is_some()),
    })
}

/// 跨页跳转后待播放的导览（写 localStorage，整页跳转也不会丢）。
const PENDING_KEY: &str = "nm:web-rs:tour:pending";

fn set_pending(id: TourId) {
    if let Some(storage) = storage() {
        let _ = storage.set_item(PENDING_KEY, id.key());
    }
}

fn take_pending() -> Option<TourId> {
    let storage = storage()?;
    let raw = storage.get_item(PENDING_KEY).ok().flatten()?;
    let _ = storage.remove_item(PENDING_KEY);
    TourId::from_key(&raw)
}

fn start_now(id: TourId) {
    ACTIVE.with(|active| *active.borrow_mut() = Some(id));
    HOST.with(|host| match host.borrow().as_ref() {
        Some(signal) => signal.set(Some(id)),
        None => PENDING.with(|pending| *pending.borrow_mut() = Some(id)),
    });
}

/// 主动播放（设置页 / 命令面板）。
///
/// 导览的锚点只存在于对应页面：在别的页面点「首页导览」会先跳到首页，
/// 落地后再自动开始（`resume_pending`）。创作台导览没有固定 URL，
/// 不在项目页时直接返回 `false`，由调用方提示。
pub fn start_tour(id: TourId) -> bool {
    if running() {
        return false;
    }
    let current = web_sys::window()
        .and_then(|w| w.location().pathname().ok())
        .unwrap_or_default();
    let target = match id {
        TourId::Home => Some("/"),
        TourId::Bookshelf => Some("/bookshelf"),
        TourId::Project => None,
    };
    match target {
        Some(path) if current != path => {
            set_pending(id);
            let _ = web_sys::window()
                .and_then(|w| w.location().set_href(path).ok());
            true
        }
        None if !current.starts_with("/project/") => false,
        _ => {
            start_now(id);
            true
        }
    }
}

/// 页面挂载时调用：如果本页正是待播放导览的目标页，就把它放出来。
///
/// 在首页 / 书架 / 创作台的组件里各调一次即可（其余页面不会收到跳转）。
pub fn resume_pending() {
    if running() {
        return;
    }
    let Some(id) = take_pending() else { return };
    let current = web_sys::window()
        .and_then(|w| w.location().pathname().ok())
        .unwrap_or_default();
    let here_matches = match id {
        TourId::Home => current == "/",
        TourId::Bookshelf => current == "/bookshelf",
        TourId::Project => current.starts_with("/project/"),
    };
    if here_matches {
        // 跨页启动同样是「播放了就算看过」，避免下次进目标页又自动弹一次。
        mark_seen(id);
        start_now(id);
    }
    // 页面不符就丢弃（不重新写回），避免在无关页面反复触发。
}

/// 首次访问时自动播放，**只播一次**。
///
/// 在「开始播放」这一刻就记为已看过，而不是等关闭时再记：用户可能引导开着时
/// 刷新页面、直接关掉标签页，或者跳转走 —— 那些路径都不会走 `finish_tour`，
/// 下次进来又会重播。自动播放的语义本来就是「见过一次就够」，所以先记后播。
pub fn maybe_autostart(id: TourId) {
    if has_seen(id) || running() {
        return;
    }
    mark_seen(id);
    start_now(id);
}

/// 供设置页 / 命令面板展示的标题。
pub fn label(id: TourId) -> &'static str {
    id.label()
}

// ---------------------------------------------------------------------------
// 步骤定义
// ---------------------------------------------------------------------------

struct Step {
    /// 候选选择器：取第一个可见元素。
    selectors: &'static [&'static str],
    title: &'static str,
    body: &'static str,
    /// 展示前的准备动作（例如先打开某个面板）。
    before: Option<fn()>,
}

fn open_ai_chat() {
    open_panel("ai-chat");
}

fn open_outline() {
    open_panel("outline");
}

fn open_characters() {
    open_panel("characters");
}

/// 首页导览：整屏题字页只有两处可讲。
const HOME_STEPS: &[Step] = &[
    Step {
        selectors: &[".landing-hero-title"],
        title: "欢迎来到砚舟",
        body: "砚舟是本地优先的 AI 伴写工具：作品、资料、对话记录都只存在你自己的电脑上，不需要联网也能写。第一次进入创作台时会有一份写作功能引导，这里的内容也可以随时在「设置 → 通用」里重看。",
        before: None,
    },
    Step {
        selectors: &[".splash-enter-btn"],
        title: "从这里开始",
        body: "点「进入」前往书架：可以搜索、排序、新建作品。打开一本书就是创作台，里面还有 AI 对话、技能库、导出、统计与积分。",
        before: None,
    },
];

const BOOKSHELF_STEPS: &[Step] = &[
    Step {
        selectors: &[".bs-brand"],
        title: "欢迎使用砚舟",
        body: "砚舟是本地优先的 AI 伴写工具：作品、资料与对话记录都只存在你自己的电脑上。接下来用十几步把书架和创作台的功能过一遍，随时可以点「跳过」。",
        before: None,
    },
    Step {
        selectors: &[".bs-library"],
        title: "两个书库",
        body: "「手写台」是你亲自执笔的地方；「AI 自动写作」让 AI 按大纲成稿，目前入口已预留、功能还在开发中。",
        before: None,
    },
    Step {
        selectors: &[".bs-search", ".bs-search-toggle"],
        title: "搜索作品",
        body: "输入书名或笔名即时过滤书架。窗口较窄时搜索框会折叠成放大镜图标，点一下再展开。",
        before: None,
    },
    Step {
        selectors: &[".bs-sort"],
        title: "排序方式",
        body: "按最近更新 / 创建时间 / 名称 / 字数排序，右侧箭头切换升降序。",
        before: None,
    },
    Step {
        selectors: &[".nm-book-grid"],
        title: "作品卡片",
        body: "点卡片进入创作台。封面是按书名生成的程序化插画，右下角显示字数与章节数，卡片上的按钮可以编辑或删除作品。",
        before: None,
    },
    Step {
        selectors: &[".bs-topbar-actions .nm-btn-apple-primary"],
        title: "新建作品",
        body: "填书名、笔名、类型与目标字数即可开书；也可以只写书名，其它留空。",
        before: None,
    },
    Step {
        selectors: &[".bs-topbar-actions a[href=\"/settings\"]"],
        title: "设置",
        body: "主题与字体、AI 服务商与密钥、本地加密、插件管理与更新，都在设置页。",
        before: None,
    },
    Step {
        selectors: &[".bs-toolbar"],
        title: "命令面板",
        body: "任何时候按 Ctrl/Cmd + K 都能呼出命令面板，搜索并跳转到任意页面、面板或命令。现在点进任意作品，引导会接着介绍创作台。",
        before: None,
    },
];

const PROJECT_STEPS: &[Step] = &[
    Step {
        selectors: &[".shell-topbar"],
        title: "创作台顶栏",
        body: "左侧是返回书架与「书名 / 章节名」面包屑；右侧「重写」把当前正文交给 AI，「夜间」切换明暗主题，齿轮进入设置。",
        before: None,
    },
    Step {
        selectors: &[".shell-topbar-text-btn[aria-label=\"重写\"]"],
        title: "重写当前章节",
        body: "把当前正文发给 AI 对话，要求保持原意、优化表达。结果会以提案出现，确认后才写入正文。",
        before: None,
    },
    Step {
        selectors: &[".dock-activity-bar"],
        title: "活动栏：全部功能入口",
        body: "三组功能。写作：章节、AI 对话、字体排版；资料：势力、参考书、笔记、大纲、时间线、角色、地点、伏笔、物品、系统积分、地图；工具：发布中心、统计、关系图、导出。鼠标悬停可看名称。",
        before: None,
    },
    Step {
        selectors: &[".dv-tabs-and-actions-container"],
        title: "标签行",
        body: "打开的功能都在这里，可以拖动排序、关闭、拖出分屏；每个项目的标签布局会被记住，下次进来原样恢复。",
        before: None,
    },
    Step {
        selectors: &[".shell-doctab-split"],
        title: "分屏",
        body: "把当前标签拆到右侧，正文与资料（比如角色设定）可以并排对照。",
        before: None,
    },
    Step {
        selectors: &[".shell-doctab-add"],
        title: "打开更多功能",
        body: "「+」列出全部面板。不常用的功能都藏在这里，点一下就打开。",
        before: None,
    },
    Step {
        selectors: &[".ProseMirror", ".nm-editor-panel", ".dock-main"],
        title: "正文编辑器",
        body: "所见即所得写作，改动自动保存（状态栏可见）。Ctrl+F 查找替换；选中文字会弹出气泡菜单：加粗、斜体、下划线、高亮、批注；章节头的开关切换 A4 页面视图。",
        before: None,
    },
    Step {
        selectors: &[".dock-activity-item[aria-label=\"AI 对话\"]"],
        title: "AI 对话",
        body: "和 AI 讨论剧情、让它续写或重写。开启工具后它可以查章节、角色、参考书，并提交正文修改提案，由你确认后写入。",
        before: Some(open_ai_chat),
    },
    Step {
        selectors: &[".dock-activity-item[aria-label=\"大纲\"]"],
        title: "大纲编辑器",
        body: "左栏是大纲节点，右栏填写标题、类型、故事时间与内容，用来搭故事骨架。时间线、笔记、伏笔也是同一套主从布局。",
        before: Some(open_outline),
    },
    Step {
        selectors: &[".dock-activity-item[aria-label=\"角色\"]"],
        title: "资料库",
        body: "角色、地点、物品、伏笔等资料都在这里维护，左侧列表、右侧表单。这些资料会作为 AI 写作时的上下文。",
        before: Some(open_characters),
    },
    Step {
        selectors: &[".dock-bottom-area"],
        title: "快捷短语",
        body: "预置了本书的角色、地点、物品名，点一下插入光标处；也可以添加自己的常用短语。",
        before: None,
    },
    Step {
        selectors: &[".shell-statusbar"],
        title: "状态栏",
        body: "保存状态、全书字数、创作模式与本机时间，一眼可见。",
        before: None,
    },
    Step {
        selectors: &[".shell-topbar"],
        title: "还有这些功能",
        body: "统计与成就、系统积分、关系图、世界地图、时间线、笔记、参考书、快照回滚、导出（整本单文件或按章文件夹）、技能库、发布中心，以及 AI 自动写作模式。记不住没关系，Ctrl/Cmd + K 随时搜。",
        before: None,
    },
];

fn steps(id: TourId) -> &'static [Step] {
    match id {
        TourId::Home => HOME_STEPS,
        TourId::Bookshelf => BOOKSHELF_STEPS,
        TourId::Project => PROJECT_STEPS,
    }
}

// ---------------------------------------------------------------------------
// 测量
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

fn document() -> Option<web_sys::Document> {
    web_sys::window().and_then(|w| w.document())
}

/// 取候选选择器里第一个可见元素的位置。不可见（display:none / 0 尺寸）跳过。
fn measure(selectors: &[&str]) -> Option<Rect> {
    let document = document()?;
    for selector in selectors {
        let Ok(Some(element)) = document.query_selector(selector) else {
            continue;
        };
        let rect = element.get_bounding_client_rect();
        if rect.width() > 1.0 && rect.height() > 1.0 {
            return Some(Rect {
                x: rect.x(),
                y: rect.y(),
                w: rect.width(),
                h: rect.height(),
            });
        }
    }
    None
}

/// 把目标滚到视口中间，再测量。
fn scroll_and_measure(selectors: &[&str]) -> Option<Rect> {
    if let Some(document) = document() {
        for selector in selectors {
            if let Ok(Some(element)) = document.query_selector(selector) {
                let options = js_sys::Object::new();
                let _ = js_sys::Reflect::set(
                    &options,
                    &wasm_bindgen::JsValue::from_str("block"),
                    &wasm_bindgen::JsValue::from_str("center"),
                );
                let _ = js_sys::Reflect::set(
                    &options,
                    &wasm_bindgen::JsValue::from_str("behavior"),
                    &wasm_bindgen::JsValue::from_str("instant"),
                );
                let function = js_sys::Reflect::get(
                    element.unchecked_ref::<wasm_bindgen::JsValue>(),
                    &wasm_bindgen::JsValue::from_str("scrollIntoView"),
                )
                .ok()
                .and_then(|f| f.dyn_into::<js_sys::Function>().ok());
                if let Some(function) = function {
                    let _ = function.call1(element.unchecked_ref(), &options);
                }
                break;
            }
        }
    }
    measure(selectors)
}

fn viewport() -> (f64, f64) {
    let window = web_sys::window();
    let w = window
        .as_ref()
        .and_then(|w| w.inner_width().ok())
        .and_then(|v| v.as_f64())
        .unwrap_or(1280.0);
    let h = window
        .and_then(|w| w.inner_height().ok())
        .and_then(|v| v.as_f64())
        .unwrap_or(800.0);
    (w, h)
}

// ---------------------------------------------------------------------------
// 组件
// ---------------------------------------------------------------------------

/// 结束导览（跳过 / 完成 / 目标始终不存在）。
fn finish_tour(request: RwSignal<Option<TourId>>, rect: RwSignal<Option<Rect>>) {
    if let Some(id) = request.get_untracked() {
        mark_seen(id);
    }
    ACTIVE.with(|active| *active.borrow_mut() = None);
    request.set(None);
    rect.set(None);
}

thread_local! {
    /// 「点遮罩外关闭导览」的 document 监听。
    static OUTSIDE_CLOSE: RefCell<Option<wasm_bindgen::closure::Closure<dyn FnMut(web_sys::MouseEvent)>>> =
        const { RefCell::new(None) };
}

/// 装/卸「点提示卡之外即关闭」的监听。
///
/// ★ 导览**不再用全屏 blocker 吞点击**：之前 `.nm-tour-blocker` 铺满视口，
/// 顶栏「设置」等一切按钮在引导期间都点不动，用户会以为功能坏了。
/// 现在改成遮罩纯视觉（`pointer-events:none`），点击照常落到真实界面上，
/// 同时监听一次 mousedown：落在卡片外就把导览收掉，不阻断这次点击。
fn sync_outside_close(active: bool, request: RwSignal<Option<TourId>>, rect: RwSignal<Option<Rect>>) {
    OUTSIDE_CLOSE.with(|slot| {
        if active {
            if slot.borrow().is_some() {
                return;
            }
            let handler = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::MouseEvent)>::new(
                move |event: web_sys::MouseEvent| {
                    let inside_card = event
                        .target()
                        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
                        .and_then(|element| element.closest(".nm-tour-card").ok().flatten())
                        .is_some();
                    if !inside_card {
                        finish_tour(request, rect);
                    }
                },
            );
            if let Some(document) = document() {
                let _ = document.add_event_listener_with_callback(
                    "mousedown",
                    handler.as_ref().unchecked_ref(),
                );
            }
            *slot.borrow_mut() = Some(handler);
        } else if let Some(previous) = slot.borrow_mut().take() {
            if let Some(document) = document() {
                let _ = document.remove_event_listener_with_callback(
                    "mousedown",
                    previous.as_ref().unchecked_ref(),
                );
            }
        }
    });
}

/// 排一次测量；元素刚打开时可能还没排版，最多重试 3 次，仍失败就跳过该步。
fn schedule_measure(
    request: RwSignal<Option<TourId>>,
    index: RwSignal<usize>,
    rect: RwSignal<Option<Rect>>,
    id: TourId,
    step_index: usize,
    selectors: &'static [&'static str],
    attempt: u8,
) {
    let delay = if attempt == 0 { 0 } else { 90 };
    let callback = wasm_bindgen::closure::Closure::once_into_js(move || {
        // 期间用户已经翻页/关闭 → 丢弃这次测量。
        if request.get_untracked() != Some(id) || index.get_untracked() != step_index {
            return;
        }
        if let Some(found) = scroll_and_measure(selectors) {
            rect.set(Some(found));
            return;
        }
        if attempt < 3 {
            schedule_measure(request, index, rect, id, step_index, selectors, attempt + 1);
            return;
        }
        // 目标始终不可见：直接跳过，最后一步则收尾。
        if step_index + 1 < steps(id).len() {
            index.set(step_index + 1);
        } else {
            finish_tour(request, rect);
        }
    });
    if let Some(window) = web_sys::window() {
        let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
            callback.unchecked_ref::<js_sys::Function>(),
            delay,
        );
    }
}

#[component]
pub fn TourHost() -> impl IntoView {
    let request = RwSignal::new(None::<TourId>);
    HOST.with(|host| *host.borrow_mut() = Some(request));
    if let Some(pending) = PENDING.with(|p| p.borrow_mut().take()) {
        request.set(Some(pending));
    }

    let index = RwSignal::new(0usize);
    let rect = RwSignal::new(None::<Rect>);

    let close = move || finish_tour(request, rect);

    let next = move || {
        let Some(id) = request.get_untracked() else { return };
        let total = steps(id).len();
        if index.get_untracked() + 1 >= total {
            close();
        } else {
            index.update(|i| *i += 1);
        }
    };

    let prev = move || {
        index.update(|i| *i = i.saturating_sub(1));
    };

    // 步骤变化：准备 DOM → 滚动 → 延迟测量。
    //
    // ★ 用 setTimeout 而不是 requestAnimationFrame：预览面板/后台标签页隐藏时
    //   rAF 会被浏览器暂停，测量永远不发生（实测导览完全不出现）。定时器即使
    //   在后台也会执行（只是被节流），可靠性更重要。
    Effect::new(move |_| {
        let Some(id) = request.get() else {
            rect.set(None);
            return;
        };
        let step_index = index.get();
        let list = steps(id);
        if step_index >= list.len() {
            // 越界（理论上去重/跳过时可能出现）：直接收尾，别留下「播放中」
            // 的残留状态，否则之后无法重新观看。
            finish_tour(request, rect);
            return;
        }
        let step = &list[step_index];
        if let Some(before) = step.before {
            before();
        }
        schedule_measure(request, index, rect, id, step_index, step.selectors, 0);
    });

    // 窗口尺寸/滚动变化时重新测量当前步。
    {
        let remeasure = move || {
            let Some(id) = request.get_untracked() else { return };
            let step_index = index.get_untracked();
            let list = steps(id);
            if let Some(step) = list.get(step_index) {
                if let Some(found) = measure(step.selectors) {
                    rect.set(Some(found));
                }
            }
        };
        let handler = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(remeasure);
        if let Some(window) = web_sys::window() {
            for event in ["resize", "scroll"] {
                let _ = window.add_event_listener_with_callback(
                    event,
                    handler.as_ref().unchecked_ref(),
                );
            }
        }
        // 根部组件不卸载，监听留到页面结束即可。
        handler.forget();
    }

    // 键盘：Esc 关闭，← 上一步，→ / Enter 下一步。
    {
        let handler = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(
            move |event: web_sys::KeyboardEvent| {
                if request.get_untracked().is_none() {
                    return;
                }
                match event.key().as_str() {
                    "Escape" => {
                        event.prevent_default();
                        close();
                    }
                    "ArrowRight" | "Enter" => {
                        event.prevent_default();
                        next();
                    }
                    "ArrowLeft" => {
                        event.prevent_default();
                        prev();
                    }
                    _ => {}
                }
            },
        );
        if let Some(window) = web_sys::window() {
            let _ = window.add_event_listener_with_callback(
                "keydown",
                handler.as_ref().unchecked_ref(),
            );
        }
        handler.forget();
    }

    let current = Signal::derive(move || {
        let id = request.get()?;
        let step_index = index.get();
        steps(id).get(step_index).map(|step| (id, step_index, step))
    });

    let total = Signal::derive(move || request.get().map(|id| steps(id).len()).unwrap_or(0));

    // 导览开关变化时装/卸「点外部关闭」监听（不再用 blocker 吞点击）。
    Effect::new(move |_| {
        sync_outside_close(request.get().is_some(), request, rect);
    });
    on_cleanup(move || sync_outside_close(false, request, rect));

    view! {
        <Show when=move || request.get().is_some() && rect.get().is_some()>
            // 镂空高亮：超大 spread 的 box-shadow 把四周压暗。
            <div
                class="nm-tour-hole"
                style=move || rect.get().map(|r| format!(
                    "left:{}px;top:{}px;width:{}px;height:{}px",
                    r.x - 8.0, r.y - 8.0, r.w + 16.0, r.h + 16.0
                )).unwrap_or_default()
            ></div>

            <div
                class="nm-tour-card"
                role="dialog"
                aria-modal="true"
                aria-live="polite"
                style=move || rect.get().map(card_style).unwrap_or_default()
            >
                <div class="nm-tour-head">
                    <span class="nm-tour-badge">
                        {move || request.get().map(|id| id.label()).unwrap_or("")}
                    </span>
                    <span class="nm-tour-count">
                        {move || format!("{} / {}", index.get() + 1, total.get())}
                    </span>
                </div>
                <h3 class="nm-tour-title">
                    {move || current.get().map(|(_, _, step)| step.title).unwrap_or("")}
                </h3>
                <p class="nm-tour-body">
                    {move || current.get().map(|(_, _, step)| step.body).unwrap_or("")}
                </p>
                <div class="nm-tour-actions">
                    <button
                        type="button"
                        class="nm-tour-btn nm-tour-btn-ghost"
                        on:click=move |_| close()
                    >
                        "跳过"
                    </button>
                    <div class="nm-tour-spacer"></div>
                    <button
                        type="button"
                        class="nm-tour-btn nm-tour-btn-ghost"
                        disabled=move || index.get() == 0
                        on:click=move |_| prev()
                    >
                        "上一步"
                    </button>
                    <button
                        type="button"
                        class="nm-tour-btn nm-tour-btn-primary"
                        on:click=move |_| next()
                    >
                        {move || if index.get() + 1 >= total.get() { "完成" } else { "下一步" }}
                    </button>
                </div>
            </div>
        </Show>
    }
}

/// 提示卡定位：优先放在目标下方；下方放不下就放上方（用 `bottom` 锚定，
/// 这样不需要预先知道卡片高度）。
fn card_style(rect: Rect) -> String {
    let (vw, vh) = viewport();
    const CARD_WIDTH: f64 = 350.0;
    const GAP: f64 = 16.0;
    const MARGIN: f64 = 12.0;

    let width = CARD_WIDTH.min(vw - MARGIN * 2.0);
    let left = (rect.x + rect.w / 2.0 - width / 2.0).clamp(MARGIN, (vw - width - MARGIN).max(MARGIN));

    // 目标几乎占满屏幕（例如整块主区域）时，围绕它的上下都给不出位置，
    // 直接居中浮在视口中央。
    let oversized = rect.h > vh * 0.55 || rect.w > vw * 0.92;
    if oversized {
        return format!(
            "left:{}px;width:{width}px;top:{}px;",
            ((vw - width) / 2.0).max(MARGIN),
            (vh / 2.0 - 110.0).max(MARGIN)
        );
    }

    let below_top = rect.y + rect.h + GAP;
    let fits_below = below_top + 200.0 <= vh;

    let mut style = format!("left:{left}px;width:{width}px;");
    if fits_below {
        style.push_str(&format!("top:{below_top}px;"));
    } else {
        style.push_str(&format!("bottom:{}px;", (vh - rect.y + GAP).max(MARGIN)));
    }
    style
}
