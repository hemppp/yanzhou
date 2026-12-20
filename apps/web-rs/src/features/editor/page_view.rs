//! 页面视图（A4 稿纸分页）—— 对应 React
//! `apps/plugins/manual/workbench/web/editor/hooks/usePageView.ts` 与
//! `PageLayer.tsx`。
//!
//! # 机制
//!
//! 断页**不靠 JS 切内容**，靠 CSS 分栏：`.nm-page-view .ProseMirror` 被设成
//! `column-width: A4 正文宽` + 定高 + `column-fill: auto`，浏览器一列一列灌满，
//! 一列 = 一页。正文仍是同一篇 ProseMirror 文档，打字 / 光标 / 选区 / 批注 /
//! 撤销历史全部保持原生行为。
//!
//! 本文件只做三件事：
//! 1. 在编辑器容器外层加 `.nm-page-view`（A4 纸规格、分栏断页的 CSS 载体）；
//! 2. 用 `.nm-page-layer` 画「纸卡片 + 页码」装饰层（`pointer-events:none`）；
//! 3. 量页、翻页、按宿主宽度算 `--nm-page-fit`。
//!
//! # 与 React 版的差异
//!
//! React 版的滚动宿主是外层的 `.nm-editor-scroll-host`，页带（strip）本身不滚；
//! web-rs 的 `EditorHost` 内部自带 `.nm-editor-host` 滚动容器，且本批次不能改
//! `EditorHost`。因此这里**沿用内层滚动容器**翻页，并把纸层按滚动量
//! `translate(-scrollLeft, -scrollTop)` 跟随 —— 纸层几何仍是「第 i 张纸左缘 =
//! i × 节距」，只在视觉上随正文一起移动。
//!
//! # 页数算法
//!
//! 浏览器分栏后 `scrollWidth = N × 列宽 + (N−1) × 列距`，故
//! `N = round((scrollWidth + 列距) / (列宽 + 列距))`。
//! 列宽 = (210−2×25)mm × fit，列距 = (2×25+10)mm × fit；
//! fit 即 `--nm-page-fit`（宿主变窄时整张纸等比缩小）。
//! 取整而非上取整：末列只剩几像素余量（折行取整误差）不该多出一张空纸。
//!
//! # 刷新方式
//!
//! 本版本 Cargo.toml 未启用 `web-sys/ResizeObserver`，故按任务允许的口径用
//! **500ms 轮询**重量：读 `.ProseMirror` 的 `scrollWidth` 与宿主宽度，
//! 页数变化时重建 sheet。另有 scroll 监听（捕获阶段）实时同步纸层位移与页码。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use leptos::prelude::*;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Element, Event, EventTarget, HtmlElement};

// ---- A4 纸规格（mm）与 CSS 像素基准 ----------------------------------------

/// 1in = 96px ⇒ 1mm = 96/25.4px（A4 ≈ 794×1123px，与 Word 的 96dpi 一致）。
const MM_TO_PX: f64 = 96.0 / 25.4;

const PAGE_W_MM: f64 = 210.0;
const PAGE_MARGIN_MM: f64 = 25.0;
const PAGE_GAP_MM: f64 = 10.0;
/// 正文列宽 = A4 去两倍页边距（160mm）。
const PAGE_CONTENT_W_MM: f64 = PAGE_W_MM - 2.0 * PAGE_MARGIN_MM;
/// 分栏列距 = 两倍页边距 + 页缝（60mm）：纸与纸之间不能贴字。
const PAGE_COL_GAP_MM: f64 = 2.0 * PAGE_MARGIN_MM + PAGE_GAP_MM;
/// 一张纸的节距 = 纸宽 + 页缝（220mm）。第 i 张纸左缘 = i × 节距。
const PAGE_PITCH_MM: f64 = PAGE_W_MM + PAGE_GAP_MM;

/// 缩放夹取区间（与 React `ZOOM_MIN/ZOOM_MAX` 一致）。
const ZOOM_MIN: f64 = 0.3;
const ZOOM_MAX: f64 = 1.0;

/// 页数安全上限：内容异常时不至于创建天文数字的 sheet。
const PAGE_COUNT_MAX: u32 = 2000;

/// 宿主左右各留一点呼吸，避免纸贴死滚动条。
const PAGE_BREATHING_PX: f64 = 16.0;

/// 刷新间隔（任务指定 500ms 轮询）。
const MEASURE_INTERVAL_MS: u32 = 500;

/// 视图偏好键（与任务约定一致；缺省关）。
const PAGE_VIEW_STORAGE_KEY: &str = "nm:web-rs:page-view";

#[inline]
fn mm_to_px(mm: f64) -> f64 {
    mm * MM_TO_PX
}

/// 一张纸的横向节距（CSS px，已乘 fit）。
#[inline]
fn page_pitch_px(fit: f64) -> f64 {
    mm_to_px(PAGE_PITCH_MM) * fit
}

/// 由正文流的 `scrollWidth` 推页数（见文件头「页数算法」）。
fn page_count_of(scroll_width: f64, fit: f64) -> u32 {
    let col_w = mm_to_px(PAGE_CONTENT_W_MM) * fit;
    let col_gap = mm_to_px(PAGE_COL_GAP_MM) * fit;
    if !scroll_width.is_finite() || scroll_width <= 0.0 || col_w <= 0.0 {
        return 1;
    }
    let n = ((scroll_width + col_gap) / (col_w + col_gap)).round();
    n.clamp(1.0, PAGE_COUNT_MAX as f64) as u32
}

// ---- localStorage 偏好 ------------------------------------------------------

fn read_page_view_pref() -> bool {
    web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|storage| storage.get_item(PAGE_VIEW_STORAGE_KEY).ok().flatten())
        .map(|value| value == "1" || value == "true")
        .unwrap_or(false)
}

fn write_page_view_pref(enabled: bool) {
    if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        let _ = storage.set_item(PAGE_VIEW_STORAGE_KEY, if enabled { "1" } else { "0" });
    }
}

/// 页面视图开关（`RwSignal<bool>`，读写 localStorage，缺省关）。
///
/// 首次调用创建信号并放进 Leptos context；同一 owner 的后代再调用会拿到
/// **同一个信号**。协调者只需在页面组件里调用一次，再把返回值同时传给
/// [`PageView`] 与 [`PageViewToggle`] 即可。
pub fn use_page_view() -> RwSignal<bool> {
    if let Some(signal) = use_context::<RwSignal<bool>>() {
        return signal;
    }
    let signal = RwSignal::new(read_page_view_pref());
    provide_context(signal);
    Effect::new(move |_| write_page_view_pref(signal.get()));
    signal
}

// ---- 元素 scroll 监听（Closure 非 Send，按 id 存主线程表，卸载时移除）------

struct ElementScrollListener {
    target: EventTarget,
    callback: Closure<dyn FnMut(Event)>,
}

impl Drop for ElementScrollListener {
    fn drop(&mut self) {
        let _ = self.target.remove_event_listener_with_callback(
            "scroll",
            self.callback.as_ref().unchecked_ref(),
        );
    }
}

thread_local! {
    static ELEMENT_SCROLL_LISTENERS: RefCell<HashMap<u64, ElementScrollListener>> =
        RefCell::new(HashMap::new());
    static NEXT_SCROLL_LISTENER_ID: Cell<u64> = const { Cell::new(1) };
}

fn next_scroll_listener_id() -> u64 {
    NEXT_SCROLL_LISTENER_ID.with(|cell| {
        let id = cell.get();
        cell.set(id.wrapping_add(1));
        id
    })
}

/// 在包装节点上挂**捕获阶段**的 scroll 监听：滚动发生在内部的
/// `.nm-editor-host` 上（scroll 不冒泡，但捕获阶段能接到）。
fn attach_scroll_listener(id: u64, el: &HtmlElement, on_scroll: impl Fn() + 'static) {
    let target: EventTarget = el.clone().unchecked_into();
    let callback = Closure::<dyn FnMut(Event)>::new(move |_ev: Event| on_scroll());
    let ok = target
        .add_event_listener_with_callback_and_bool(
            "scroll",
            callback.as_ref().unchecked_ref(),
            true,
        )
        .is_ok();
    if ok {
        ELEMENT_SCROLL_LISTENERS.with(|map| {
            map.borrow_mut().insert(
                id,
                ElementScrollListener {
                    target,
                    callback,
                },
            );
        });
    }
}

/// 优先取 `EditorHost` 自带的滚动容器，退而求其次用正文流本身。
fn find_scroller(wrapper: &HtmlElement) -> Option<Element> {
    wrapper
        .query_selector(".nm-editor-host")
        .ok()
        .flatten()
        .or_else(|| wrapper.query_selector(".ProseMirror").ok().flatten())
}

// ---- 组件 -------------------------------------------------------------------

/// 页面视图包裹层：开启时在编辑器容器外层加 `.nm-page-view`，并渲染纸卡片层。
///
/// `children` 只构造一次 —— 开关切换只改外层的类名，不会重挂编辑器
///（否则会丢掉撤销历史与焦点）。协调者用法：
///
/// ```ignore
/// let page_view = editor::use_page_view();
/// view! {
///     <PageView enabled=page_view>
///         <EditorHost .../>
///     </PageView>
/// }
/// ```
#[component]
pub fn PageView(enabled: RwSignal<bool>, children: Children) -> impl IntoView {
    // children 是一次性 FnOnce：先求值一次，切换只改类名、不重挂编辑器。
    let content = children().into_any();
    let host = NodeRef::<leptos::html::Div>::new();

    // 当前 `--nm-page-fit`（1 = 原尺寸；宿主窄时等比缩小）。
    let fit = RwSignal::new(1.0f64);
    let page_count = RwSignal::new(1u32);
    let page_index = RwSignal::new(0u32);
    // 内层滚动容器当前的 (scrollLeft, scrollTop)。
    let scroll_xy = RwSignal::new((0.0f64, 0.0f64));
    // `.ProseMirror` 相对「纸正文区原点」的偏移（通常 x=0、y=meta 行高）。
    let origin = RwSignal::new((0.0f64, 0.0f64));

    // 由滚动位置刷新页码与纸层位移。
    let read_scroll = move || {
        let Some(wrapper) = host.get_untracked() else {
            return;
        };
        let Some(scroller) = find_scroller(&wrapper) else {
            return;
        };
        let x = scroller.scroll_left() as f64;
        let y = scroller.scroll_top() as f64;
        let (prev_x, prev_y) = scroll_xy.get_untracked();
        if (x - prev_x).abs() > 0.5 || (y - prev_y).abs() > 0.5 {
            scroll_xy.set((x, y));
        }
        let pitch = page_pitch_px(fit.get_untracked());
        if pitch > 0.0 {
            let last = page_count.get_untracked().saturating_sub(1) as f64;
            let index = (x / pitch).round().clamp(0.0, last) as u32;
            if page_index.get_untracked() != index {
                page_index.set(index);
            }
        }
    };

    // 量宿主宽度 → fit；量正文流 scrollWidth → 页数；再同步滚动量。
    let sync_now = move || {
        if !enabled.get_untracked() {
            return;
        }
        let Some(wrapper) = host.get_untracked() else {
            return;
        };

        let width = wrapper.client_width() as f64;
        let mut current_fit = fit.get_untracked();
        if width > 0.0 {
            let next = ((width - PAGE_BREATHING_PX) / mm_to_px(PAGE_W_MM))
                .clamp(ZOOM_MIN, ZOOM_MAX);
            // 每次都写：新节点 / 重新开启页面视图时要拿到正确纸规格。
            let style = web_sys::HtmlElement::style(&wrapper);
            let _ = style.set_property("--nm-page-fit", &format!("{next:.4}"));
            if (next - current_fit).abs() > 0.002 {
                fit.set(next);
            }
            current_fit = next;
        }

        let Some(flow) = wrapper.query_selector(".ProseMirror").ok().flatten() else {
            return;
        };

        let count = page_count_of(flow.scroll_width() as f64, current_fit);
        if page_count.get_untracked() != count {
            page_count.set(count);
        }
        if page_index.get_untracked() > count.saturating_sub(1) {
            page_index.set(count.saturating_sub(1));
        }

        // 正文流相对纸正文区原点的偏移：EditorHost 顶部还有一条「字数」meta 行，
        // 纸层要把它折进 translateY，否则文字会比纸的正文区低一条 meta 行。
        let margin = mm_to_px(PAGE_MARGIN_MM) * current_fit;
        if let Ok(flow_el) = flow.dyn_into::<HtmlElement>() {
            let ox = (flow_el.offset_left() as f64 - margin).max(0.0);
            let oy = (flow_el.offset_top() as f64 - margin).max(0.0);
            let (prev_x, prev_y) = origin.get_untracked();
            if (ox - prev_x).abs() > 0.5 || (oy - prev_y).abs() > 0.5 {
                origin.set((ox, oy));
            }
        }

        read_scroll();
    };

    // 开启页面视图的瞬间立刻量一次（轮询首帧最多要等 500ms）。
    // 放到下一帧：外层类名（contents → .nm-page-view）要先落到 DOM，
    // 否则首次量到的 clientWidth 是 display:contents 的 0。
    Effect::new(move |_| {
        if enabled.get() {
            leptos::leptos_dom::helpers::request_animation_frame(move || sync_now());
        }
    });

    // 500ms 轮询：内容变化 / 宿主尺寸变化都没有 ResizeObserver 可用。
    {
        let interval = leptos::leptos_dom::helpers::set_interval_with_handle(
            move || sync_now(),
            std::time::Duration::from_millis(MEASURE_INTERVAL_MS as u64),
        )
        .ok();
        on_cleanup(move || {
            if let Some(handle) = interval {
                handle.clear();
            }
        });
    }

    // 翻页：目标 scrollLeft = i × 节距（保持纵向滚动位置不变）。
    let go_page = move |delta: i32| {
        if !enabled.get_untracked() {
            return;
        }
        let Some(wrapper) = host.get_untracked() else {
            return;
        };
        let Some(scroller) = find_scroller(&wrapper) else {
            return;
        };
        let pitch = page_pitch_px(fit.get_untracked());
        if pitch <= 0.0 {
            return;
        }
        let last = page_count.get_untracked().saturating_sub(1) as i32;
        let current = page_index.get_untracked() as i32;
        let target = (current + delta).clamp(0, last);
        scroller.scroll_to_with_x_and_y(target as f64 * pitch, scroller.scroll_top() as f64);
        read_scroll();
    };

    // 键盘翻页：只在页面视图开启时接管 PageUp / PageDown。
    {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "keydown",
            move |ev| {
                if !enabled.get_untracked() {
                    return;
                }
                let kb: web_sys::KeyboardEvent = ev.unchecked_into();
                if kb.alt_key() || kb.ctrl_key() || kb.meta_key() {
                    return;
                }
                // 查找框等表单控件里不抢 PageUp/PageDown。
                if let Some(target) = kb
                    .target()
                    .and_then(|t| t.dyn_into::<Element>().ok())
                {
                    let tag = target.tag_name().to_ascii_uppercase();
                    if tag == "INPUT" || tag == "TEXTAREA" || tag == "SELECT" {
                        return;
                    }
                }
                let delta = match kb.key().as_str() {
                    "PageUp" => -1,
                    "PageDown" => 1,
                    _ => return,
                };
                kb.prevent_default();
                go_page(delta);
            },
        );
        on_cleanup(move || listener.remove());
    }

    // 挂载后立即量一次，并在包装节点上接 scroll 监听（捕获内部宿主）。
    {
        let listener_id = next_scroll_listener_id();
        on_cleanup(move || {
            ELEMENT_SCROLL_LISTENERS.with(|map| {
                let _ = map.borrow_mut().remove(&listener_id);
            });
        });
        let sync_on_load = sync_now;
        host.on_load(move |el| {
            sync_on_load();
            attach_scroll_listener(listener_id, &el, move || {
                if enabled.get_untracked() {
                    read_scroll();
                }
            });
        });
    }

    let render_layer = move || {
        if !enabled.get() {
            return ().into_any();
        }
        let pitch = page_pitch_px(fit.get());
        let count = page_count.get();
        let layer_style = move || {
            let (scroll_x, scroll_y) = scroll_xy.get();
            let (origin_x, origin_y) = origin.get();
            format!(
                "transform: translate3d({:.2}px, {:.2}px, 0);",
                origin_x - scroll_x,
                origin_y - scroll_y
            )
        };
        view! {
            <div
                class="absolute inset-0 overflow-hidden pointer-events-none"
                aria-hidden="true"
            >
                <div class="nm-page-layer" style=layer_style>
                    {(0..count)
                        .map(|i| {
                            view! {
                                <div
                                    class="nm-page-sheet"
                                    style=format!("left: {:.2}px;", i as f64 * pitch)
                                >
                                    <span class="nm-page-num">{(i + 1).to_string()}</span>
                                </div>
                            }
                        })
                        .collect_view()}
                </div>
            </div>
        }
        .into_any()
    };

    view! {
        <div class=move || {
            if enabled.get() {
                "relative h-full min-h-0"
            } else {
                "contents"
            }
        }>
            <div
                node_ref=host
                class=move || {
                    if enabled.get() {
                        "nm-page-view flex h-full min-h-0 flex-col overflow-hidden"
                    } else {
                        "contents"
                    }
                }
            >
                {render_layer}

                // children 只构造一次：切换页面视图不重挂编辑器。
                {content}
            </div>

            <Show when=move || enabled.get()>
                <div class="absolute bottom-3 left-1/2 z-20 flex -translate-x-1/2 items-center gap-1.5 rounded-full border border-border bg-card/95 px-2 py-1 text-xs shadow-lg">
                    <button
                        type="button"
                        class="flex h-5 w-5 items-center justify-center rounded-full text-xs hover:bg-muted disabled:opacity-30"
                        title="上一页（PageUp）"
                        aria-label="上一页"
                        disabled=move || page_index.get() == 0
                        on:click=move |_| go_page(-1)
                    >
                        "‹"
                    </button>
                    <span class="min-w-[44px] text-center tabular-nums text-muted-foreground">
                        {move || format!("{} / {}", page_index.get() + 1, page_count.get())}
                    </span>
                    <button
                        type="button"
                        class="flex h-5 w-5 items-center justify-center rounded-full text-xs hover:bg-muted disabled:opacity-30"
                        title="下一页（PageDown）"
                        aria-label="下一页"
                        // 注意：view! 的属性解析遇到裸 `>` 会提前闭合标签，
                        // `a >= b` 必须加括号，否则后半段会被当成文本渲染出来。
                        disabled=move || (page_index.get() + 1 >= page_count.get())
                        on:click=move |_| go_page(1)
                    >
                        "›"
                    </button>
                </div>
            </Show>
        </div>
    }
}

/// 「页面视图」开关：34×20 的 switch 按钮，放在编辑器面板章节头旁。
///
/// 不传 `enabled` 时调用 [`use_page_view`]（取 context 中已有的信号）；
/// 通常由协调者把同一个 `RwSignal<bool>` 同时传给本组件与 [`PageView`]。
#[component]
pub fn PageViewToggle(#[prop(optional)] enabled: Option<RwSignal<bool>>) -> impl IntoView {
    let enabled = enabled.unwrap_or_else(use_page_view);
    let toggle = move || enabled.update(|value| *value = !*value);
    view! {
        <span class="inline-flex items-center gap-1.5">
            <button
                type="button"
                role="switch"
                aria-label="页面视图"
                aria-checked=move || if enabled.get() { "true" } else { "false" }
                title=move || {
                    if enabled.get() {
                        "页面视图：A4 纸页 + 页码（点击切到连续视图）"
                    } else {
                        "连续视图（点击开启 A4 纸页分页）"
                    }
                }
                class="relative inline-flex h-[20px] w-[34px] shrink-0 items-center rounded-full border border-border transition-colors"
                style=move || {
                    let background = if enabled.get() {
                        "hsl(var(--yz-azurite))"
                    } else {
                        "hsl(var(--yz-sunken))"
                    };
                    format!("background-color: {background};")
                }
                on:click=move |_| toggle()
            >
                <span
                    class="absolute h-4 w-4 rounded-full bg-white shadow transition-transform"
                    style=move || {
                        let x = if enabled.get() { 16 } else { 2 };
                        format!("top: 1px; left: 0; transform: translateX({x}px);")
                    }
                ></span>
                <span class="sr-only">"页面视图"</span>
            </button>
            <span
                class="cursor-pointer select-none text-xs text-muted-foreground hover:text-foreground"
                title="A4 纸页分页视图"
                on:click=move |_| toggle()
            >
                "页面视图"
            </span>
        </span>
    }
}
