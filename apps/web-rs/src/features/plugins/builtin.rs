//! 内置插件登记（**内置迁移**，不是兼容层）。
//!
//! 对应 React 版这 7 个带 Web 入口的插件：
//!
//! | 插件 | 目录 | Web 入口 |
//! |---|---|---|
//! | `novel.manual.workbench` | manual | `apps/plugins/manual/workbench/web/index.tsx` |
//! | `novel.auto.workbench` | auto | `apps/plugins/auto/workbench/web/index.tsx` |
//! | `novel.publish` | manual | `apps/plugins/manual/publish/web/index.tsx` |
//! | `novel.bookscan` | manual | `apps/plugins/manual/novel.bookscan/web/index.tsx` |
//! | `novel.autowrite` | auto | `apps/plugins/auto/novel.autowrite/web/index.tsx` |
//! | `novel.typography` | shared | `apps/plugins/shared/typography/web/index.tsx` |
//! | `novel.worldbuilding` | manual | `apps/plugins/manual/worldbuilding/src/web/index.tsx` |
//!
//! 当前只登记**元数据 + 扩展点占位**：面板/设置区块渲染为 TODO 占位，命令能真正
//! 打开对应面板（复用注册表的 open 状态）。具体 UI 在 F8 后续批次用 Leptos 重写后，
//! 把 `PanelBody::Placeholder` 替换成 `PanelBody::Custom(...)` 即可，无需改壳层。
//!
//! 动态第三方插件不在这里登记，见 `compat.rs`（iframe 兼容层）。

use leptos::prelude::*;

use super::registry::{PluginRegistry, Unregister};
use super::types::{
    CapabilityDef, CommandDef, EditorExtensionDef, PanelBody, PanelDef, PanelGroup, PanelKind,
    PanelScope, PluginDescriptor, PluginMode, PluginStatus, SelectionActionDef,
    SettingsSectionDef,
};

const MANUAL: PluginMode = PluginMode::Manual;
const AUTO: PluginMode = PluginMode::Auto;
const SHARED: PluginMode = PluginMode::Shared;

fn manual_modes() -> Vec<PluginMode> {
    vec![MANUAL]
}

fn auto_modes() -> Vec<PluginMode> {
    vec![AUTO]
}

fn shared_modes() -> Vec<PluginMode> {
    vec![SHARED]
}

fn todo_body(plugin_id: &str, label: &str) -> PanelBody {
    PanelBody::placeholder(
        plugin_id,
        format!("{label}（TODO）"),
        format!("内置插件 {plugin_id} 的 Web 面尚未迁移到 Rust/Leptos，这是 F8 占位面板。"),
    )
}

/// 构造一个普通项目面板占位。
fn project_panel(
    plugin_id: &str,
    key: &str,
    label: &str,
    icon: &str,
    modes: Vec<PluginMode>,
    order: i32,
    section: Option<&str>,
    width: Option<u32>,
    height: Option<u32>,
) -> PanelDef {
    PanelDef {
        key: key.to_string(),
        label: label.to_string(),
        icon: Some(icon.to_string()),
        kind: PanelKind::Project,
        order,
        width,
        height,
        section: section.map(str::to_string),
        group: None,
        scope: PanelScope::Workspace,
        modes,
        plugin_id: Some(plugin_id.to_string()),
        body: todo_body(plugin_id, label),
    }
}

/// 构造一个内核内置面板槽占位（React `BuiltinPanelDef`）。
fn builtin_panel(
    plugin_id: &str,
    key: &str,
    label: &str,
    icon: &str,
    modes: Vec<PluginMode>,
    order: i32,
    section: Option<&str>,
    width: Option<u32>,
    height: Option<u32>,
) -> PanelDef {
    PanelDef {
        kind: PanelKind::Builtin,
        section: section.map(str::to_string),
        ..project_panel(
            plugin_id, key, label, icon, modes, order, None, width, height,
        )
    }
}

fn todo_settings(
    plugin_id: &str,
    key: &str,
    title: &str,
    description: Option<&str>,
    category: &str,
    modes: Vec<PluginMode>,
) -> SettingsSectionDef {
    let plugin = plugin_id.to_string();
    let title_text = title.to_string();
    SettingsSectionDef {
        key: key.to_string(),
        title: title.to_string(),
        description: description.map(str::to_string),
        icon: None,
        category: Some(category.to_string()),
        order: 0,
        modes,
        render: UnsyncCallback::new(move |_| {
            let plugin = plugin.clone();
            let title = title_text.clone();
            view! {
                <div class="space-y-2 rounded-lg border border-dashed border-border p-4 text-sm">
                    <div class="font-medium text-foreground">{title}</div>
                    <p class="text-muted-foreground">
                        "设置区块迁移中（" {plugin} "）：后续用 Leptos 组件替换此占位。"
                    </p>
                </div>
            }
            .into_any()
        }),
    }
}

/// 命令占位：真正打开注册表里的面板（让骨架可交互）。
fn open_panel_command(
    registry: &PluginRegistry,
    id: &str,
    title: &str,
    keywords: &[&str],
    panel_key: &str,
    modes: Vec<PluginMode>,
) -> CommandDef {
    let registry = *registry;
    let panel_key = panel_key.to_string();
    CommandDef {
        id: id.to_string(),
        title: title.to_string(),
        keywords: keywords.iter().map(|item| (*item).to_string()).collect(),
        order: 0,
        modes,
        run: UnsyncCallback::new(move |_| registry.open_panel(panel_key.clone())),
    }
}

fn noop_extension(key: &str, modes: Vec<PluginMode>) -> EditorExtensionDef {
    EditorExtensionDef {
        key: key.to_string(),
        order: 0,
        modes,
        create: UnsyncCallback::new(|_| {}),
    }
}

fn noop_selection_action(
    key: &str,
    label: &str,
    icon: &str,
    modes: Vec<PluginMode>,
) -> SelectionActionDef {
    SelectionActionDef {
        key: key.to_string(),
        label: label.to_string(),
        icon: Some(icon.to_string()),
        color: None,
        order: 0,
        modes,
        run: UnsyncCallback::new(|_| {}),
    }
}

fn todo_capability(name: &str, owner: &str) -> CapabilityDef {
    CapabilityDef {
        name: name.to_string(),
        description: Some(format!("{owner} 提供的 {name} 占位实现（迁移中）")),
        provider: UnsyncCallback::new(|_| {}),
    }
}

fn descriptor(
    id: &str,
    display_name: &str,
    dir: PluginMode,
    web_entry: &str,
    notes: &str,
) -> PluginDescriptor {
    PluginDescriptor {
        id: id.to_string(),
        display_name: display_name.to_string(),
        modes: vec![dir],
        web_entry: web_entry.to_string(),
        status: PluginStatus::BuiltinTodo,
        notes: Some(notes.to_string()),
    }
}

/// 7 个有 Web 面的内置插件的描述（迁移台账）。
/// 番茄藏书已改为 server-rs 内置 Rust 模块，不再登记为插件。
pub fn builtin_plugin_descriptors() -> Vec<PluginDescriptor> {
    vec![
        descriptor(
            "novel.manual.workbench",
            "手写台",
            MANUAL,
            "apps/plugins/manual/workbench/web/index.tsx",
            "19 个项目面板（React 13 + Rust 补充 6）+ chapters / ai-chat 内置槽 + 3 个 AI 能力。",
        ),
        descriptor(
            "novel.auto.workbench",
            "AI 写作工作台",
            AUTO,
            "apps/plugins/auto/workbench/web/index.tsx",
            "8 个 auto 面板 + 工作台壳 + 3 个 AI 能力（工作台壳暂以面板占位表达）。",
        ),
        descriptor(
            "novel.publish",
            "发布中心",
            MANUAL,
            "apps/plugins/manual/publish/web/index.tsx",
            "面板 + 设置区块 + 命令。",
        ),
        descriptor(
            "novel.bookscan",
            "扫榜拆书",
            MANUAL,
            "apps/plugins/manual/novel.bookscan/web/index.tsx",
            "真实 UI 在参考书「拆书」标签内；本插件只注册命令。",
        ),
        descriptor(
            "novel.autowrite",
            "自动写作引擎",
            AUTO,
            "apps/plugins/auto/novel.autowrite/web/index.tsx",
            "Web 面只注册 21 个技能图标；主体在服务端。",
        ),
        descriptor(
            "novel.typography",
            "字体排版",
            SHARED,
            "apps/plugins/shared/typography/web/index.tsx",
            "面板 + 设置区块 + 命令（样式注入）。",
        ),
        descriptor(
            "novel.worldbuilding",
            "世界观建造师",
            MANUAL,
            "apps/plugins/manual/worldbuilding/src/web/index.tsx",
            "示例级插件：面板 + 命令 + 编辑器扩展 + 选区动作。",
        ),
    ]
}

/// 登记全部内置插件（元数据 + 扩展点占位）。
///
/// 返回撤销句柄；内置插件通常与页面同生命周期，调用方可直接忽略返回值。
/// 若重复调用，同名条目会走注册表的「后者覆盖并警告」逻辑。
pub fn register_builtin(registry: &PluginRegistry) -> Vec<Unregister> {
    let mut handles = Vec::new();

    // 1) 迁移台账：7 个插件描述（番茄藏书已改为 Rust 内置模块，不在台账内）。
    for plugin in builtin_plugin_descriptors() {
        handles.push(registry.register_plugin(plugin));
    }

    // 2) 手写台面板：React 版 13 个（apps/plugins/manual/workbench/web/panels.tsx）
    //    + Rust 侧补充 6 个（创作助手 / 扫榜 / 联网搜索 / 事件 / 书角标记 / 批注）。
    // 顺序与 React 版活动栏一致（同组内按 order 升序）。
    // 资料组：参考书 10 / 笔记 12 / 大纲 13 / 时间线 14 / 角色 15 / 地点 16 /
    //         伏笔 17 / 物品 18 / 系统积分 19 / 地图 20 / 事件 21 / 书角标记 22
    // 写作组：批注 3
    // 工具组：统计 31 / 关系图 32 / 导出 33 / 创作助手 34 / 联网搜索 35
    let manual_panels: [(&str, &str, &str, Option<&str>, i32, Option<u32>, Option<u32>); 19] = [
        ("reference", "参考书", "book-open", Some("资料"), 10, Some(560), Some(800)),
        ("notes", "笔记", "sticky-note", Some("资料"), 12, Some(900), Some(800)),
        ("stats", "统计", "bar-chart-3", Some("工具"), 31, Some(900), Some(800)),
        ("outline", "大纲", "align-left", Some("资料"), 13, Some(900), Some(800)),
        ("timeline", "时间线", "clock", Some("资料"), 14, Some(900), Some(800)),
        ("characters", "角色", "users", Some("资料"), 15, Some(900), Some(800)),
        ("locations", "地点", "map-pin", Some("资料"), 16, Some(900), Some(800)),
        ("foreshadows", "伏笔", "lightbulb", Some("资料"), 17, Some(900), Some(800)),
        ("items", "物品", "database", Some("资料"), 18, Some(900), Some(800)),
        ("credits", "系统积分", "coins", Some("资料"), 19, Some(900), Some(800)),
        ("relationGraph", "关系图", "network", Some("工具"), 32, Some(900), Some(800)),
        ("storyMap", "地图", "map", Some("资料"), 20, Some(900), Some(800)),
        ("export", "导出", "download", Some("工具"), 33, Some(800), Some(700)),
        ("creative", "创作助手", "sparkles", Some("工具"), 34, Some(720), Some(760)),
        ("bookscan", "扫榜", "book-marked", Some("资料"), 11, Some(760), Some(760)),
        ("search", "联网搜索", "search", Some("工具"), 35, Some(620), Some(700)),
        ("events", "事件", "calendar", Some("资料"), 21, Some(900), Some(800)),
        ("earmarks", "书角标记", "bookmark", Some("资料"), 22, Some(900), Some(800)),
        ("annotations", "批注", "highlighter", Some("写作"), 3, Some(900), Some(800)),
    ];
    for (key, label, icon, section, order, width, height) in manual_panels {
        handles.push(registry.register_panel(project_panel(
            "novel.manual.workbench",
            key,
            label,
            icon,
            manual_modes(),
            order,
            section,
            width,
            height,
        )));
    }

    // 2.0) 番茄藏书：server-rs 内置 Rust 模块的原生面板 + 命令（不再是插件）
    //      （UI 在 `features::tomatodl`，后端 `/api/fanqie/*`）。
    //      ★ 刻意不注册进插件注册表的活动栏：入口只放在「扫榜」面板与拆书选择器里，
    //        避免侧栏出现独立的一级「番茄藏书」。面板 spec 在 pages/project.rs 显式补。
    handles.push(registry.register_command(open_panel_command(
        registry,
        "novel.tomatodl.open",
        "番茄藏书：打开",
        &["番茄", "下载", "藏书", "小说", "参考书", "拆书", "tomato"],
        "tomatodl",
        manual_modes(),
    )));

    // 2.1) 手写台内置槽：chapters（左栏） / ai-chat（右栏）。
    //      React 版声明了 dock.slot，本骨架只保留尺寸与分组，dock 元数据等壳层批补。
    handles.push(registry.register_builtin_panel(builtin_panel(
        "novel.manual.workbench",
        "chapters",
        "章节",
        "book-open",
        manual_modes(),
        0,
        Some("写作"),
        Some(240),
        Some(640),
    )));
    handles.push(registry.register_builtin_panel(builtin_panel(
        "novel.manual.workbench",
        "ai-chat",
        "AI 对话",
        "message-square",
        manual_modes(),
        1,
        Some("写作"),
        Some(340),
        Some(640),
    )));

    // 3) AI 写作工作台：8 个 auto 面板。
    let auto_panels: [(&str, &str, &str, PanelGroup); 8] = [
        ("pipeline", "流水线", "workflow", PanelGroup::Live),
        ("discussion", "讨论回看", "messages-square", PanelGroup::Live),
        ("chapterPlan", "本章计划", "clipboard-list", PanelGroup::Live),
        ("entities", "实体与设定", "network", PanelGroup::Data),
        ("memory", "记忆审计", "shield-check", PanelGroup::Data),
        ("skills", "技能库", "wand-2", PanelGroup::Data),
        ("manuscript", "正文阅读", "book-open-text", PanelGroup::Data),
        ("health", "章节体检", "activity", PanelGroup::Data),
    ];
    for (key, label, icon, group) in auto_panels {
        let mut panel = project_panel(
            "novel.auto.workbench",
            key,
            label,
            icon,
            auto_modes(),
            0,
            None,
            None,
            None,
        );
        panel.group = Some(group);
        handles.push(registry.register_panel(panel));
    }

    // 4) 发布中心：面板 + 设置区块 + 命令。
    handles.push(registry.register_panel(project_panel(
        "novel.publish",
        "publish",
        "发布中心",
        "send",
        manual_modes(),
        30,
        Some("工具"),
        Some(960),
        Some(820),
    )));
    handles.push(registry.register_settings_section(todo_settings(
        "novel.publish",
        "novel.publish.settings",
        "发布中心",
        Some("默认平台、笔名覆盖与各平台作者后台入口"),
        "plugins",
        manual_modes(),
    )));
    handles.push(registry.register_command(open_panel_command(
        registry,
        "novel.publish.open",
        "发布中心：打开",
        &["发布", "上架", "起点", "阅文", "番茄", "七猫"],
        "publish",
        manual_modes(),
    )));

    // 5) 扫榜拆书：React 版**只注册命令**，没有独立面板（UI 在参考书的「拆书」页）。
    //    这里同样只注册命令，不造占位面板 —— 否则活动栏会多出一个
    //    React 版不存在的「扫榜拆书（TODO）」图标。
    handles.push(registry.register_command(CommandDef::noop(
        "novel.bookscan.open",
        "扫榜拆书：打开榜单导入",
        manual_modes(),
    )));

    // 6) 自动写作引擎：Web 面只注册技能图标。
    //    TODO 面板同样是迁移占位（真实 UI 在 auto 工作台内）。
    handles.push(registry.register_panel(project_panel(
        "novel.autowrite",
        "novel.autowrite.todo",
        "自动写作（TODO）",
        "pen-tool",
        auto_modes(),
        0,
        None,
        None,
        None,
    )));
    //    21 个技能图标（apps/plugins/auto/novel.autowrite/web/index.tsx）。
    handles.push(registry.register_skill_icons([
        ("character-analyst", "users"),
        ("foreshadow-tracker", "lightbulb"),
        ("rhythm-doctor", "activity"),
        ("worldbuilder", "globe"),
        ("dialogue-polisher", "message-square"),
        ("plot-architect", "network"),
        ("continue-writer", "pen-tool"),
        ("outline-architect", "book-open"),
        ("logic-prevention", "shield"),
        ("era-authenticity", "history"),
        ("chapter-quality-audit", "gauge"),
        ("four-perspective-review", "eye"),
        ("hook-emotion-curve", "trending-up"),
        ("character-craft", "user"),
        ("worldbuilding-layers", "layers"),
        ("prose-discipline", "feather"),
        ("plot-advance-review", "footprints"),
        ("voice-dup-review", "repeat-2"),
        ("scene-outcome", "flag"),
        ("chapter-opening", "align-left"),
        ("de-ai-prose", "sparkles"),
    ]));

    // 7) 字体排版：面板 + 设置区块 + 命令。
    handles.push(registry.register_panel(project_panel(
        "novel.typography",
        "typography",
        "字体排版",
        "type",
        shared_modes(),
        2,
        Some("写作"),
        Some(420),
        Some(640),
    )));
    handles.push(registry.register_settings_section(todo_settings(
        "novel.typography",
        "novel.typography.settings",
        "字体排版",
        Some("正文默认字重与颜色（跟随主题或自定义）"),
        "general",
        shared_modes(),
    )));
    // 命令：React 版循环切换字重；Rust 侧样式注入尚未迁移，先保留占位。
    handles.push(registry.register_command(CommandDef::noop(
        "novel.typography.cycle-weight",
        "字体排版：切换显示粗细",
        shared_modes(),
    )));

    // 8) 世界观建造师：面板 + 命令 + 编辑器扩展 + 选区动作。
    handles.push(registry.register_panel(project_panel(
        "novel.worldbuilding",
        "factions",
        "势力",
        "landmark",
        manual_modes(),
        9,
        Some("资料"),
        Some(640),
        Some(720),
    )));
    handles.push(registry.register_command(open_panel_command(
        registry,
        "worldbuilding.add-faction",
        "新增势力",
        &["世界观", "faction", "势力"],
        "factions",
        manual_modes(),
    )));
    handles.push(registry.register_editor_extension(noop_extension(
        "worldbuilding.faction-highlight",
        manual_modes(),
    )));
    handles.push(registry.register_selection_action(noop_selection_action(
        "worldbuilding.create-from-selection",
        "建为势力",
        "landmark",
        manual_modes(),
    )));

    // 9) AI 能力。
    //    React 版 manual 与 auto 模块**同名各注册一次**（ai.scan /
    //    ai.timelineExtract / ai.quickPhrases），谁生效取决于挂载顺序；这里按
    //    manual → auto 顺序登记，auto 后者覆盖并触发注册表警告 —— 与既有语义一致。
    for name in ["ai.scan", "ai.timelineExtract", "ai.quickPhrases"] {
        handles.push(registry.register_capability(todo_capability(
            name,
            "novel.manual.workbench",
        )));
    }
    for name in ["ai.scan", "ai.timelineExtract", "ai.quickPhrases"] {
        handles.push(registry.register_capability(todo_capability(
            name,
            "novel.auto.workbench",
        )));
    }

    // 10) 未注册的扩展点（有意留空，保持与 React 版一致）：
    //     - chat-rail：Dock 重构后无宿主消费点（React 侧注册已删）；
    //     - editor-toolbar-item：这 7 个插件均未注册（worldbuilding 的快捷入口已删）。
    //     注册表仍提供 register_chat_rail / register_editor_toolbar_item，供后续插件使用。

    handles
}
