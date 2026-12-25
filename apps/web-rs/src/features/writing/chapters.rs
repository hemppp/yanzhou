//! 章节栏：卷 → 章 两级结构（列表 / 新建 / 切换 / 重命名 / 软删除 / 回收站还原 / 重排 / 分卷）。
//!
//! - 卷只负责「分组 + 排序」：展示顺序 = 卷序 → 卷内章序 → 未分卷（排在最后）；
//! - 没有任何卷时保持原来的扁平列表（老项目零变化）；
//! - 章节正文编辑由 editor 模块负责；这里只消费章节与卷的元数据。
//!
//! 设计稿：`docs/design/chapter-volume-management-design.md`。

use std::collections::HashSet;

use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

use crate::components::{push_toast, EmptyState, ErrorBanner, Spinner, ToastKind};
use crate::services::ApiError;

use super::api::{
    create_chapter, create_volume, delete_chapter, delete_volume, empty_trash, hard_delete_chapter,
    list_chapters, list_trash, list_volumes, move_chapter, reorder_chapters, reorder_volumes,
    restore_chapter, update_chapter, update_volume, CreateChapterBody, CreateVolumeBody,
    UpdateChapterBody, UpdateVolumeBody,
};
use super::models::{Chapter, Volume};
use super::ui::{format_timestamp, InlineError};

/// 「未分卷」分组在折叠集合里的固定 key（卷 id 都是 UUID，不会撞）。
const UNGROUPED_KEY: &str = "__ungrouped__";

/// 字数展示：一万以下「N 字」，以上「X.X 万字」。
fn format_words(words: i64) -> String {
    if words >= 10_000 {
        format!("{:.1} 万字", words as f64 / 10_000.0)
    } else {
        format!("{words} 字")
    }
}

/// 一个展示分组：`volume = None` 表示「未分卷」。
#[derive(Clone)]
struct ChapterGroup {
    volume: Option<Volume>,
    chapters: Vec<Chapter>,
}

/// 把章节按卷分组：卷按传入顺序（后端已按 `order` 升序）；未分卷 / 指向未知卷的章节归入最后一组。
fn build_groups(volumes: &[Volume], chapters: &[Chapter]) -> Vec<ChapterGroup> {
    let mut groups: Vec<ChapterGroup> = volumes
        .iter()
        .map(|volume| ChapterGroup {
            volume: Some(volume.clone()),
            chapters: Vec::new(),
        })
        .collect();
    let mut ungrouped: Vec<Chapter> = Vec::new();
    for chapter in chapters {
        let matched = chapter.volume_id.as_deref().and_then(|vid| {
            groups
                .iter()
                .position(|group| group.volume.as_ref().is_some_and(|v| v.id == vid))
        });
        match matched {
            Some(index) => groups[index].chapters.push(chapter.clone()),
            None => ungrouped.push(chapter.clone()),
        }
    }
    if !ungrouped.is_empty() {
        groups.push(ChapterGroup {
            volume: None,
            chapters: ungrouped,
        });
    }
    groups
}

fn group_word_count(group: &ChapterGroup) -> i64 {
    group.chapters.iter().map(|c| c.word_count).sum()
}

#[component]
pub fn ChaptersPanel(
    project_id: String,
    /// 与 editor 共享的当前章节；未传入时面板内部维护。
    #[prop(optional)]
    selected: Option<RwSignal<Option<String>>>,
    /// 项目页那份章节列表资源；传入后本面板的增删改重排会作用到同一份数据，
    /// 编辑器才能立刻看到新章节（不传则面板自己拉一份）。
    #[prop(optional)]
    chapters_shared: Option<LocalResource<Result<Vec<Chapter>, ApiError>>>,
) -> impl IntoView {
    let project_id = StoredValue::new(project_id);
    let selected = selected.unwrap_or_else(|| RwSignal::new(None));
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);

    // 点章节 = 切到正文：先选中，再把编辑区标签聚焦（关掉了就重新打开）。
    // 只改 `selected` 的话，编辑区标签被关掉或在别的标签后面时，用户点完
    // 看不到任何变化 —— 这是「点章节没跳转」的直接原因。
    let open_chapter = move |id: String| {
        selected.set(Some(id));
        crate::features::shell::open_panel("editor");
    };

    let chapters = chapters_shared.unwrap_or_else(|| {
        LocalResource::new(move || {
            let pid = project_id.get_value();
            async move { list_chapters(&pid).await }
        })
    });

    // 卷列表（面板私有：只有章节栏消费）。
    let volumes = LocalResource::new(move || {
        let pid = project_id.get_value();
        async move { list_volumes(&pid).await }
    });

    // 折叠的卷（key = 卷 id 或 UNGROUPED_KEY）。仅本次面板挂载期间有效。
    let collapsed = RwSignal::new(HashSet::<String>::new());
    let toggle_collapse = Callback::new(move |key: String| {
        collapsed.update(|set| {
            if !set.remove(&key) {
                set.insert(key);
            }
        });
    });

    let (show_trash, set_show_trash) = signal(false);
    // 「移到其他卷」下拉：全局同一时刻只展开一行（值为章节 id）。
    let moving_chapter = RwSignal::new(None::<String>);
    // 删除卷的确认弹窗（应用内模态，替换浏览器原生 confirm）。
    let pending_delete_volume = RwSignal::new(None::<Volume>);
    // 打开弹窗前聚焦的元素：弹窗关闭后把焦点还回去（无障碍）。
    let delete_volume_trigger = StoredValue::new(None::<web_sys::Element>);
    let new_volume_btn_ref = NodeRef::<leptos::html::Button>::new();
    let trash = LocalResource::new(move || {
        let open = show_trash.get();
        let pid = project_id.get_value();
        async move {
            if open {
                list_trash(&pid).await
            } else {
                Ok(Vec::new())
            }
        }
    });

    // ---- 新建章节（表单在底部；`new_volume` 是表单里选的所属卷） ----
    let (creating, set_creating) = signal(false);
    let (new_title, set_new_title) = signal(String::new());
    let (new_volume, set_new_volume) = signal(None::<String>);
    let open_create = move |volume: Option<String>| {
        set_new_volume.set(volume);
        set_new_title.set(String::new());
        set_creating.set(true);
    };
    let submit_create = move |_| {
        let title = new_title.get_untracked().trim().to_string();
        if title.is_empty() {
            error.set(Some("请输入章节名".into()));
            return;
        }
        if busy.get_untracked() {
            return;
        }
        let pid = project_id.get_value();
        let next_order = chapters
            .get_untracked()
            .and_then(|result| result.ok())
            .map(|list| list.iter().map(|c| c.order).max().unwrap_or(0) + 1)
            .unwrap_or(1);
        let volume_id = new_volume.get_untracked();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            let body = CreateChapterBody {
                project_id: pid.clone(),
                title,
                content: Some(String::new()),
                order: next_order,
                word_count: Some(0),
                summary: None,
                status: Some("draft".into()),
                label: None,
                pov: None,
                volume_id: volume_id.clone(),
            };
            match create_chapter(&pid, &body).await {
                Ok(chapter) => {
                    set_new_title.set(String::new());
                    set_creating.set(false);
                    chapters.refetch();
                    // 新建的章节若落在折叠的卷里，展开它保证可见。
                    if let Some(vid) = volume_id {
                        collapsed.update(|set| {
                            set.remove(&vid);
                        });
                    }
                    // 新建后直接切到正文，省得再点一次。
                    open_chapter(chapter.id);
                }
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    };

    // ---- 新建卷 ----
    let (creating_volume, set_creating_volume) = signal(false);
    let (new_volume_title, set_new_volume_title) = signal(String::new());
    let submit_create_volume = move |_| {
        if busy.get_untracked() {
            return;
        }
        let pid = project_id.get_value();
        let title = new_volume_title.get_untracked().trim().to_string();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            let body = CreateVolumeBody {
                project_id: pid.clone(),
                title,
            };
            match create_volume(&pid, &body).await {
                Ok(_) => {
                    set_new_volume_title.set(String::new());
                    set_creating_volume.set(false);
                    // 第一个卷会自动收纳现有未分卷章节：章节列表一起刷新。
                    chapters.refetch();
                    volumes.refetch();
                }
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    };

    // ---- 重命名章节 ----
    let editing = RwSignal::new(None::<String>);
    let edit_title = RwSignal::new(String::new());
    let on_rename = Callback::new(move |(id, title): (String, String)| {
        let title = title.trim().to_string();
        if title.is_empty() {
            error.set(Some("章节名不能为空".into()));
            return;
        }
        let pid = project_id.get_value();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            let body = UpdateChapterBody {
                title: Some(title),
                ..Default::default()
            };
            match update_chapter(&pid, &id, &body).await {
                Ok(_) => {
                    editing.set(None);
                    chapters.refetch();
                }
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    });

    // ---- 重命名卷 ----
    let editing_volume = RwSignal::new(None::<String>);
    let edit_volume_title = RwSignal::new(String::new());
    let on_rename_volume = Callback::new(move |(id, title): (String, String)| {
        let title = title.trim().to_string();
        if title.is_empty() {
            error.set(Some("卷名不能为空".into()));
            return;
        }
        let pid = project_id.get_value();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            let body = UpdateVolumeBody { title: Some(title) };
            match update_volume(&pid, &id, &body).await {
                Ok(_) => {
                    editing_volume.set(None);
                    volumes.refetch();
                }
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    });

    // ---- 删除章节（软删除 → 回收站） ----
    let on_delete = Callback::new(move |id: String| {
        let pid = project_id.get_value();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match delete_chapter(&pid, &id).await {
                Ok(_) => {
                    if selected.get_untracked().as_deref() == Some(id.as_str()) {
                        selected.set(None);
                    }
                    chapters.refetch();
                    trash.refetch();
                }
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    });

    // ---- 删除卷（卷内章节回到「未分卷」，不删章节） ----
    // 两步走：点卷头 ✕ 先打开应用内确认弹窗，确认后再发删除请求。
    // 弹窗关闭后把焦点还给触发按钮；卷已被删时退回到「＋ 新建卷」。
    // 背景 inert 由 Effect 在下一微任务才移除，所以焦点归还延到下一帧，
    // 否则触发按钮仍在 inert 子树里，focus() 会被浏览器忽略。
    let focus_after_delete_modal = move || {
        let Some(win) = web_sys::window() else {
            return;
        };
        let cb = wasm_bindgen::closure::Closure::once(move || {
            if let Some(el) = delete_volume_trigger.get_value() {
                if el.is_connected() {
                    if let Some(html) = el.dyn_ref::<web_sys::HtmlElement>() {
                        let _ = html.focus();
                        return;
                    }
                }
            }
            if let Some(btn) = new_volume_btn_ref.get() {
                let _ = btn.focus();
            }
        });
        let _ = win.request_animation_frame(cb.as_ref().unchecked_ref());
        cb.forget();
    };
    // 确认删除卷后触发按钮随列表刷新被移除，焦点直接落到「＋ 新建卷」；
    // 该按钮始终存在，不必等 refetch 完成，避免焦点先落到即将卸载的节点。
    let focus_new_volume_after_delete = move || {
        let Some(win) = web_sys::window() else {
            return;
        };
        let cb = wasm_bindgen::closure::Closure::once(move || {
            if let Some(btn) = new_volume_btn_ref.get() {
                let _ = btn.focus();
            }
        });
        let _ = win.request_animation_frame(cb.as_ref().unchecked_ref());
        cb.forget();
    };
    let close_delete_volume = Callback::new(move |_: ()| {
        pending_delete_volume.set(None);
        focus_after_delete_modal();
    });
    let on_delete_volume = Callback::new(move |id: String| {
        let Some(Ok(list)) = volumes.get_untracked() else {
            return;
        };
        if let Some(volume) = list.into_iter().find(|v| v.id == id) {
            delete_volume_trigger.set_value(
                web_sys::window()
                    .and_then(|w| w.document())
                    .and_then(|d| d.active_element()),
            );
            error.set(None);
            pending_delete_volume.set(Some(volume));
        }
    });
    let confirm_delete_volume = Callback::new(move |_: ()| {
        let Some(volume) = pending_delete_volume.get_untracked() else {
            return;
        };
        if busy.get_untracked() {
            return;
        }
        let id = volume.id.clone();
        let title = volume.title.clone();
        let pid = project_id.get_value();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match delete_volume(&pid, &id).await {
                Ok(_) => {
                    pending_delete_volume.set(None);
                    focus_new_volume_after_delete();
                    chapters.refetch();
                    volumes.refetch();
                    push_toast(ToastKind::Success, format!("已删除卷「{title}」"));
                }
                // 失败时保留弹窗，错误显示在弹窗内（不会被 fixed 遮罩挡住）。
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    });

    // ---- 章节重排（分组内上移 / 下移一格；跨卷请用「移到卷」） ----
    let on_move = Callback::new(move |(id, delta): (String, i32)| {
        let Some(Ok(list)) = chapters.get_untracked() else {
            return;
        };
        let Some(Ok(vols)) = volumes.get_untracked() else {
            return;
        };
        let groups = build_groups(&vols, &list);
        // 展平为全书顺序（卷序 → 卷内章序 → 未分卷），只在所在分组内交换相邻两章。
        let mut ids: Vec<String> = Vec::new();
        for group in &groups {
            let mut group_ids: Vec<String> =
                group.chapters.iter().map(|c| c.id.clone()).collect();
            if let Some(index) = group_ids.iter().position(|item| item == &id) {
                let target = index as i32 + delta;
                if target < 0 || target as usize >= group_ids.len() {
                    // 已在该分组的边界：不跨卷移动。
                    return;
                }
                group_ids.swap(index, target as usize);
            }
            ids.extend(group_ids);
        }
        let Some(anchor) = ids.first().cloned() else {
            return;
        };
        let pid = project_id.get_value();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match reorder_chapters(&pid, &anchor, ids).await {
                Ok(_) => chapters.refetch(),
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    });

    // ---- 移动章节到其他卷（或未分卷）：后端会把它放到目标分组末尾并重排全书 ----
    let on_move_to_volume = Callback::new(move |(id, volume_id): (String, Option<String>)| {
        // 目标卷名用于 toast 反馈；移动前先查，避免 refetch 后拿不到旧列表。
        let target_title = volume_id.as_deref().and_then(|vid| {
            volumes
                .get_untracked()
                .and_then(|result| result.ok())
                .and_then(|list| list.into_iter().find(|v| v.id == vid))
                .map(|v| v.title)
        });
        let target_vid = volume_id.clone();
        let pid = project_id.get_value();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match move_chapter(&pid, &id, volume_id.as_deref()).await {
                Ok(_) => {
                    moving_chapter.set(None);
                    // 目标卷若处于折叠状态，自动展开，避免章节「移过去就消失」。
                    if let Some(vid) = target_vid {
                        collapsed.update(|set| {
                            set.remove(&vid);
                        });
                    }
                    chapters.refetch();
                    volumes.refetch();
                    let label = target_title
                        .map(|title| format!("已移到「{title}」"))
                        .unwrap_or_else(|| "已移到「未分卷」".to_string());
                    push_toast(ToastKind::Success, label);
                }
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    });

    // ---- 卷排序（上移 / 下移）：后端按新卷序重排章节 order ----
    let on_move_volume = Callback::new(move |(id, delta): (String, i32)| {
        let Some(Ok(vols)) = volumes.get_untracked() else {
            return;
        };
        let mut ids: Vec<String> = vols.iter().map(|v| v.id.clone()).collect();
        let Some(index) = ids.iter().position(|item| item == &id) else {
            return;
        };
        let target = index as i32 + delta;
        if target < 0 || target as usize >= ids.len() {
            return;
        }
        ids.swap(index, target as usize);
        let anchor = ids.first().cloned().unwrap_or_default();
        if anchor.is_empty() {
            return;
        }
        let pid = project_id.get_value();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match reorder_volumes(&pid, &anchor, ids).await {
                Ok(_) => {
                    chapters.refetch();
                    volumes.refetch();
                }
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    });

    // ---- 回收站 ----
    let on_restore = Callback::new(move |id: String| {
        // 还原前记下章节原来所在的卷：还原后展开该卷并给出反馈。
        let restore_target = trash
            .get_untracked()
            .and_then(|result| result.ok())
            .and_then(|list| list.into_iter().find(|c| c.id == id))
            .map(|c| (c.volume_id, c.title));
        let pid = project_id.get_value();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match restore_chapter(&pid, &id).await {
                Ok(_) => {
                    let (volume_id, title) = restore_target.unwrap_or((None, String::new()));
                    if let Some(vid) = volume_id {
                        collapsed.update(|set| {
                            set.remove(&vid);
                        });
                    }
                    chapters.refetch();
                    trash.refetch();
                    let chapter_name = if title.is_empty() {
                        "章节".to_string()
                    } else {
                        format!("「{title}」")
                    };
                    push_toast(ToastKind::Success, format!("已还原{chapter_name}"));
                }
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    });

    let on_hard_delete = Callback::new(move |id: String| {
        let pid = project_id.get_value();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match hard_delete_chapter(&pid, &id).await {
                Ok(_) => trash.refetch(),
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    });

    let on_empty = Callback::new(move |_: ()| {
        let pid = project_id.get_value();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match empty_trash(&pid).await {
                Ok(_) => trash.refetch(),
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    });

    let toggle_trash = move |_| {
        let open = !show_trash.get_untracked();
        set_show_trash.set(open);
        if open {
            trash.refetch();
        }
    };

    // 底部「＋ 新建章节」：默认归到当前章节所在的卷（当前章节未分卷就是未分卷），
    // 没有选中章节时才落到最后一个卷，否则未分卷。
    let open_create_default = move |_| {
        let vols = volumes
            .get_untracked()
            .and_then(|result| result.ok())
            .unwrap_or_default();
        let current: Option<Option<String>> = selected.get_untracked().and_then(|sid| {
            chapters
                .get_untracked()
                .and_then(|result| result.ok())
                .and_then(|list| list.into_iter().find(|c| c.id == sid))
                .map(|c| c.volume_id)
        });
        let default_volume = match current {
            Some(volume_id) => volume_id,
            None => vols.last().map(|v| v.id.clone()),
        };
        open_create(default_volume);
    };

    // 弹窗打开时给背景内容加 inert：焦点与读屏都只落在弹窗内。
    // 用 Effect 直接增删属性（HTML 布尔属性看「存在与否」，不能写 inert="false"）。
    let panel_body_ref = NodeRef::<leptos::html::Div>::new();
    Effect::new(move |_| {
        let open = show_trash.get() || pending_delete_volume.get().is_some();
        if let Some(el) = panel_body_ref.get() {
            let el: &web_sys::Element = &el;
            if open {
                let _ = el.set_attribute("inert", "");
            } else {
                let _ = el.remove_attribute("inert");
            }
        }
    });

    view! {
        <div class="sidebar-chapter-panel h-full flex flex-col font-[family-name:var(--yz-font-ui)]" aria-label="章节侧边栏">
            <div node_ref=panel_body_ref class="flex min-h-0 flex-1 flex-col">
            <div class="flex h-[33px] shrink-0 items-center justify-between px-3">
                <span class="flex items-center gap-1.5 text-xs font-semibold text-tone">
                    "章节"
                </span>
                <span class="mc-num rounded-chip px-1.5 py-0.5 text-[11px] text-tone-2">
                    {move || match (chapters.get(), volumes.get()) {
                        (Some(Ok(list)), Some(Ok(vols))) if !vols.is_empty() => {
                            format!("{} 章 · {} 卷", list.len(), vols.len())
                        }
                        (Some(Ok(list)), _) => format!("{} 章", list.len()),
                        _ => "—".to_string(),
                    }}
                </span>
            </div>

            <InlineError message=error/>

            <div class="flex-1 overflow-y-auto mc-scrollbar py-3">
                {move || match (chapters.get(), volumes.get()) {
                    (None, _) | (_, None) => view! { <Spinner/> }.into_any(),
                    (Some(Err(err)), _) => view! { <ErrorBanner error=err/> }.into_any(),
                    (_, Some(Err(err))) => view! { <ErrorBanner error=err/> }.into_any(),
                    (Some(Ok(list)), Some(Ok(vols))) if list.is_empty() && vols.is_empty() => view! {
                        <EmptyState
                            title="尚未创建章节".to_string()
                            hint="点击下方「新建章节」开始第一章，或先「新建卷」按卷管理".to_string()
                        />
                    }.into_any(),
                    (Some(Ok(list)), Some(Ok(vols))) => {
                        let groups = build_groups(&vols, &list);
                        let has_volumes = !vols.is_empty();
                        let vols_len = vols.len();
                        // 行数据放进 StoredValue（Copy 句柄）：view! 的子闭包必须实现 Fn，
                        // 不能把捕获的 Vec 直接 move 出去。
                        let vols_sv = StoredValue::new(vols.clone());
                        view! {
                            <div class="space-y-2 px-2">
                                {groups.into_iter().enumerate().map(|(group_index, group)| match group.volume.clone() {
                                    Some(volume) => {
                                        let vid_for_show = volume.id.clone();
                                        let vid_for_click = StoredValue::new(volume.id.clone());
                                        let rows_visible = move || !collapsed.get().contains(&vid_for_show);
                                        let chapter_count = group.chapters.len();
                                        let words = group_word_count(&group);
                                        let rows_sv = StoredValue::new(group.chapters.clone());
                                        let contains_selected = Signal::derive(move || {
                                            selected.get().is_some_and(|sid| {
                                                rows_sv.with_value(|rows| rows.iter().any(|c| c.id == sid))
                                            })
                                        });
                                        let can_move_up = group_index > 0;
                                        let can_move_down = group_index + 1 < vols_len;
                                        let volume_title_id = format!("volume-title-{}", volume.id);
                                        let volume_title_for_btn = if volume.title.is_empty() {
                                            "未命名卷".to_string()
                                        } else {
                                            volume.title.clone()
                                        };
                                        view! {
                                            // 卷块：左侧石青竖脊标出「这一卷的范围」，卷内章节缩进落在同一底色区里。
                                            <div
                                                role="group"
                                                aria-labelledby=volume_title_id
                                                class="yz-cv-group overflow-hidden rounded-lg border-l-2 border-l-[hsl(var(--yz-azurite)/0.6)] bg-[hsl(var(--yz-sunken)/0.35)]"
                                            >
                                                <VolumeHeader
                                                    volume=volume
                                                    chapter_count=chapter_count
                                                    word_count=words
                                                    collapsed=collapsed
                                                    editing=editing_volume
                                                    edit_title=edit_volume_title
                                                    busy=busy
                                                    can_move_up=can_move_up
                                                    can_move_down=can_move_down
                                                    contains_selected=contains_selected
                                                    on_toggle=toggle_collapse
                                                    on_rename=on_rename_volume
                                                    on_delete=on_delete_volume
                                                    on_move=on_move_volume
                                                    on_add_chapter=Callback::new(move |vid: String| open_create(Some(vid)))
                                                />
                                                <Show when=rows_visible>
                                                    <div class="mt-0.5 space-y-0.5 pb-1 pl-1.5 pr-1">
                                                        <div role="list" class="space-y-0.5">
                                                            {rows_sv.with_value(|rows| {
                                                                let len = rows.len();
                                                                rows.iter().cloned().enumerate().map(|(idx, chapter)| view! {
                                                                    <ChapterRow
                                                                        chapter=chapter
                                                                        volumes=vols_sv.get_value()
                                                                        selected=selected
                                                                        editing=editing
                                                                        edit_title=edit_title
                                                                        busy=busy
                                                                        moving=moving_chapter
                                                                        is_first=idx == 0
                                                                        is_last=idx + 1 == len
                                                                        on_rename=on_rename
                                                                        on_delete=on_delete
                                                                        on_move=on_move
                                                                        on_move_to_volume=on_move_to_volume
                                                                        on_open=Callback::new(move |id: String| open_chapter(id))
                                                                    />
                                                                }).collect_view()
                                                            })}
                                                        </div>
                                                        <button
                                                            type="button"
                                                            class="w-full rounded-chip px-2 py-1 text-left text-[11px] text-muted-foreground transition-colors hover:bg-[hsl(var(--yz-sunken)/0.9)] hover:text-tone focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                                                            title="在本卷新建章节"
                                                            aria-label=format!("在卷「{volume_title_for_btn}」中新建章节")
                                                            on:click=move |_| open_create(Some(vid_for_click.get_value()))
                                                        >
                                                            "＋ 在本卷新建章节"
                                                        </button>
                                                    </div>
                                                </Show>
                                            </div>
                                        }.into_any()
                                    }
                                    None => {
                                        // 未分卷：只有存在卷时才显示分组头；否则保持原来的扁平列表。
                                        // 视觉上用「虚线左脊 + 无实底」与真正的卷区分开：它不是一卷，只是兜底分组。
                                        let rows_visible = move || !collapsed.get().contains(UNGROUPED_KEY);
                                        let chapter_count = group.chapters.len();
                                        let words = group_word_count(&group);
                                        let rows_sv = StoredValue::new(group.chapters.clone());
                                        view! {
                                            <div
                                                role=move || has_volumes.then_some("group")
                                                aria-labelledby=move || has_volumes.then_some("ungrouped-title")
                                                class=move || if has_volumes {
                                                    "yz-cv-group overflow-hidden rounded-lg border-l-2 border-dashed border-l-[hsl(var(--yz-line-strong))]"
                                                } else {
                                                    "yz-cv-group"
                                                }
                                            >
                                                {has_volumes.then(|| view! {
                                                    <div class="flex w-full items-center gap-1 border-b border-b-[hsl(var(--yz-line)/0.6)] bg-[hsl(var(--yz-sunken)/0.25)]">
                                                        <button
                                                            type="button"
                                                            class="flex min-w-0 flex-1 items-center gap-1.5 rounded-chip px-2 py-1.5 text-left outline-none transition-colors hover:bg-[hsl(var(--yz-sunken)/0.7)] focus-visible:ring-2 focus-visible:ring-ring"
                                                            title="未归入任何卷的章节；点击折叠 / 展开"
                                                            aria-expanded=move || (!collapsed.get().contains(UNGROUPED_KEY)).to_string()
                                                            on:click=move |_| toggle_collapse.run(UNGROUPED_KEY.to_string())
                                                        >
                                                            <span class="w-4 shrink-0 text-center text-[11px] text-tone-3">
                                                                {move || if collapsed.get().contains(UNGROUPED_KEY) { "▸" } else { "▾" }}
                                                            </span>
                                                            <span class="min-w-0 flex-1">
                                                                <span id="ungrouped-title" class="block truncate text-xs font-medium text-tone-2">"未分卷"</span>
                                                                <span class="mt-0.5 block text-[11px] text-muted-foreground">
                                                                    {format!("{} 章 · {}", chapter_count, format_words(words))}
                                                                </span>
                                                            </span>
                                                        </button>
                                                    </div>
                                                })}
                                                <Show when=move || !has_volumes || rows_visible()>
                                                    <div class=move || if has_volumes {
                                                        "mt-0.5 space-y-0.5 pb-1 pl-1.5 pr-1"
                                                    } else {
                                                        "space-y-0.5"
                                                    }>
                                                        <div role="list" class="space-y-0.5">
                                                            {rows_sv.with_value(|rows| {
                                                                let len = rows.len();
                                                                rows.iter().cloned().enumerate().map(|(idx, chapter)| view! {
                                                                    <ChapterRow
                                                                        chapter=chapter
                                                                        volumes=vols_sv.get_value()
                                                                        selected=selected
                                                                        editing=editing
                                                                        edit_title=edit_title
                                                                        busy=busy
                                                                        moving=moving_chapter
                                                                        is_first=idx == 0
                                                                        is_last=idx + 1 == len
                                                                        on_rename=on_rename
                                                                        on_delete=on_delete
                                                                        on_move=on_move
                                                                        on_move_to_volume=on_move_to_volume
                                                                        on_open=Callback::new(move |id: String| open_chapter(id))
                                                                    />
                                                            }).collect_view()
                                                        })}
                                                        </div>
                                                    </div>
                                                </Show>
                                            </div>
                                        }.into_any()
                                    }
                                }).collect_view()}
                            </div>
                        }.into_any()
                    }
                }}
            </div>

            <div class="shrink-0 border-t px-3 py-2" style="border-color: hsl(var(--paper-line, var(--border)))">
                <Show when=move || creating_volume.get()>
                    <div class="mb-2 space-y-2 animate-slide-up">
                        <input
                            class="w-full rounded-md border border-input bg-background px-2.5 py-1.5 text-xs outline-none focus:ring-2 focus:ring-ring"
                            placeholder="卷名（留空自动命名「第 N 卷」）"
                            aria-label="卷名"
                            prop:value=move || new_volume_title.get()
                            on:input=move |ev| set_new_volume_title.set(event_target_value(&ev))
                            on:keydown=move |ev| {
                                if ev.key() == "Enter" {
                                    submit_create_volume(());
                                }
                            }
                        />
                        <Show when=move || volumes.get().map(|r| r.map(|l| l.is_empty()).unwrap_or(false)).unwrap_or(false)>
                            <p class="text-[11px] leading-relaxed text-muted-foreground">
                                "首个卷会自动收纳当前全部未分卷章节"
                            </p>
                        </Show>
                        <div class="flex items-center gap-1.5">
                            <button
                                class="nm-btn-apple nm-btn-apple-primary flex-1 justify-center text-xs py-1.5"
                                disabled=move || busy.get()
                                on:click=move |_| submit_create_volume(())
                            >
                                {move || if busy.get() { "创建中…" } else { "创建卷" }}
                            </button>
                            <button
                                class="nm-btn-apple-icon-sm"
                                aria-label="取消新建卷"
                                title="取消新建卷"
                                on:click=move |_| {
                                    set_creating_volume.set(false);
                                    set_new_volume_title.set(String::new());
                                }
                            >
                                "✕"
                            </button>
                        </div>
                    </div>
                </Show>

                <Show when=move || creating.get()>
                    <div class="mb-2 space-y-2 animate-slide-up">
                        <input
                            class="w-full rounded-md border border-input bg-background px-2.5 py-1.5 text-xs outline-none focus:ring-2 focus:ring-ring"
                            placeholder="章节名"
                            aria-label="章节名"
                            prop:value=move || new_title.get()
                            on:input=move |ev| set_new_title.set(event_target_value(&ev))
                            on:keydown=move |ev| {
                                if ev.key() == "Enter" {
                                    submit_create(());
                                }
                            }
                        />
                        <div>
                            <label class="mb-1 block text-[11px] text-muted-foreground" for="new-chapter-volume">
                                "所属卷"
                            </label>
                            <select
                                id="new-chapter-volume"
                                class="w-full rounded-md border border-input bg-background px-2 py-1.5 text-xs outline-none focus:ring-2 focus:ring-ring"
                                title="所属卷"
                                aria-label="所属卷"
                                prop:value=move || new_volume.get().unwrap_or_default()
                                on:change=move |ev| {
                                    let value = event_target_value(&ev);
                                    set_new_volume.set(if value.is_empty() { None } else { Some(value) });
                                }
                            >
                                // 选项晚于 prop:value 渲染时 select.value 可能被清空，
                                // 因此每个 option 再用响应式 selected 绑定一次。
                                <option value="" selected=move || new_volume.get().is_none()>
                                    "未分卷"
                                </option>
                                <optgroup label="卷">
                                    {move || match volumes.get() {
                                        Some(Ok(list)) => list
                                            .into_iter()
                                            .map(|volume| {
                                                let vid = volume.id.clone();
                                                view! {
                                                    <option
                                                        value=volume.id.clone()
                                                        selected=move || new_volume.get().as_deref() == Some(vid.as_str())
                                                    >
                                                        {volume.title.clone()}
                                                    </option>
                                                }
                                            })
                                            .collect_view()
                                            .into_any(),
                                        _ => ().into_any(),
                                    }}
                                </optgroup>
                            </select>
                        </div>
                        <div class="flex items-center gap-1.5">
                            <button
                                class="nm-btn-apple nm-btn-apple-primary flex-1 justify-center text-xs py-1.5"
                                disabled=move || busy.get()
                                on:click=move |_| submit_create(())
                            >
                                {move || if busy.get() { "创建中…" } else { "创建章节" }}
                            </button>
                            <button
                                class="nm-btn-apple-icon-sm"
                                aria-label="取消新建"
                                title="取消新建"
                                on:click=move |_| {
                                    set_creating.set(false);
                                    set_new_title.set(String::new());
                                }
                            >
                                "✕"
                            </button>
                        </div>
                    </div>
                </Show>
                <div class="flex items-center gap-1.5">
                    <button
                        class="nm-btn-apple nm-btn-apple-secondary flex-1 justify-center text-xs py-2"
                        title="新建章节"
                        aria-label="新建章节"
                        on:click=open_create_default
                    >
                        <span>"＋ 新建章节"</span>
                    </button>
                    <button
                        node_ref=new_volume_btn_ref
                        class="nm-btn-apple nm-btn-apple-secondary flex-1 justify-center text-xs py-2"
                        title="新建卷"
                        aria-label="新建卷"
                        on:click=move |_| {
                            let next = !creating_volume.get_untracked();
                            set_creating_volume.set(next);
                            if !next {
                                set_new_volume_title.set(String::new());
                            }
                        }
                    >
                        <span>"＋ 新建卷"</span>
                    </button>
                    <button
                        class="nm-btn-apple-icon-sm shrink-0"
                        aria-label="回收站"
                        title="回收站"
                        on:click=toggle_trash
                    >
                        "🗑"
                    </button>
                </div>
            </div>
            </div>

            <Show when=move || show_trash.get()>
                <div class="nm-modal-overlay" role="presentation" on:click=move |_| set_show_trash.set(false)>
                    <div
                        class="nm-modal-card w-[520px] max-w-[calc(100vw-32px)] max-h-[70vh] flex flex-col"
                        role="dialog"
                        aria-label="回收站"
                        on:click=move |ev| ev.stop_propagation()
                    >
                        <div class="nm-modal-header flex items-center gap-2">
                            <h2 class="nm-modal-title flex-1">"回收站"</h2>
                            <button
                                class="text-xs px-2 py-1 rounded-xl transition-colors hover:bg-[hsl(var(--cinnabar-pale)/0.6)] disabled:opacity-40"
                                title="清空回收站"
                                aria-label="清空回收站"
                                disabled=move || busy.get() || trash.get().map(|r| r.map(|l| l.is_empty()).unwrap_or(true)).unwrap_or(true)
                                on:click=move |_| on_empty.run(())
                            >
                                "清空"
                            </button>
                            <button class="nm-modal-close" aria-label="关闭" on:click=move |_| set_show_trash.set(false)>
                                "✕"
                            </button>
                        </div>
                        <div class="nm-modal-body flex-1 overflow-y-auto px-2 py-2 space-y-1.5">
                            {move || match trash.get() {
                                None => view! { <Spinner/> }.into_any(),
                                Some(Err(err)) => view! { <ErrorBanner error=err/> }.into_any(),
                                Some(Ok(list)) if list.is_empty() => view! {
                                    <div class="py-8 text-center">
                                        <div class="text-3xl mb-2 opacity-50">"🗑️"</div>
                                        <p class="text-xs text-muted-foreground">"回收站为空"</p>
                                    </div>
                                }.into_any(),
                                Some(Ok(list)) => view! {
                                    <div class="space-y-1.5">
                                        {list.into_iter().map(|chapter| {
                                            let id_restore = chapter.id.clone();
                                            let id_hard = chapter.id.clone();
                                            view! {
                                                <div class="nm-modal-item flex items-center gap-2 rounded-lg px-2 py-1.5">
                                                    <div class="flex-1 min-w-0">
                                                        <div class="text-xs font-medium truncate">
                                                            {if chapter.title.is_empty() { "未命名章节".to_string() } else { chapter.title.clone() }}
                                                        </div>
                                                        <div class="text-xs mt-0.5 flex items-center gap-2 text-muted-foreground">
                                                            <span>{format!("{} 字", chapter.word_count)}</span>
                                                            <span>{chapter.deleted_at.map(format_timestamp).unwrap_or_else(|| "—".into())}</span>
                                                        </div>
                                                    </div>
                                                    <button
                                                        class="shrink-0 flex items-center gap-1 px-2 py-1 text-xs rounded-xl transition-colors hover:bg-[hsl(var(--willow-pale)/0.7)] disabled:opacity-40"
                                                        title="还原章节"
                                                        aria-label="还原章节"
                                                        disabled=move || busy.get()
                                                        on:click=move |_| on_restore.run(id_restore.clone())
                                                    >
                                                        "还原"
                                                    </button>
                                                    <button
                                                        class="shrink-0 p-1 rounded-xl transition-colors hover:bg-[hsl(var(--cinnabar-pale)/0.7)] disabled:opacity-40 text-destructive"
                                                        title="彻底删除"
                                                        aria-label="彻底删除"
                                                        disabled=move || busy.get()
                                                        on:click=move |_| on_hard_delete.run(id_hard.clone())
                                                    >
                                                        "删除"
                                                    </button>
                                                </div>
                                            }
                                        }).collect_view()}
                                    </div>
                                }.into_any(),
                            }}
                        </div>
                        <div class="nm-modal-footer" style="justify-content: flex-start">
                            <span class="text-xs text-muted-foreground">
                                "软删除的章节可随时还原；「删除」将永久移除。"
                            </span>
                        </div>
                    </div>
                </div>
            </Show>

            // 删除卷确认：应用内模态，与回收站共用 nm-modal 样式，替换浏览器原生 confirm。
            <Show when=move || pending_delete_volume.get().is_some()>
                {move || pending_delete_volume.get().map(|volume| {
                    let count = chapters
                        .get()
                        .and_then(|r| r.ok())
                        .map(|list| {
                            list.iter()
                                .filter(|c| c.volume_id.as_deref() == Some(volume.id.as_str()))
                                .count()
                        })
                        .unwrap_or(0);
                    view! {
                        <DeleteVolumeModal
                            volume=volume
                            chapter_count=count
                            busy=busy
                            error=error
                            on_cancel=close_delete_volume
                            on_confirm=confirm_delete_volume
                        />
                    }
                })}
            </Show>
        </div>
    }
}

/// 删除卷确认弹窗：打开自动聚焦「取消」、Tab 焦点陷阱、Escape 取消；
/// 删除失败时错误显示在弹窗内（不会被 fixed 遮罩挡住）。
#[component]
fn DeleteVolumeModal(
    volume: Volume,
    chapter_count: usize,
    busy: RwSignal<bool>,
    error: RwSignal<Option<String>>,
    on_cancel: Callback<()>,
    on_confirm: Callback<()>,
) -> impl IntoView {
    let dialog_ref = NodeRef::<leptos::html::Div>::new();
    let cancel_ref = NodeRef::<leptos::html::Button>::new();

    // 破坏性操作默认落点放在「取消」，避免误按 Enter 直接删卷。
    cancel_ref.on_load(|el| {
        let _ = el.focus();
    });

    let on_keydown = move |ev: web_sys::KeyboardEvent| {
        if ev.key() == "Escape" {
            ev.prevent_default();
            ev.stop_propagation();
            on_cancel.run(());
            return;
        }
        if ev.key() != "Tab" {
            return;
        }
        let Some(dialog) = dialog_ref.get() else {
            return;
        };
        let Ok(list) = dialog.query_selector_all(
            "button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex=\"-1\"])",
        ) else {
            return;
        };
        let count = list.length();
        if count == 0 {
            ev.prevent_default();
            return;
        }
        let item = |index: u32| list.get(index).and_then(|n| n.dyn_into::<web_sys::Element>().ok());
        let (Some(first), Some(last)) = (item(0), item(count - 1)) else {
            return;
        };
        let same = |a: &web_sys::Element, b: &web_sys::Element| -> bool {
            js_sys::Object::is(
                a.unchecked_ref::<wasm_bindgen::JsValue>(),
                b.unchecked_ref::<wasm_bindgen::JsValue>(),
            )
        };
        let focus = |el: &web_sys::Element| {
            if let Some(html) = el.dyn_ref::<web_sys::HtmlElement>() {
                let _ = html.focus();
            }
        };
        let active = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.active_element());
        let Some(active) = active else {
            ev.prevent_default();
            focus(&first);
            return;
        };
        if ev.shift_key() {
            if same(&active, &first) {
                ev.prevent_default();
                focus(&last);
            }
        } else if same(&active, &last) {
            ev.prevent_default();
            focus(&first);
        }
    };

    // 键盘处理挂在 window 上：焦点落到 body（例如删除按钮 busy 后变 disabled）时
    // Escape / Tab 陷阱仍然生效；组件卸载时移除监听。
    {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "keydown",
            move |ev| {
                let ev: web_sys::KeyboardEvent = ev.unchecked_into();
                on_keydown(ev);
            },
        );
        on_cleanup(move || listener.remove());
    }

    let title = if volume.title.is_empty() {
        "未命名卷".to_string()
    } else {
        volume.title.clone()
    };
    let message = if chapter_count > 0 {
        format!(
            "卷内 {chapter_count} 章会移到「未分卷」（回收站里的同卷章节也一样），章节本身不会被删除。"
        )
    } else {
        "卷内没有章节。".to_string()
    };

    view! {
        <div class="nm-modal-overlay" role="presentation" on:click=move |_| on_cancel.run(())>
            <div
                node_ref=dialog_ref
                class="nm-modal-card w-[420px] max-w-[calc(100vw-32px)] flex flex-col"
                role="dialog"
                aria-modal="true"
                aria-labelledby="delete-volume-dialog-title"
                aria-describedby="delete-volume-dialog-desc"
                tabindex="-1"
                on:click=move |ev| ev.stop_propagation()
            >
                <div class="nm-modal-header flex items-center gap-2">
                    <h2 id="delete-volume-dialog-title" class="nm-modal-title flex-1">"删除卷"</h2>
                    <button
                        type="button"
                        class="nm-modal-close"
                        aria-label="关闭"
                        on:click=move |_| on_cancel.run(())
                    >
                        "✕"
                    </button>
                </div>
                <div class="nm-modal-body px-3 py-3 space-y-1.5">
                    <p id="delete-volume-dialog-desc" class="text-xs text-tone">
                        {format!("删除卷「{title}」？")}
                    </p>
                    <p class="text-[11px] leading-relaxed text-muted-foreground">{message}</p>
                    <Show when=move || error.get().is_some()>
                        <div
                            class="rounded-lg border border-destructive/40 bg-destructive/10 px-2 py-1.5 text-[11px] text-destructive"
                            role="alert"
                        >
                            {move || error.get().unwrap_or_default()}
                        </div>
                    </Show>
                </div>
                <div class="nm-modal-footer">
                    <button
                        type="button"
                        node_ref=cancel_ref
                        class="nm-modal-btn"
                        on:click=move |_| on_cancel.run(())
                    >
                        "取消"
                    </button>
                    <button
                        type="button"
                        class="nm-modal-btn border-transparent bg-[hsl(var(--yz-cinnabar))] text-[hsl(var(--yz-on-cinnabar))] hover:bg-[hsl(var(--yz-cinnabar)/0.9)] disabled:opacity-40"
                        disabled=move || busy.get()
                        on:click=move |_| on_confirm.run(())
                    >
                        {move || if busy.get() { "删除中…" } else { "删除卷" }}
                    </button>
                </div>
            </div>
        </div>
    }
}

/// 卷头：折叠按钮 / 卷名（标题宋体）/ 章数 · 字数 / 悬停或聚焦时出现的操作。
#[component]
fn VolumeHeader(
    volume: Volume,
    chapter_count: usize,
    word_count: i64,
    collapsed: RwSignal<HashSet<String>>,
    editing: RwSignal<Option<String>>,
    edit_title: RwSignal<String>,
    busy: RwSignal<bool>,
    can_move_up: bool,
    can_move_down: bool,
    contains_selected: Signal<bool>,
    on_toggle: Callback<String>,
    on_rename: Callback<(String, String)>,
    on_delete: Callback<String>,
    on_move: Callback<(String, i32)>,
    on_add_chapter: Callback<String>,
) -> impl IntoView {
    // 行内事件闭包只捕获 Copy 值（StoredValue / signal / Callback），
    // 避免 view 的 children 闭包退化成正 FnOnce。
    let id = StoredValue::new(volume.id.clone());
    let title = if volume.title.is_empty() {
        "未命名卷".to_string()
    } else {
        volume.title.clone()
    };
    let title_store = StoredValue::new(title.clone());
    let title_view = title.clone();
    let meta = format!("{} 章 · {}", chapter_count, format_words(word_count));

    let start_edit = move |_| {
        edit_title.set(title_store.get_value());
        editing.set(Some(id.get_value()));
    };
    let save_edit = move |_| {
        on_rename.run((id.get_value(), edit_title.get_untracked()));
    };
    let is_collapsed = move || collapsed.get().contains(&id.get_value());
    let is_editing = move || editing.get().as_deref() == Some(id.get_value().as_str());
    let up_title = if can_move_up { "本卷上移" } else { "已是第一卷" };
    let down_title = if can_move_down { "本卷下移" } else { "已是最后一卷" };
    // 供外层 role="group" 的 aria-labelledby 指向（标题展示态与编辑态都挂这个 id）。
    // 放进 StoredValue（Copy）：fallback 闭包与编辑态都要用，避免 String 被 move。
    let title_id = StoredValue::new(format!("volume-title-{}", volume.id));
    let up_label = format!("上移卷「{title}」");
    let down_label = format!("下移卷「{title}」");
    let add_label = format!("在卷「{title}」中新建章节");
    let rename_label = format!("重命名卷「{title}」");
    let delete_label = format!("删除卷「{title}」");

    view! {
        <div class="group flex w-full items-center gap-1 border-b border-b-[hsl(var(--yz-line)/0.6)] bg-[hsl(var(--yz-sunken)/0.55)] pr-1 transition-colors hover:bg-[hsl(var(--yz-sunken)/0.85)]">
            <Show
                when=is_editing
                fallback=move || view! {
                    <button
                        type="button"
                        class="flex min-w-0 flex-1 items-center gap-1.5 rounded-chip px-2 py-1.5 text-left outline-none focus-visible:ring-2 focus-visible:ring-ring"
                        title="点击折叠 / 展开本卷"
                        aria-expanded=move || (!is_collapsed()).to_string()
                        on:click=move |_| on_toggle.run(id.get_value())
                    >
                        <span class="w-4 shrink-0 text-center text-[11px] text-tone-3">
                            {move || if is_collapsed() { "▸" } else { "▾" }}
                        </span>
                        <span class="min-w-0 flex-1">
                            <span class="flex items-center gap-1.5">
                                <span
                                    id=title_id.get_value()
                                    class="truncate font-[family-name:var(--yz-font-display)] text-[13px] font-semibold leading-tight text-tone"
                                >
                                    {title_view.clone()}
                                </span>
                                // 折叠时若本卷包含当前章节，留一枚石青圆点提示「当前章在里面」。
                                <Show when=move || is_collapsed() && contains_selected.get()>
                                    <span
                                        class="h-1.5 w-1.5 shrink-0 rounded-full bg-[hsl(var(--yz-azurite))]"
                                        title="包含当前章节"
                                    ></span>
                                </Show>
                            </span>
                            <span class="mc-num mt-0.5 block text-[11px] text-muted-foreground">
                                {meta.clone()}
                            </span>
                        </span>
                    </button>
                }
            >
                <div id=title_id.get_value() class="flex-1 min-w-0 px-2 py-1.5">
                    <input
                        class="w-full rounded-md border border-input bg-background px-1.5 py-0.5 text-xs outline-none focus:ring-2 focus:ring-ring"
                        aria-label="卷名"
                        prop:value=move || edit_title.get()
                        on:input=move |ev| edit_title.set(event_target_value(&ev))
                        on:keydown=move |ev| {
                            if ev.key() == "Enter" {
                                on_rename.run((id.get_value(), edit_title.get_untracked()));
                            } else if ev.key() == "Escape" {
                                editing.set(None);
                            }
                        }
                    />
                    <div class="mt-1 flex items-center gap-1">
                        <button
                            type="button"
                            class="rounded px-1.5 py-0.5 text-xs bg-primary text-primary-foreground disabled:opacity-40"
                            disabled=move || busy.get()
                            on:click=move |ev| { ev.stop_propagation(); save_edit(()); }
                        >
                            "保存"
                        </button>
                        <button
                            type="button"
                            class="rounded px-1.5 py-0.5 text-xs hover:bg-muted"
                            on:click=move |ev| { ev.stop_propagation(); editing.set(None); }
                        >
                            "取消"
                        </button>
                    </div>
                </div>
            </Show>

            // 操作区：悬停、键盘聚焦（group-focus-within）或无悬停能力的触屏上可见。
            <div class="flex shrink-0 items-center gap-0.5 opacity-0 transition-opacity group-hover:opacity-100 group-focus-within:opacity-100 [@media(hover:none)]:opacity-100">
                <button
                    type="button"
                    class="rounded p-0.5 text-[11px] hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-30 disabled:hover:bg-transparent"
                    title=up_title
                    aria-label=up_label
                    disabled=!can_move_up
                    on:click=move |ev| { ev.stop_propagation(); on_move.run((id.get_value(), -1)); }
                >
                    "↑"
                </button>
                <button
                    type="button"
                    class="rounded p-0.5 text-[11px] hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-30 disabled:hover:bg-transparent"
                    title=down_title
                    aria-label=down_label
                    disabled=!can_move_down
                    on:click=move |ev| { ev.stop_propagation(); on_move.run((id.get_value(), 1)); }
                >
                    "↓"
                </button>
                <button
                    type="button"
                    class="rounded p-0.5 text-[11px] hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                    title="在本卷新建章节"
                    aria-label=add_label
                    on:click=move |ev| { ev.stop_propagation(); on_add_chapter.run(id.get_value()); }
                >
                    "＋"
                </button>
                <button
                    type="button"
                    class="rounded p-0.5 text-[11px] hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                    title="重命名卷"
                    aria-label=rename_label
                    on:click=move |ev| { ev.stop_propagation(); start_edit(()); }
                >
                    "✎"
                </button>
                <button
                    type="button"
                    class="rounded p-0.5 text-[11px] text-destructive hover:bg-destructive/10 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                    title="删除卷（卷内章节移到未分卷）"
                    aria-label=delete_label
                    on:click=move |ev| { ev.stop_propagation(); on_delete.run(id.get_value()); }
                >
                    "✕"
                </button>
            </div>
        </div>
    }
}

#[component]
fn ChapterRow(
    chapter: Chapter,
    /// 可选的目标卷（「移到卷」下拉）；空 = 只有「未分卷」一项。
    volumes: Vec<Volume>,
    selected: RwSignal<Option<String>>,
    editing: RwSignal<Option<String>>,
    edit_title: RwSignal<String>,
    busy: RwSignal<bool>,
    /// 全局「正在选目标卷」的章节 id（同一时刻只展开一行）。
    moving: RwSignal<Option<String>>,
    is_first: bool,
    is_last: bool,
    on_rename: Callback<(String, String)>,
    on_delete: Callback<String>,
    on_move: Callback<(String, i32)>,
    on_move_to_volume: Callback<(String, Option<String>)>,
    /// 点击行 → 切到该章正文（选中 + 聚焦编辑区）。
    on_open: Callback<String>,
) -> impl IntoView {
    // 行内事件闭包只捕获 Copy 值（StoredValue / signal / Callback），
    // 避免 view 的 children 闭包退化成正 FnOnce。
    let id = StoredValue::new(chapter.id.clone());
    let title = if chapter.title.is_empty() {
        "未命名章节".to_string()
    } else {
        chapter.title.clone()
    };
    let title_store = StoredValue::new(title.clone());
    let title_view = title.clone();
    let status = chapter.status_label().to_string();
    let words = chapter.word_count;
    let order = chapter.order;
    let label = chapter.label.clone();
    let current_volume = chapter.volume_id.clone();
    // 下拉框的当前值：用 StoredValue（Copy）避免被 view! 的闭包 move 出去。
    let current_volume_sv = StoredValue::new(chapter.volume_id.clone());
    // 没有任何卷时，「移到其他卷」没有意义（下拉只有当前项「未分卷」），直接隐藏。
    let has_volumes = !volumes.is_empty();

    let is_active = move || selected.get().as_deref() == Some(id.get_value().as_str());
    let is_editing = move || editing.get().as_deref() == Some(id.get_value().as_str());
    let is_moving = move || moving.get().as_deref() == Some(id.get_value().as_str());
    let up_title = if is_first { "已是本卷第一章" } else { "上移" };
    let down_title = if is_last { "已是本卷最后一章" } else { "下移" };
    // 读屏时同名按钮需要能区分是哪一章。
    let up_label = format!("上移章节「{title}」");
    let down_label = format!("下移章节「{title}」");
    let move_label = format!("移动章节「{title}」到其他卷");
    let move_select_label = StoredValue::new(format!("将章节「{title}」移到"));
    let rename_label = format!("重命名章节「{title}」");
    let delete_label = format!("将章节「{title}」移入回收站");

    let start_edit = move |_| {
        edit_title.set(title_store.get_value());
        editing.set(Some(id.get_value()));
    };
    let save_edit = move |_| {
        on_rename.run((id.get_value(), edit_title.get_untracked()));
    };

    view! {
        <div class="yz-cv-row rounded-chip" role="listitem">
            <div class=move || if is_active() {
                "sidebar-chapter-item group flex w-full items-center gap-1 rounded-chip pr-1 text-left transition-colors bg-[hsl(var(--yz-azurite)/0.12)]"
            } else {
                "sidebar-chapter-item group flex w-full items-center gap-1 rounded-chip pr-1 text-left transition-colors hover:bg-[hsl(var(--yz-sunken)/0.8)]"
            }>
                <Show
                    when=is_editing
                    fallback=move || view! {
                        <button
                            type="button"
                            class="flex min-w-0 flex-1 items-center gap-1.5 rounded-chip px-2 py-1.5 text-left outline-none focus-visible:ring-2 focus-visible:ring-ring"
                            aria-current=move || is_active().then_some("true")
                            on:click=move |_| on_open.run(id.get_value())
                        >
                            <span class=move || if is_active() {
                                "mc-num w-6 shrink-0 text-right text-[11px] font-semibold text-[hsl(var(--yz-azurite))]"
                            } else {
                                "mc-num w-6 shrink-0 text-right text-[11px] text-muted-foreground"
                            }>{order}</span>
                            <span class="min-w-0 flex-1">
                                <span class="block truncate text-xs font-medium">{title_view.clone()}</span>
                                <span class="mt-0.5 flex items-center gap-1.5 text-[11px] text-muted-foreground">
                                    <span class="mc-num">{format!("{} 字", words)}</span>
                                    <span class="rounded px-1 bg-muted/70">{status.clone()}</span>
                                    {label.clone().map(|value| view! {
                                        <span class="rounded px-1 bg-muted/70 truncate max-w-[64px]">{value}</span>
                                    })}
                                </span>
                            </span>
                        </button>
                    }
                >
                    <div class="flex-1 min-w-0 px-2 py-1.5">
                        <input
                            class="w-full rounded-md border border-input bg-background px-1.5 py-0.5 text-xs outline-none focus:ring-2 focus:ring-ring"
                            aria-label="章节名"
                            prop:value=move || edit_title.get()
                            on:input=move |ev| edit_title.set(event_target_value(&ev))
                            on:click=move |ev| ev.stop_propagation()
                            on:keydown=move |ev| {
                                if ev.key() == "Enter" {
                                    on_rename.run((id.get_value(), edit_title.get_untracked()));
                                } else if ev.key() == "Escape" {
                                    editing.set(None);
                                }
                            }
                        />
                        <div class="mt-1 flex items-center gap-1">
                            <button
                                type="button"
                                class="rounded px-1.5 py-0.5 text-xs bg-primary text-primary-foreground disabled:opacity-40"
                                disabled=move || busy.get()
                                on:click=move |ev| { ev.stop_propagation(); save_edit(()); }
                            >
                                "保存"
                            </button>
                            <button
                                type="button"
                                class="rounded px-1.5 py-0.5 text-xs hover:bg-muted"
                                on:click=move |ev| { ev.stop_propagation(); editing.set(None); }
                            >
                                "取消"
                            </button>
                        </div>
                    </div>
                </Show>

                <div class="flex shrink-0 items-center gap-0.5 opacity-0 transition-opacity group-hover:opacity-100 group-focus-within:opacity-100 [@media(hover:none)]:opacity-100">
                    <button
                        type="button"
                        class="rounded p-0.5 text-[11px] hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-30 disabled:hover:bg-transparent"
                        title=up_title
                        aria-label=up_label
                        disabled=is_first
                        on:click=move |ev| { ev.stop_propagation(); on_move.run((id.get_value(), -1)); }
                    >
                        "↑"
                    </button>
                    <button
                        type="button"
                        class="rounded p-0.5 text-[11px] hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-30 disabled:hover:bg-transparent"
                        title=down_title
                        aria-label=down_label
                        disabled=is_last
                        on:click=move |ev| { ev.stop_propagation(); on_move.run((id.get_value(), 1)); }
                    >
                        "↓"
                    </button>
                    {has_volumes.then(|| view! {
                        <button
                            type="button"
                            class="rounded p-0.5 text-[11px] hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                            title="移到其他卷"
                            aria-label=move_label.clone()
                            aria-expanded=move || is_moving().to_string()
                            on:click=move |ev| {
                                ev.stop_propagation();
                                let current = id.get_value();
                                moving.update(|v| {
                                    *v = if v.as_deref() == Some(current.as_str()) { None } else { Some(current) };
                                });
                            }
                        >
                            "⇄"
                        </button>
                    })}
                    <button
                        type="button"
                        class="rounded p-0.5 text-[11px] hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                        title="重命名"
                        aria-label=rename_label
                        on:click=move |ev| { ev.stop_propagation(); start_edit(()); }
                    >
                        "✎"
                    </button>
                    <button
                        type="button"
                        class="rounded p-0.5 text-[11px] text-destructive hover:bg-destructive/10 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                        title="移入回收站"
                        aria-label=delete_label
                        on:click=move |ev| { ev.stop_propagation(); on_delete.run(id.get_value()); }
                    >
                        "✕"
                    </button>
                </div>
            </div>

            <Show when=move || has_volumes && is_moving()>
                <div
                    class="mt-0.5 mb-1 flex items-center gap-1.5 rounded-chip bg-[hsl(var(--yz-azurite)/0.08)] px-2 py-1"
                    on:click=move |ev| ev.stop_propagation()
                >
                    <span class="shrink-0 text-[11px] text-muted-foreground">"移到："</span>
                    <select
                        class="min-w-0 flex-1 rounded-md border border-input bg-background px-1.5 py-0.5 text-[11px] outline-none focus:ring-2 focus:ring-ring"
                        aria-label=move_select_label.get_value()
                        title="移到其他卷"
                        prop:value=move || current_volume_sv.get_value().unwrap_or_default()
                        on:change=move |ev| {
                            let value = event_target_value(&ev);
                            let target = if value.is_empty() { None } else { Some(value) };
                            moving.set(None);
                            on_move_to_volume.run((id.get_value(), target));
                        }
                    >
                        <optgroup label="未分卷">
                            <option value="" selected=current_volume.is_none()>"未分卷"</option>
                        </optgroup>
                        <optgroup label="卷">
                            {volumes.clone().into_iter().map(|volume| {
                                let is_current = current_volume.as_deref() == Some(volume.id.as_str());
                                view! {
                                    <option value=volume.id.clone() selected=is_current>{volume.title.clone()}</option>
                                }
                            }).collect_view()}
                        </optgroup>
                    </select>
                </div>
            </Show>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volume(id: &str, order: i64) -> Volume {
        Volume {
            id: id.to_string(),
            title: id.to_string(),
            order,
            ..Default::default()
        }
    }

    fn chapter(id: &str, order: i64, volume_id: Option<&str>) -> Chapter {
        Chapter {
            id: id.to_string(),
            title: id.to_string(),
            order,
            volume_id: volume_id.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn groups_put_volumes_first_in_order_then_ungrouped() {
        let vols = vec![volume("v1", 1), volume("v2", 2)];
        let chs = vec![
            chapter("c1", 1, Some("v1")),
            chapter("c2", 2, Some("v2")),
            chapter("c3", 3, None),
            chapter("c4", 4, Some("v1")),
        ];
        let groups = build_groups(&vols, &chs);
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].volume.as_ref().unwrap().id, "v1");
        let v1_ids: Vec<&str> = groups[0].chapters.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(v1_ids, vec!["c1", "c4"]);
        assert_eq!(groups[1].chapters.len(), 1);
        assert!(groups[2].volume.is_none());
        let ungrouped: Vec<&str> = groups[2].chapters.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ungrouped, vec!["c3"]);
    }

    #[test]
    fn groups_keep_empty_volumes_and_treat_unknown_volume_as_ungrouped() {
        let vols = vec![volume("v1", 1), volume("v2", 2)];
        let chs = vec![chapter("c1", 1, Some("missing"))];
        let groups = build_groups(&vols, &chs);
        assert_eq!(groups.len(), 3);
        assert!(groups[0].chapters.is_empty());
        assert!(groups[1].chapters.is_empty());
        assert!(groups[2].volume.is_none());
        assert_eq!(groups[2].chapters[0].id, "c1");
    }

    #[test]
    fn groups_without_volumes_are_flat_and_omit_ungrouped_header() {
        let groups = build_groups(&[], &[chapter("c1", 1, None), chapter("c2", 2, None)]);
        assert_eq!(groups.len(), 1);
        assert!(groups[0].volume.is_none());
        assert_eq!(groups[0].chapters.len(), 2);
    }
}
