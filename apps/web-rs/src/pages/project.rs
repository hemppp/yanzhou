//! 创作台（对应 React 版 `ProjectLayout` + `ChapterEditor` 的当前切片）。
//!
//! 布局：顶栏 + 左侧章节栏（`writing::ChaptersPanel`）+ 右侧正文编辑器
//! （`editor::EditorHost`，TipTap 引擎桥接）。
//!
//! 自动保存：编辑器防抖回调 → `PUT /chapters/:id`（content + wordCount）。
//! 停靠面板、AI 面板、大纲等后续批次接入。

use std::rc::Rc;

use leptos::prelude::*;
use leptos_router::hooks::use_params_map;
use serde::Deserialize;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

use crate::components::{Icon, Spinner};
use crate::features::ai::AiChatPanel;
use crate::features::credits::CreditsPanel;
use crate::features::editor::{EditorChange, EditorHost};
use crate::features::export::ExportPanel;
use crate::features::graph::RelationGraphPanel;
use crate::features::map::StoryMapPanel;
use crate::features::shell::{
    close_panel, open_panel, ActivityBar, ActivityItem, BottomPanel, DockHost, PanelSpec, StatusBar,
};
use crate::features::skills::SkillsPanel;
use crate::features::stats::StatsPanel;
use crate::features::entities::{
    AnnotationsPanel, CharactersPanel, EarmarksPanel, EventsPanel, ForeshadowsPanel, ItemsPanel,
    LocationsPanel,
};
use crate::features::plugins::{use_plugin_registry, ProjectMode};
use crate::features::writing::api::{
    list_chapters, notify_chapters_changed, update_chapter_with_impact, UpdateChapterBody,
};
use crate::features::writing::models::Chapter;
use crate::features::writing::{
    ChaptersPanel, NotesPanel, OutlinePanel, ReferencesPanel, SnapshotsPanel, TimelinePanel,
};
use crate::services::{api_get, set_current_project_id, ApiError};

#[derive(Debug, Clone, Deserialize)]
struct ProjectMeta {
    #[serde(default)]
    name: String,
    #[serde(default)]
    mode: Option<String>,
}

/// 正文页签固定在最前（不属于插件注册表：它是编辑器的中心槽）。
const EDITOR_TAB: (&str, &str) = ("editor", "编辑区");

#[component]
pub fn Project() -> impl IntoView {
    let params = use_params_map();
    let project_id = move || params.read().get("book_id").unwrap_or_default();
    let route_chapter_id = move || params.read().get("chapter_id");

    // 本页全局监听的**代次**：卸载时只摘掉自己这一代。
    // 项目页之间直接跳转时，新页的监听可能先装、旧页的 cleanup 后跑，
    // 若不加代次会把新页的监听一起误删。
    let listener_gen = next_listener_gen();
    CURRENT_LISTENER_GEN.with(|current| current.set(listener_gen));

    // 新手引导：**唯一自动播放的一套**，首次进入创作台时播一次
    // （`nm:web-rs:tour:project`，跳过也算看过）。等章节与面板挂载完再开，
    // 否则锚点元素还不在 DOM 里。从设置 / 命令面板点过来的情况由
    // `resume_pending` 接手（不受「已看过」限制）。
    {
        let start = wasm_bindgen::closure::Closure::once(|| {
            crate::features::tour::resume_pending();
            crate::features::tour::maybe_autostart(crate::features::tour::TourId::Project);
        });
        if let Some(window) = web_sys::window() {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                start.as_ref().unchecked_ref(),
                1200,
            );
        }
        start.forget();
    }

    let pid = project_id();
    if !pid.is_empty() {
        set_current_project_id(Some(pid.clone()));
    }

    // 项目元数据（标题）。
    let meta = LocalResource::new(move || {
        let pid = project_id();
        async move {
            if pid.is_empty() {
                return Err(ApiError {
                    status: 0,
                    code: "MISSING_PROJECT".into(),
                    message: "缺少项目 id".into(),
                });
            }
            set_current_project_id(Some(pid.clone()));
            api_get::<ProjectMeta>(&format!("/projects/{pid}")).await
        }
    });

    // 章节列表（列表接口已带 content，切章无需再请求详情）。
    let chapters = LocalResource::new(move || {
        let pid = project_id();
        async move {
            if pid.is_empty() {
                Ok(Vec::<Chapter>::new())
            } else {
                list_chapters(&pid).await
            }
        }
    });

    // 插件注册表：内置插件已在应用根统一登记（见 `app::App`），
    // 这里只取 context 里的注册表驱动页签，不能再在页面 owner 里注册。
    let registry = use_plugin_registry();
    let project_mode = Signal::derive(move || {
        ProjectMode::from_optional(meta.get().and_then(|r| r.ok()).and_then(|m| m.mode).as_deref())
    });
    // 停靠面板清单：标题取自注册表，编辑器固定第一。
    //
    // ★ 这里用 all_panels() 而不是 panels_for(mode)：本清单在组件创建时算一次，
    //   而 meta（项目 mode）是异步加载的 —— 按 mode 过滤会把 auto 面板永久漏掉。
    //   模式过滤由活动栏（activity_items，响应式）负责；dock 侧只需 key→标题映射，
    //   未打开的面板不会挂载，也不会有副作用。
    let panel_specs: Vec<PanelSpec> = {
        // 基础标签的初始标题；章节加载后由 Effect 更新为真实章节名
        // （React 版基础标签显示的是「第一章 夜雨」这类章节标题）。
        let mut specs: Vec<PanelSpec> = vec![PanelSpec::new(EDITOR_TAB.0, "章节正文")];
        for panel in registry.all_panels() {
            if panel.key == EDITOR_TAB.0 {
                continue;
            }
            specs.push(PanelSpec::new(panel.key.clone(), panel.label.clone()));
        }
        // 「实体扫描」是 web-rs 新增的能力面板（React 版是后台 hook，无 UI）。
        // 刻意不注册进插件注册表：活动栏图标集合与 React 版保持一致；
        // 需要时从标签行「+」菜单打开。
        specs.push(PanelSpec::new("detection", "实体扫描"));
        // 「番茄藏书」同样不进活动栏：入口在「扫榜」面板头部与拆书选择器里，
        // 打开时由 `open_panel("tomatodl")` 按此 spec 创建页签。
        specs.push(PanelSpec::new("tomatodl", "番茄藏书"));
        specs
    };

    let selected = RwSignal::new(None::<String>);
    // 角色详情「出场章节」chips 跳转：`entities/panel.rs` 派发 `nm:open-chapter`
    // （detail `{ chapterId }`）。`selected` 是页面私有信号，只能由这里切换；
    // 监听随页面卸载按代次摘除。
    {
        let handler = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
            move |event: web_sys::Event| {
                let Ok(event) = event.dyn_into::<web_sys::CustomEvent>() else {
                    return;
                };
                let detail = event.detail();
                let chapter_id = js_sys::Reflect::get(
                    &detail,
                    &wasm_bindgen::JsValue::from_str("chapterId"),
                )
                .ok()
                .and_then(|value| value.as_string())
                .unwrap_or_default();
                if chapter_id.is_empty() {
                    return;
                }
                let exists = chapters
                    .get()
                    .and_then(|result| result.ok())
                    .map(|list| list.iter().any(|chapter| chapter.id == chapter_id))
                    .unwrap_or(false);
                if !exists {
                    return;
                }
                selected.set(Some(chapter_id));
                crate::features::shell::open_panel("editor");
            },
        );
        if let Some(window) = web_sys::window() {
            let _ = window.add_event_listener_with_callback(
                "nm:open-chapter",
                handler.as_ref().unchecked_ref(),
            );
        }
        GLOBAL_LISTENERS.with(|list| {
            list.borrow_mut().push((
                listener_gen,
                "nm:open-chapter".to_string(),
                handler.into_js_value(),
            ))
        });
    }
    // 当前章节 id 落 localStorage：批注弹窗/选区菜单在编辑器组件内，
    // 拿不到页面信号，需要一个跨组件可读的当前章节。
    // 同时派发自定义事件，AI 对话面板据此切换会话（换章不串台）。
    Effect::new(move |_| {
        let chapter_id = selected.get().unwrap_or_default();
        if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            if chapter_id.is_empty() {
                let _ = storage.remove_item("nm:web-rs:current-chapter");
            } else {
                let _ = storage.set_item("nm:web-rs:current-chapter", &chapter_id);
            }
        }
        let detail = js_sys::Object::new();
        let _ = js_sys::Reflect::set(
            &detail,
            &wasm_bindgen::JsValue::from_str("chapterId"),
            &wasm_bindgen::JsValue::from_str(&chapter_id),
        );
        crate::features::editor::dispatch_custom_event(
            "nm:current-chapter-changed",
            detail.as_ref(),
        );
    });
    let content = RwSignal::new(String::new());
    let saving = RwSignal::new(false);
    let save_error = RwSignal::new(None::<String>);
    // 最近一次已落库的 HTML；用信号而非 Rc，因为 Callback 要求 Send + Sync。
    let last_saved: RwSignal<String> = RwSignal::new(String::new());
    let loaded_chapter: RwSignal<Option<String>> = RwSignal::new(None);
    // 当前章节上一次保存时的字数（用于算今日字数增量）。
    let last_words: RwSignal<i64> = RwSignal::new(0);
    // 本次写作会话：开始时刻 + 净增字数（只累加正增量），状态栏据此显示时长与速度。
    let session_start = js_sys::Date::now();
    let session_words = RwSignal::new(0i64);
    // 每 30 秒推一次，让「x 分钟」跟着走（写法与状态栏时钟一致）。
    let session_tick = RwSignal::new(0u32);
    {
        let interval = web_sys::window().and_then(|w| {
            let cb = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || {
                session_tick.update(|value| *value += 1);
            });
            let id = w
                .set_interval_with_callback_and_timeout_and_arguments_0(
                    cb.as_ref().unchecked_ref(),
                    30_000,
                )
                .ok();
            cb.forget();
            id
        });
        on_cleanup(move || {
            if let (Some(window), Some(id)) = (web_sys::window(), interval) {
                window.clear_interval_with_handle(id);
            }
        });
    }
    let session = Signal::derive(move || {
        let _ = session_tick.get();
        let elapsed = ((js_sys::Date::now() - session_start) / 1000.0) as i64;
        (elapsed, session_words.get())
    });
    // 今日字数与目标：从本地 stats 读，写入后随之更新。
    let today_words = RwSignal::new(crate::features::settings::storage::load_today_words());
    let daily_goal = RwSignal::new(crate::features::settings::storage::load_daily_goal());

    // 首次加载：URL 指定章节优先，否则第一章。
    Effect::new(move |_| {
        if let Some(Ok(list)) = chapters.get() {
            if selected.get_untracked().is_none() {
                let wanted = route_chapter_id();
                let target = wanted
                    .and_then(|id| list.iter().find(|c| c.id == id).cloned())
                    .or_else(|| list.first().cloned());
                if let Some(chapter) = target {
                    selected.set(Some(chapter.id.clone()));
                    last_saved.set(chapter.content.clone());
                    content.set(chapter.content.clone());
                    last_words.set(chapter.word_count);
                    loaded_chapter.set(Some(chapter.id.clone()));
                }
            }
        }
    });

    // 切换章节：把该章正文灌入编辑器（EditorHost 以 emitUpdate=false 回填，不触发保存）。
    Effect::new(move |_| {
        let Some(id) = selected.get() else { return };
        if loaded_chapter.get_untracked().as_deref() == Some(id.as_str()) {
            return;
        }
        let Some(Ok(list)) = chapters.get() else { return };
        if let Some(chapter) = list.iter().find(|c| c.id == id) {
            last_saved.set(chapter.content.clone());
            content.set(chapter.content.clone());
            last_words.set(chapter.word_count);
            loaded_chapter.set(Some(id));
        }
    });

    // 自动保存。
    let on_change = Callback::new(move |change: EditorChange| {
        if change.composing || change.chapter_id.is_empty() {
            return;
        }
        if last_saved.get_untracked() == change.html {
            return;
        }
        let pid = project_id();
        if pid.is_empty() {
            return;
        }
        let chapter_id = change.chapter_id.clone();
        let html = change.html.clone();
        let words = change.text_length as i64;
        // 今日字数按「本次 − 上次」的增量累加（删字为负），跨天自动归零。
        // 存本地 `novelmuse:stats`；后端 writing_stats 目前没有写入方。
        let delta = words - last_words.get_untracked();
        last_words.set(words);
        if delta != 0 {
            let total = crate::features::settings::storage::add_today_words(delta);
            today_words.set(total);
            if delta > 0 {
                session_words.update(|value| *value += delta);
            }
        }
        last_saved.set(html.clone());
        saving.set(true);
        save_error.set(None);
        let generation = crate::features::detection::detector::next_save_generation(&pid, &chapter_id);
        spawn_local(async move {
            let body = UpdateChapterBody {
                content: Some(html.clone()),
                word_count: Some(words),
                ..Default::default()
            };
            match update_chapter_with_impact(&pid, &chapter_id, &body).await {
                Ok(result) => {
                    let saved = result.chapter;
                    // 清空正文触发联动清理时给出轻提示，避免用户觉得数据凭空少了。
                    if result.impact.is_some() {
                        notify_chapters_changed();
                        crate::components::push_toast(
                            crate::components::ToastKind::Info,
                            "正文已清空：本章关联的事件、伏笔与出场/物品引用已清理（积分与状态保留）",
                        );
                    }
                    // 自动实体识别（React 版是后台 hook；这里同样只在用户
                    // 在「实体扫描」面板里勾选后才真正发起请求）。
                    crate::features::detection::detector::detection_after_save(
                        &pid,
                        &chapter_id,
                        &html,
                        &saved.title,
                        saved.order,
                    );
                    // 出场章节跟踪：按角色 name + aliases 在本章正文中的出现，维护角色
                    // chapters 里的当前章引用（只增删当前章）；始终执行（不看开关 / AI），
                    // 失败静默，不影响保存。代次按 (project, chapter) 全局单调分配（跨页面
                    // 挂载保留）；成功回调始终交 track_after_save，由 TrackQueue 按章节判定：
                    // 旧代次晚到回调丢弃，最新一次保存失败时上一代成功保存仍会被跟踪。
                    crate::features::detection::detector::track_after_save(
                        &pid,
                        &chapter_id,
                        generation,
                        &html,
                    );
                }
                Err(err) => {
                    // 保存失败：撤销「已保存」标记，下次输入会重试。
                    if last_saved.get_untracked() == html {
                        last_saved.set(String::new());
                    }
                    save_error.set(Some(format!("{}: {}", err.code, err.message)));
                    crate::components::push_toast(
                        crate::components::ToastKind::Error,
                        format!("保存失败：{}", err.message),
                    );
                }
            }
            saving.set(false);
        });
    });

    // 活动栏条目：注册表里当前模式的面板（不含编辑器/章节栏）。
    let activity_items = Signal::derive(move || {
        registry
            .panels_for(project_mode.get())
            .into_iter()
            // 「章节」与「AI 对话」都是普通面板（React 版同样进活动栏），不特殊过滤。
            .filter(|panel| panel.key != EDITOR_TAB.0)
            .map(|panel| ActivityItem {
                key: panel.key.clone(),
                label: panel.label.clone(),
                icon: panel.icon.clone().unwrap_or_else(|| "book-open".into()),
                section: panel.section.clone().unwrap_or_else(|| "其它".into()),
            })
            .collect::<Vec<_>>()
    });
    // 已打开 / 活动面板 key：初值是壳层默认面板，之后由 DockHost 的
    // `on_panels_change` 按 dockview 真实布局回写（关闭标签、切标签都会同步，
    // 不再用「点击过」做近似）。
    let open_keys = RwSignal::new(vec![
        EDITOR_TAB.0.to_string(),
        "chapters".to_string(),
        "ai-chat".to_string(),
    ]);
    let active_key = RwSignal::new(Some(EDITOR_TAB.0.to_string()));
    // 进项目 = 回到「正文」首页：dockview 会恢复上次的布局与活动标签，
    // 上次如果停在「章节」「AI 对话」等面板，进来就不是写作界面。
    // 挂载后稍等一拍（等布局恢复完）再激活编辑区；没有该标签就新建一个。
    {
        let start = wasm_bindgen::closure::Closure::once(|| {
            open_panel(EDITOR_TAB.0);
        });
        if let Some(window) = web_sys::window() {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                start.as_ref().unchecked_ref(),
                350,
            );
        }
        start.forget();
    }
    // 专注模式：隐藏活动栏、标签行与底部面板，只留顶栏 + 正文。
    // 记到 localStorage，刷新后保持（写完一章再退出来，不打断节奏）。
    let focus_mode = RwSignal::new(read_focus_mode());
    // 顶栏「重写」下拉：重写 / 续写 / 润色。
    let rewrite_menu = RwSignal::new(false);

    let current_chapter_title = Signal::derive(move || {
        let id = selected.get();
        chapters
            .get()
            .and_then(|r| r.ok())
            .and_then(|list| list.into_iter().find(|c| Some(c.id.clone()) == id))
            .map(|c| c.title)
            .unwrap_or_else(|| "章节正文".to_string())
    });
    // 当前章「最后修改」文案（状态栏右侧显示；无时间戳时为空串，状态栏不渲染）。
    let current_last_modified = Signal::derive(move || {
        let id = selected.get();
        let updated = chapters
            .get()
            .and_then(|r| r.ok())
            .and_then(|list| list.into_iter().find(|c| Some(c.id.clone()) == id))
            .map(|c| c.updated_at)
            .unwrap_or(0);
        if updated > 0 {
            format!("最后修改 {}", format_clock(updated))
        } else {
            String::new()
        }
    });
    let project_name = Signal::derive(move || {
        meta.get()
            .and_then(|r| r.ok())
            .map(|m| m.name)
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "砚舟".to_string())
    });
    // 项目总字数：章节列表求和，但**当前章用编辑器里的最新字数**覆盖
    // （chapters 资源不会因自动保存而刷新，否则要等重新拉列表才变）。
    let word_count = Signal::derive(move || {
        let Some(Ok(list)) = chapters.get() else {
            return 0;
        };
        let active = selected.get();
        let live_words = last_words.get();
        list.iter()
            .map(|chapter| {
                if Some(chapter.id.clone()) == active {
                    live_words
                } else {
                    chapter.word_count
                }
            })
            .sum::<i64>()
    });
    // 快捷短语计数：细条右侧显示。自定义短语增删会派发 nm:quick-phrases-changed。
    //
    // ★ 监听必须随页面一起摘掉：闭包持有 `phrase_bump`，页面卸载后信号销毁，
    //   事件再来一次就会访问已释放的 reactive value 并 panic。
    let phrase_bump = RwSignal::new(0u32);
    {
        let handler = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || {
            phrase_bump.try_update(|n| *n += 1);
        });
        if let Some(window) = web_sys::window() {
            let _ = window.add_event_listener_with_callback(
                "nm:quick-phrases-changed",
                handler.as_ref().unchecked_ref(),
            );
        }
        GLOBAL_LISTENERS.with(|list| {
            list.borrow_mut().push((
                listener_gen,
                "nm:quick-phrases-changed".to_string(),
                handler.into_js_value(),
            ))
        });
    }
    // AI 对话确认写入章节后（`chat::accept_proposal` 派发 `nm:chapter-written`）：
    // 把新正文同步进当前编辑器与章节缓存，否则编辑器停在旧正文上，作者要刷新
    // 页面才能看到改动，「修改对比」右侧（当前正文）也会对不上。
    //
    // ★ 新正文先暂存，等编辑区重新成为活动面板时再灌进编辑器并重拉章节列表：
    //   确认时通常停在「AI 对话」标签，编辑区处于非活动态；此刻直接改 content /
    //   重拉 chapters 会让非活动面板里已释放的响应式作用域被再次触发，WASM
    //   panic（整页停摆，标签也切不动）。等回到编辑区再同步则与正常编辑同一路径。
    let ai_written: RwSignal<Option<(String, String)>> = RwSignal::new(None);
    {
        let handler = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
            move |event: web_sys::Event| {
                let Ok(event) = event.dyn_into::<web_sys::CustomEvent>() else {
                    return;
                };
                let detail = event.detail();
                let read = |key: &str| {
                    js_sys::Reflect::get(&detail, &wasm_bindgen::JsValue::from_str(key))
                        .ok()
                        .and_then(|value| value.as_string())
                        .unwrap_or_default()
                };
                let chapter_id = read("chapterId");
                let html = read("content");
                if chapter_id.is_empty() {
                    return;
                }
                let _ = ai_written.try_set(Some((chapter_id, html)));
            },
        );
        if let Some(window) = web_sys::window() {
            let _ = window.add_event_listener_with_callback(
                "nm:chapter-written",
                handler.as_ref().unchecked_ref(),
            );
        }
        GLOBAL_LISTENERS.with(|list| {
            list.borrow_mut().push((
                listener_gen,
                "nm:chapter-written".to_string(),
                handler.into_js_value(),
            ))
        });
    }
    // 回到编辑区：应用 AI 写入的新正文并重拉章节列表（拿到最新正文与字数）。
    Effect::new(move |_| {
        let Some((chapter_id, html)) = ai_written.get() else {
            return;
        };
        if active_key.get().as_deref() != Some(EDITOR_TAB.0) {
            return;
        }
        ai_written.set(None);
        if selected.get_untracked().as_deref() == Some(chapter_id.as_str()) {
            // 先记 last_saved，避免编辑器回填后被自动保存当成用户输入再 PUT 一次。
            let _ = last_saved.try_set(html.clone());
            // 字数与正常输入同一口径（旧版 htmlToTextLength），否则状态栏
            // 还停在 AI 改前的字数。
            let _ = last_words.try_set(crate::features::editor::html_to_text_length(&html) as i64);
            let _ = content.try_set(html);
        }
        chapters.refetch();
    });
    let phrase_count = LocalResource::new(move || {
        let _ = phrase_bump.get();
        let pid = project_id();
        async move { crate::features::quick_phrases::load_phrases(&pid).await.len() as usize }
    });
    // 快捷短语条：有短语时常驻；0 条时隐藏底部条，改由状态栏「快捷短语」入口展开添加。
    let phrases_open = RwSignal::new(false);

    // 基础标签标题跟随当前章节（React 版同样显示章节名）。
    Effect::new(move |_| {
        let title = selected
            .get()
            .and_then(|id| {
                chapters.get().and_then(|r| r.ok()).and_then(|list| {
                    list.into_iter().find(|c| c.id == id)
                })
            })
            .map(|c| c.title)
            .unwrap_or_else(|| "章节正文".to_string());
        crate::features::shell::set_panel_title("editor", &title);
    });

    // 把当前项目模式写进 localStorage：命令面板按模式过滤面板/命令时需要
    // （它不在项目组件的 owner 里，拿不到这个信号）。
    Effect::new(move |_| {
        if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            let _ = storage.set_item("nm:web-rs:project-mode", project_mode.get().as_str());
        }
    });

    // 专注模式落盘 + Esc 退出。
    Effect::new(move |_| {
        if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            let _ = storage.set_item("nm:web-rs:focus-mode", if focus_mode.get() { "1" } else { "0" });
        }
    });
    install_focus_escape(listener_gen, focus_mode);
    // 离开创作台时摘掉本页挂在 window 上的全局监听（Esc / 短语计数 / 批注数）。
    // 它们捕获了本页信号，若留到下一次事件才访问，会命中已释放的 reactive value。
    let cleanup_gen = listener_gen;
    on_cleanup(move || dispose_listeners_of(cleanup_gen));

    let mode_label = Signal::derive(move || match project_mode.get() {
        ProjectMode::Auto => "AI 写作模式".to_string(),
        ProjectMode::Manual => "手写模式".to_string(),
    });

    // Auto 模式使用专用工作台（三栏：对话 / 看板 / 正文），与手写台壳互斥。
    let is_auto = Signal::derive(move || project_mode.get() == ProjectMode::Auto);

    view! {
        <div
            class=move || {
                if focus_mode.get() {
                    "shell-root is-focus"
                } else {
                    "shell-root"
                }
            }
            style=move || if is_auto.get() { "display:none" } else { "" }
        >
            <header class="shell-topbar" role="banner">
                <div class="shell-topbar-left">
                    <a
                        href="/bookshelf"
                        class="nm-btn-apple-icon-sm"
                        title="返回书架"
                        aria-label="返回"
                    >
                        <Icon name="arrow-left" size=15/>
                    </a>
                    <nav class="shell-breadcrumb" aria-label="面包屑">
                        <a class="shell-breadcrumb-root" href="/bookshelf">
                            {move || project_name.get()}
                        </a>
                        <span class="shell-breadcrumb-sep" aria-hidden="true">"/"</span>
                        <span class="shell-breadcrumb-leaf">
                            {move || current_chapter_title.get()}
                        </span>
                    </nav>
                </div>

                <div></div>

                <div class="shell-topbar-right">
                    <div class="shell-ai-action">
                        <button
                            type="button"
                            class="shell-topbar-text-btn shell-ai-btn"
                            title="AI 改写当前正文：重写 / 续写 / 润色"
                            aria-label="重写"
                            aria-haspopup="menu"
                            aria-expanded=move || if rewrite_menu.get() { "true" } else { "false" }
                            on:click={
                                let content = content;
                                move |_| {
                                    // 主按钮直接执行「重写」；右侧下拉再给续写 / 润色。
                                    let body = content.get_untracked();
                                    if !body.trim().is_empty() {
                                        let text = format!(
                                            "请重写下面这一段正文，保持原意、优化表达，直接给出改写后的完整段落：\n\n{}",
                                            crate::features::ai::html_to_plain(&body)
                                        );
                                        crate::features::ai::queue_rewrite(text);
                                    }
                                    open_panel("ai-chat");
                                    active_key.set(Some("ai-chat".to_string()));
                                }
                            }
                        >
                            <Icon name="sparkles" size=13/>
                            <span>"重写"</span>
                        </button>
                        <button
                            type="button"
                            class="shell-topbar-text-btn shell-ai-caret"
                            aria-label="更多 AI 改写方式"
                            title="续写 / 润色"
                            aria-haspopup="menu"
                            aria-expanded=move || if rewrite_menu.get() { "true" } else { "false" }
                            on:click=move |_| rewrite_menu.update(|open| *open = !*open)
                        >
                            <Icon name="chevron-down" size=12/>
                        </button>
                        <Show when=move || rewrite_menu.get()>
                            <div
                                class="shell-ai-backdrop"
                                on:click=move |_| rewrite_menu.set(false)
                            ></div>
                            <div class="shell-ai-menu" role="menu" aria-label="AI 改写方式">
                                {[
                                    ("重写", "保持原意，优化表达", "请重写下面这一段正文，保持原意、优化表达，直接给出改写后的完整段落：\n\n"),
                                    ("续写", "顺着上文继续写", "请续写下面这段正文，保持文风、人物语气与情节连贯，直接给出续写内容：\n\n"),
                                    ("润色", "优化用词与节奏", "请润色下面这段正文，保持原意与信息不变，优化用词、节奏与表达，直接给出润色后的完整段落：\n\n"),
                                ]
                                .iter()
                                .map(|(label, hint, prefix)| {
                                    let label = *label;
                                    let hint = *hint;
                                    let prefix = *prefix;
                                    view! {
                                        <button
                                            type="button"
                                            role="menuitem"
                                            class="shell-ai-menu-item"
                                            on:click={
                                                let content = content;
                                                move |_| {
                                                    rewrite_menu.set(false);
                                                    let body = content.get_untracked();
                                                    if !body.trim().is_empty() {
                                                        let text = format!(
                                                            "{prefix}{}",
                                                            crate::features::ai::html_to_plain(&body)
                                                        );
                                                        crate::features::ai::queue_rewrite(text);
                                                    }
                                                    open_panel("ai-chat");
                                                    active_key.set(Some("ai-chat".to_string()));
                                                }
                                            }
                                        >
                                            <span>{label}</span>
                                            <small>{hint}</small>
                                        </button>
                                    }
                                })
                                .collect_view()}
                            </div>
                        </Show>
                    </div>
                    <button
                        type="button"
                        class="shell-topbar-text-btn"
                        title="专注模式：隐藏活动栏与标签行，只留正文（Esc 退出）"
                        aria-label="专注模式"
                        aria-pressed=move || focus_mode.get()
                        on:click=move |_| focus_mode.update(|value| *value = !*value)
                    >
                        <Show
                            when=move || focus_mode.get()
                            fallback=|| view! { <Icon name="maximize-2" size=13/> }
                        >
                            <Icon name="minimize-2" size=13/>
                        </Show>
                        <span>{move || if focus_mode.get() { "退出专注" } else { "专注" }}</span>
                    </button>
                    <button
                        type="button"
                        class="shell-topbar-text-btn"
                        title="切换夜间模式"
                        aria-label="夜间模式"
                        on:click=move |_| {
                            let dark = web_sys::window()
                                .and_then(|w| w.document())
                                .and_then(|d| d.document_element())
                                .map(|el| el.class_list().contains("dark"))
                                .unwrap_or(false);
                            crate::features::settings::storage::apply_theme(
                                &crate::features::settings::storage::read_theme().0,
                                if dark {
                                    crate::features::settings::storage::ColorMode::Light
                                } else {
                                    crate::features::settings::storage::ColorMode::Dark
                                },
                            );
                        }
                    >
                        <Icon name="moon" size=13/>
                        <span>"夜间"</span>
                    </button>
                    <span class="shell-topbar-divider" aria-hidden="true"></span>
                    <a
                        href="/settings"
                        class="nm-btn-apple-icon-sm"
                        title="设置"
                        aria-label="设置"
                        on:mouseenter=move |_| crate::services::cache::prefetch_settings()
                        on:pointerdown=move |_| crate::services::cache::prefetch_settings()
                        on:click=move |_| crate::features::settings::remember_settings_return_path()
                    >
                        <Icon name="settings" size=15/>
                    </a>
                </div>
            </header>

            <main class="shell-main">
                <div class="dock-shell">
                    <ActivityBar
                        items=activity_items.get()
                        active=Signal::from(active_key)
                        open=Signal::from(open_keys)
                        on_select=Callback::new(move |key: String| {
                            let is_open = open_keys.get_untracked().iter().any(|item| item == &key);
                            let is_active =
                                active_key.get_untracked().as_deref() == Some(key.as_str());
                            // 已打开且正聚焦时再点收起；否则打开/聚焦（固定侧栏也一样，
                            // 否则点「章节」「AI 对话」只会关掉侧栏，永远不会选中高亮）。
                            if is_open && is_active {
                                close_panel(&key);
                            } else {
                                open_panel(&key);
                            }
                        })
                    />
                    <div class="dock-main">
                        <DockHost
                            // v2：默认三栏布局（左章节 / 中正文 / 右 AI 对话）。
                            // 换键让旧版单组标签布局失效一次，之后仍照常持久化。
                            storage_key=format!("project:v2:{}", project_id())
                            panels=panel_specs
                            initial=vec![
                                "editor".to_string(),
                                "chapters".to_string(),
                                "ai-chat".to_string(),
                            ]
                            on_panels_change=Callback::new(
                                move |(open_ids, active_id): (Vec<String>, Option<String>)| {
                                    open_keys.set(open_ids);
                                    active_key.set(active_id);
                                },
                            )
                            render={
                                let pid = project_id();
                                let on_change = on_change.clone();
                                Rc::new(move |key: String, _element: web_sys::HtmlElement| {
                                    render_panel(
                                        &key,
                                        &pid,
                                        selected,
                                        content,
                                        chapters,
                                        save_error,
                                        on_change.clone(),
                                    )
                                })
                            }
                        />
                    </div>
                    <div
                        class="dock-bottom-area"
                        style=move || {
                            if phrase_count.get().unwrap_or(0) > 0 || phrases_open.get() {
                                ""
                            } else {
                                "display:none"
                            }
                        }
                    >
                        <BottomPanel
                            quick_phrase_count=Signal::derive(move || phrase_count.get().unwrap_or(0))
                            open=phrases_open
                        >
                            <crate::features::quick_phrases::QuickPhraseSection project_id=project_id()/>
                        </BottomPanel>
                    </div>
                </div>
            </main>

            <StatusBar
                saving=Signal::from(saving)
                word_count=word_count
                mode_label=mode_label
                today_words=Signal::from(today_words)
                daily_goal=Signal::from(daily_goal)
                session=session
                last_modified=current_last_modified
                quick_phrase_count=Signal::derive(move || phrase_count.get().unwrap_or(0))
                on_open_phrases=Callback::new(move |_| phrases_open.update(|open| *open = !*open))
            />
        </div>

        // Auto 模式：渲染专用工作台（手写台壳隐藏但保持挂载，切回时不丢状态）。
        {move || {
            if is_auto.get() {
                view! {
                    <crate::features::auto::AutoWorkbench
                        project_id=project_id()
                        project_name=project_name.get()
                    />
                }
                .into_any()
            } else {
                ().into_any()
            }
        }}
    }
}

/// 面板 key → 内容。编辑器/各资料面板共用同一套渲染规则，
/// 供 DockHost 的 init 回调调用（每个面板挂载时一次）。
fn render_panel(
    key: &str,
    pid: &str,
    selected: RwSignal<Option<String>>,
    content: RwSignal<String>,
    chapters: LocalResource<Result<Vec<Chapter>, ApiError>>,
    save_error: RwSignal<Option<String>>,
    on_change: Callback<EditorChange>,
) -> AnyView {
    let pid = pid.to_string();
    // 页面视图开关：同一面板 owner 内建一次，PageView/PageViewToggle 共享。
    let page_view = crate::features::editor::use_page_view();
    // 「修改对比」分屏态：点标题行按钮切换（编辑器原地分成左右两半对照），切章时自动退出。
    let diff_open = RwSignal::new(false);
    Effect::new(move |_| {
        let _ = selected.get();
        diff_open.set(false);
    });
    match key {
        "outline" => view! { <div class="p-4"><OutlinePanel project_id=pid/></div> }.into_any(),
        "timeline" => view! { <div class="p-4"><TimelinePanel project_id=pid/></div> }.into_any(),
        "notes" => view! { <div class="p-4"><NotesPanel project_id=pid/></div> }.into_any(),
        "reference" | "references" => view! { <div class="p-4"><ReferencesPanel project_id=pid/></div> }.into_any(),
        "snapshots" => view! { <div class="p-4"><SnapshotsPanel project_id=pid/></div> }.into_any(),
        "characters" => view! { <div class="p-4"><CharactersPanel project_id=pid/></div> }.into_any(),
        "locations" => view! { <div class="p-4"><LocationsPanel project_id=pid/></div> }.into_any(),
        "items" => view! { <div class="p-4"><ItemsPanel project_id=pid/></div> }.into_any(),
        "events" => view! { <div class="p-4"><EventsPanel project_id=pid/></div> }.into_any(),
        "foreshadows" => view! { <div class="p-4"><ForeshadowsPanel project_id=pid/></div> }.into_any(),
        "earmarks" => view! { <div class="p-4"><EarmarksPanel project_id=pid/></div> }.into_any(),
        "annotations" => view! { <div class="p-4"><AnnotationsPanel project_id=pid/></div> }.into_any(),
        "stats" => view! { <div class="p-4"><StatsPanel project_id=pid/></div> }.into_any(),
        "credits" => view! { <div class="p-4"><CreditsPanel project_id=pid/></div> }.into_any(),
        "export" => view! { <div class="p-4"><ExportPanel project_id=pid/></div> }.into_any(),
        "relationGraph" => view! { <div class="p-4"><RelationGraphPanel project_id=pid/></div> }.into_any(),
        "storyMap" => view! { <div class="p-4"><StoryMapPanel project_id=pid/></div> }.into_any(),
        "ai-chat" => view! { <div class="h-full min-h-0"><AiChatPanel project_id=pid/></div> }.into_any(),
        // 技能库（Auto 工作台的「技能库」面板也指向这里）。
        "skills" | "skill-library" => view! { <div class="h-full min-h-0"><SkillsPanel/></div> }.into_any(),
        "creative" => view! {
            <div class="h-full min-h-0"><crate::features::creative::CreativePanel project_id=pid/></div>
        }.into_any(),
        "bookscan" => view! {
            <div class="h-full min-h-0"><crate::features::bookscan::BookScanPanel project_id=pid/></div>
        }.into_any(),
        "tomatodl" => view! {
            <div class="h-full min-h-0"><crate::features::tomatodl::TomatoDlPanel project_id=pid/></div>
        }.into_any(),
        "search" => view! { <div class="p-4"><crate::features::search::SearchPanel/></div> }.into_any(),
        // Auto 工作台的 8 个面板（sidecar 未启动时各面板自己显示 503 提示）。
        "pipeline" | "discussion" | "chapterPlan" | "entities" | "memory" | "manuscript"
        | "health" => crate::features::auto::auto_panel(key, pid)
            .unwrap_or_else(|| view! { <div class="p-4 text-sm text-muted-foreground">"面板不可用"</div> }.into_any()),
        // 正文：章节切换必须重挂编辑器——引擎的 chapterId 在挂载时固定，
        // 否则切章后的保存会写回旧章节。
        // 章节栏与编辑区共用同一份章节资源：这里新建/删除/重排后，
        // 编辑区那份列表会一起刷新（否则新章节点不开）。
        "chapters" => view! {
            <div class="h-full min-h-0 overflow-hidden">
                <ChaptersPanel project_id=pid selected=selected chapters_shared=chapters/>
            </div>
        }.into_any(),
        "detection" => view! { <div class="p-4">{crate::features::detection::detection_panel(pid)}</div> }.into_any(),
        // 三个内置插件面板（发布中心 / 字体排版 / 势力）。
        "publish" | "typography" | "factions" => crate::features::plugin_panels::plugin_panel(key, pid)
            .unwrap_or_else(|| view! { <div class="p-4 text-sm text-muted-foreground">"面板不可用"</div> }.into_any()),
        "editor" | "" => view! {
            // 响应式：selected 由章节栏/URL 异步写入，面板挂载时可能还是 None。
            {move || match selected.get() {
            None => view! {
                <div class="flex h-full items-center justify-center text-sm text-muted-foreground">
                    {move || match chapters.get() {
                        None => view! { <Spinner/> }.into_any(),
                        Some(_) => view! {
                            <span>"左侧新建或选择一个章节开始写作"</span>
                        }.into_any(),
                    }}
                </div>
            }
            .into_any(),
            Some(chapter_id) => {
                // 章节信息条：标题 + 章序/批注数（字数在状态栏、最后修改移到了
                // 状态栏右侧，标题下不再重复字数统计）。
                let chapter = chapters.get().and_then(|r| r.ok()).and_then(|list| {
                    list.into_iter().find(|c| c.id == chapter_id)
                });
                let title = chapter.as_ref().map(|c| c.title.clone()).unwrap_or_default();
                let order = chapter.as_ref().map(|c| c.order).unwrap_or(0);
                let project_id = pid.clone();
                let chapter_id_for_diff = chapter_id.clone();
                view! {
                    // w-full 不能省：`.nm-dock-panel` 是纵向 flex，这个块如果只是
                    // `mx-auto` + `align-self:auto`，宽度会被当成 fit-content ——
                    // 于是「编辑区宽度」反过来由正文内容决定。页面视图下正文宽度
                    // 又由 `--nm-page-fit`（按外层宽度算）决定，形成回授：每 500ms
                    // 量一次、缩一截，打开页面视图时看到的就是一帧一帧地缩小。
                    <div class=move || {
                        if diff_open.get() {
                            "mx-auto w-full max-w-5xl px-8 py-6"
                        } else {
                            // 编辑态撑满停靠面板：正文下方的空白也属于稿纸，
                            // 否则信纸横线只铺到正文末尾就断了。
                            "mx-auto flex h-full min-h-0 w-full max-w-xl flex-col px-8 py-6"
                        }
                    }>
                        <h1
                            class="font-serif"
                            style="font-size:1.75rem;font-weight:700;letter-spacing:.04em;margin-bottom:.4rem"
                        >
                            {title.clone()}
                        </h1>
                        <div class="mb-6 flex flex-wrap items-center gap-3 text-xs text-muted-foreground">
                            <span title="章节在全书中的排序">"章序 " {order}</span>
                            <AnnotationCount project_id=project_id chapter_id=chapter_id.clone()/>
                            <crate::features::editor::PageViewToggle enabled=page_view/>
                            <crate::features::editor::ChapterDiffButton open=diff_open/>
                        </div>
                        // 对照开启时保留编辑器挂载，只隐藏，退出对照后原样显示。
                        <div
                            class="flex min-h-0 flex-1 flex-col"
                            style=move || if diff_open.get() { "display:none" } else { "" }
                        >
                        // 编辑器增强（headless / 浮层）：查找替换、选区气泡菜单、AI 续写。
                        <crate::features::editor::FindReplaceBar/>
                        <crate::features::editor::SelectionMenu/>
                        <crate::features::editor::AnnotationDialog project_id=pid.clone()/>
                        <crate::features::editor::AnnotationLayer
                            project_id=pid.clone()
                            chapter_id=chapter_id.clone()
                        />
                        <crate::features::editor::GhostText
                            project_id=pid.clone()
                            chapter_id=chapter_id.clone()
                            chapter_title=title.clone()
                        />
                        <Show when=move || save_error.get().is_some()>
                            <div class="mb-4 rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive">
                                {move || save_error.get().unwrap_or_default()}
                            </div>
                        </Show>
                        <crate::features::editor::PageView enabled=page_view>
                            <EditorHost
                                content=content
                                chapter_id=chapter_id.clone()
                                on_change=on_change
                                placeholder="开始写这一章…".to_string()
                            />
                        </crate::features::editor::PageView>
                        </div>
                        <Show when=move || diff_open.get()>
                            <crate::features::editor::ChapterDiffPanel
                                chapter_id=chapter_id_for_diff.clone()
                                content=content
                                on_close=Callback::new(move |_| diff_open.set(false))
                            />
                        </Show>
                    </div>
                }
                .into_any()
            }
            .into_any(),
            }}
        }.into_any(),
        // 注册表里有、但 Rust 侧尚未实现内容的插件面板：明确占位。
        other => view! {
            <div class="p-6">
                <div class="rounded-xl border border-dashed border-border px-6 py-12 text-center">
                    <div class="text-base font-medium text-foreground">{other.to_string()}</div>
                    <p class="mt-2 text-sm text-muted-foreground">
                        "该插件面板的 Rust 实现尚未接入（F8 后续批次）。"
                    </p>
                </div>
            </div>
        }
        .into_any(),
    }
}

/// 章节头里的「批注 N」：拉取项目批注并按章节过滤，监听变更事件刷新。
#[component]
fn AnnotationCount(project_id: String, chapter_id: String) -> impl IntoView {
    let project_id = StoredValue::new(project_id);
    let chapter_id = StoredValue::new(chapter_id);
    let bump = RwSignal::new(0u32);

    {
        let handler = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || {
            bump.try_update(|n| *n += 1);
        });
        if let Some(window) = web_sys::window() {
            let _ = window.add_event_listener_with_callback(
                "nm:annotations-changed",
                handler.as_ref().unchecked_ref(),
            );
        }
        GLOBAL_LISTENERS.with(|list| {
            list.borrow_mut().push((
                current_listener_gen(),
                "nm:annotations-changed".to_string(),
                handler.into_js_value(),
            ))
        });
    }

    let count = LocalResource::new(move || {
        let _ = bump.get();
        let pid = project_id.get_value();
        let cid = chapter_id.get_value();
        async move {
            crate::features::entities::annotations::list_annotations(&pid)
                .await
                .map(|list| list.into_iter().filter(|a| a.chapter_id == cid).count())
                .unwrap_or(0)
        }
    });

    view! {
        <span title="本章批注数">
            "批注 " {move || count.get().unwrap_or(0)}
        </span>
    }
}

/// 毫秒时间戳 → 本地 `HH:MM`；0 或非法值显示 `—`。
fn format_clock(ms: i64) -> String {
    if ms <= 0 {
        return "—".to_string();
    }
    let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(ms as f64));
    format!("{:02}:{:02}", date.get_hours() as u32 % 24, date.get_minutes())
}

// ---------------------------------------------------------------------------
// 专注模式
// ---------------------------------------------------------------------------

fn read_focus_mode() -> bool {
    web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|s| s.get_item("nm:web-rs:focus-mode").ok().flatten())
        .map(|value| value == "1")
        .unwrap_or(false)
}


/// 装全局 Esc 监听；**必须在离开项目页时卸掉**。
///
/// ★ 曾经的 bug：监听器挂在 window 上、持有 `focus_mode` 这个组件内信号。
///   离开项目页后信号随 owner 一起销毁，监听却还活着 —— 之后按任意键都会
///   访问已释放的 reactive value，WASM panic，整页渲染被打断（表现为
///   「设置进不去」「GitHub 点了没反应」）。
///
/// `on_cleanup` 要求 `Send + Sync`，`Closure` 不满足，所以监听存进
/// `thread_local`；页面卸载时由 `on_cleanup` 调 [`dispose_listeners_of`]
/// 按代次解绑，只摘自己那一代。
fn install_focus_escape(gen: u64, focus_mode: RwSignal<bool>) {
    use wasm_bindgen::JsCast;
    // 同一时刻只保留一个 Esc 监听：装新的之前先摘旧的（不论代次）。
    dispose_focus_escape();
    let handler = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(
        move |event: web_sys::KeyboardEvent| {
            // `try_get_untracked`：信号已销毁时返回 None，不 panic。
            if event.key() == "Escape" && focus_mode.try_get_untracked().unwrap_or(false) {
                focus_mode.try_set(false);
            }
        },
    );
    if let Some(window) = web_sys::window() {
        let _ = window.add_event_listener_with_callback(
            "keydown",
            handler.as_ref().unchecked_ref(),
        );
    }
    FOCUS_ESC.with(|slot| *slot.borrow_mut() = Some((gen, handler)));
}

thread_local! {
    /// 监听代次计数器（每次进入项目页 +1）。
    static LISTENER_GEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// 当前项目页的代次：嵌套组件注册监听时打标签用。
    static CURRENT_LISTENER_GEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// 当前生效的 Esc 监听（同一时刻只允许一个）：(代次, 闭包)。
    static FOCUS_ESC: std::cell::RefCell<Option<(u64, wasm_bindgen::closure::Closure<dyn FnMut(web_sys::KeyboardEvent)>)>> =
        const { std::cell::RefCell::new(None) };
}

thread_local! {
    /// 项目页挂在 window 上的全局事件监听：(代次, 事件名, 闭包)。
    ///
    /// 这些闭包捕获组件内的信号，页面卸载后必须一并摘掉，否则事件再来
    /// 就会访问已销毁的 reactive value 并 panic（整页渲染被打断）。
    /// 用 `Vec` 而不是单个槽位：项目页里同时存在多个（短语计数、批注数）。
    static GLOBAL_LISTENERS: std::cell::RefCell<Vec<(u64, String, wasm_bindgen::JsValue)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// 分配新的监听代次。
fn next_listener_gen() -> u64 {
    LISTENER_GEN.with(|gen| {
        let next = gen.get().wrapping_add(1);
        gen.set(next);
        next
    })
}

/// 当前项目页的代次（嵌套组件注册监听时打标签用）。
fn current_listener_gen() -> u64 {
    CURRENT_LISTENER_GEN.with(|gen| gen.get())
}

/// 解绑并释放**指定代次**的全局监听。项目页卸载时调用。
///
/// 只摘自己那一代：项目页直接跳项目页时，新页的监听可能先装、
/// 旧页的 cleanup 后跑，按代次过滤才不会误删新页的监听。
fn dispose_listeners_of(gen: u64) {
    use wasm_bindgen::JsCast;
    FOCUS_ESC.with(|slot| {
        let mut slot = slot.borrow_mut();
        let is_ours = matches!(slot.as_ref(), Some((tag, _)) if *tag == gen);
        if is_ours {
            if let Some((_, previous)) = slot.take() {
                if let Some(window) = web_sys::window() {
                    let _ = window.remove_event_listener_with_callback(
                        "keydown",
                        previous.as_ref().unchecked_ref(),
                    );
                }
            }
        }
    });

    let removed: Vec<(u64, String, wasm_bindgen::JsValue)> = GLOBAL_LISTENERS.with(|list| {
        let mut list = list.borrow_mut();
        let mut keep = Vec::with_capacity(list.len());
        let mut removed = Vec::new();
        for entry in list.drain(..) {
            if entry.0 == gen {
                removed.push(entry);
            } else {
                keep.push(entry);
            }
        }
        *list = keep;
        removed
    });
    if let Some(window) = web_sys::window() {
        for (_, event, handler) in removed {
            let _ = window.remove_event_listener_with_callback(&event, handler.unchecked_ref());
        }
    }
}

/// 解绑并释放当前的 Esc 监听（重装前清理，不做代次判断）。
fn dispose_focus_escape() {
    use wasm_bindgen::JsCast;
    FOCUS_ESC.with(|slot| {
        if let Some((_, previous)) = slot.borrow_mut().take() {
            if let Some(window) = web_sys::window() {
                let _ = window.remove_event_listener_with_callback(
                    "keydown",
                    previous.as_ref().unchecked_ref(),
                );
            }
        }
    });
}
