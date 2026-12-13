//! 插件 Web 面的公共描述类型（内置迁移 + 兼容层共用）。
//!
//! 这些类型刻意只保存**纯数据 + Léptos 回调**，不保存 React 组件：
//! - 内置迁移的插件（manual/auto workbench、publish、bookscan、autowrite、
//!   typography、worldbuilding）以后会用 Leptos 组件填充 `PanelBody::Custom`；
//! - 动态第三方插件走 `apps/web-rs/src/features/plugins/compat.rs` 的 iframe
//!   兼容层，远端面板落到 `PanelBody::Remote`。
//!
//! 类型命名尽量对齐 React 版 `apps/web/src/plugin/types.ts`，便于对照迁移。

use leptos::prelude::*;

/// 项目创作模式。React 版 `projectModeOf()` 缺省为 manual，这里保持一致。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ProjectMode {
    #[default]
    Manual,
    Auto,
}

impl ProjectMode {
    /// 与 React 版 `project?.mode ?? 'manual'` 同口径。
    pub fn from_optional(value: Option<&str>) -> Self {
        match value {
            Some("auto") => Self::Auto,
            _ => Self::Manual,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Auto => "auto",
        }
    }
}

/// 插件条目适用模式。
///
/// 语义对齐 `@novel/core/web` 的 `pluginAppliesToProjectMode`：
/// - 缺省 / 空数组 → 视为 `Shared`（两种模式都适用）；
/// - 含 `Shared` → 恒真；
/// - 否则当且仅当包含当前项目模式时为真。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PluginMode {
    Manual,
    Auto,
    #[default]
    Shared,
}

impl PluginMode {
    /// 由插件目录名推导（目录即事实来源）。`local` 与 React 版一致按 shared 处理。
    pub fn from_dir(dir: &str) -> Option<Self> {
        match dir {
            "manual" => Some(Self::Manual),
            "auto" => Some(Self::Auto),
            "shared" | "local" => Some(Self::Shared),
            _ => None,
        }
    }

    /// 由 postMessage / manifest 的字符串解析。
    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "manual" => Some(Self::Manual),
            "auto" => Some(Self::Auto),
            "shared" => Some(Self::Shared),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Auto => "auto",
            Self::Shared => "shared",
        }
    }

    pub fn applies_to(self, project: ProjectMode) -> bool {
        match (self, project) {
            (Self::Shared, _) => true,
            (Self::Manual, ProjectMode::Manual) => true,
            (Self::Auto, ProjectMode::Auto) => true,
            _ => false,
        }
    }
}

/// 条目 modes 缺省/空视为 shared；其余按 `PluginMode::applies_to` 判断。
pub fn modes_apply(modes: &[PluginMode], project: ProjectMode) -> bool {
    modes.is_empty() || modes.iter().any(|mode| mode.applies_to(project))
}

/// 面板来源。内置迁移与兼容层共用同一个面板池，壳层可按 kind 做差异化渲染。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PanelKind {
    /// 插件通过 `registerProjectPanel` 注册的普通项目面板。
    #[default]
    Project,
    /// 内核内置面板槽（React 版 `BuiltinPanelDef`，如 chapters / ai-chat）。
    Builtin,
    /// 动态第三方插件经 iframe 兼容层注册的远端面板。
    Remote,
}

/// 面板挂载位置（对齐 React 版 `FloatingPanelDef.scope`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PanelScope {
    #[default]
    Workspace,
    Editor,
}

/// AI 工作台分页分组（React 版 `FloatingPanelDef.group`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelGroup {
    Live,
    Data,
}

/// 面板内容。
///
/// `Custom` 是后续内置插件迁移的落点；当前 `builtin.rs` 只登记
/// `Placeholder`，不实现具体 UI。
#[derive(Clone)]
pub enum PanelBody {
    /// 空面板（仅占位，不渲染内容）。
    Empty,
    /// 内置迁移占位：等对应插件 UI 用 Leptos 重写后替换为 `Custom`。
    Placeholder {
        plugin_id: String,
        title: String,
        hint: String,
    },
    /// iframe 兼容层：第三方插件远端面板。
    Remote { iframe_url: String },
    /// 已迁移的 Leptos 面板内容。
    Custom(UnsyncCallback<(), AnyView>),
}

impl Default for PanelBody {
    fn default() -> Self {
        Self::Empty
    }
}

impl PanelBody {
    pub fn placeholder(
        plugin_id: impl Into<String>,
        title: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self::Placeholder {
            plugin_id: plugin_id.into(),
            title: title.into(),
            hint: hint.into(),
        }
    }

    pub fn remote(iframe_url: impl Into<String>) -> Self {
        Self::Remote {
            iframe_url: iframe_url.into(),
        }
    }

    pub fn custom(f: impl Fn() -> AnyView + 'static) -> Self {
        Self::Custom(UnsyncCallback::new(move |_| f()))
    }
}

/// 项目面板 / 浮窗面板。
///
/// React 版把 `FloatingPanelDef` 与 `BuiltinPanelDef` 分成两张表；Rust 版用
/// `kind` 区分来源，注册表内部仍按两张表存放，读取时合并（内置优先，见 registry）。
#[derive(Clone)]
pub struct PanelDef {
    pub key: String,
    pub label: String,
    /// 图标名（Lucide 图标名或 emoji）。Rust 侧暂不引入 lucide 组件。
    pub icon: Option<String>,
    pub kind: PanelKind,
    /// 排序键：同 order 按首次注册顺序稳定排序。
    pub order: i32,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// 活动栏分组标题（React 版 `section`）。
    pub section: Option<String>,
    pub group: Option<PanelGroup>,
    pub scope: PanelScope,
    pub modes: Vec<PluginMode>,
    pub plugin_id: Option<String>,
    pub body: PanelBody,
}

impl Default for PanelDef {
    fn default() -> Self {
        Self {
            key: String::new(),
            label: String::new(),
            icon: None,
            kind: PanelKind::Project,
            order: 0,
            width: None,
            height: None,
            section: None,
            group: None,
            scope: PanelScope::Workspace,
            modes: Vec::new(),
            plugin_id: None,
            body: PanelBody::Empty,
        }
    }
}

/// 命令面板条目（React 版 `CommandDef`）。
///
/// 当前 Rust 侧的回调统一用 `UnsyncCallback<(), ()>`；真正接线到命令面板时
/// 可替换为带上下文的强类型回调。
#[derive(Clone)]
pub struct CommandDef {
    pub id: String,
    pub title: String,
    pub keywords: Vec<String>,
    pub order: i32,
    pub modes: Vec<PluginMode>,
    pub run: UnsyncCallback<(), ()>,
}

impl CommandDef {
    pub fn noop(
        id: impl Into<String>,
        title: impl Into<String>,
        modes: Vec<PluginMode>,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            keywords: Vec::new(),
            order: 0,
            modes,
            run: UnsyncCallback::new(|_| {}),
        }
    }
}

/// 设置页区块（React 版 `SettingsSectionDef`）。
#[derive(Clone)]
pub struct SettingsSectionDef {
    pub key: String,
    pub title: String,
    pub description: Option<String>,
    pub icon: Option<String>,
    pub category: Option<String>,
    pub order: i32,
    pub modes: Vec<PluginMode>,
    pub render: UnsyncCallback<(), AnyView>,
}

/// 编辑器扩展（React 版是 Tiptap `AnyExtension` 工厂）。
///
/// 当前只登记扩展元数据与占位工厂；TipTap 仍运行在 JS 引擎里，
/// 后续可通过编辑器 JS 桥接把 `create` 转发给 JS。
#[derive(Clone)]
pub struct EditorExtensionDef {
    pub key: String,
    pub order: i32,
    pub modes: Vec<PluginMode>,
    pub create: UnsyncCallback<(), ()>,
}

/// 编辑器工具栏条目。
#[derive(Clone)]
pub struct EditorToolbarItemDef {
    pub key: String,
    pub label: String,
    pub icon: Option<String>,
    pub order: i32,
    pub modes: Vec<PluginMode>,
    pub run: UnsyncCallback<(), ()>,
    pub is_active: Option<UnsyncCallback<(), bool>>,
}

/// 选区菜单动作。
#[derive(Clone)]
pub struct SelectionActionDef {
    pub key: String,
    pub label: String,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub order: i32,
    pub modes: Vec<PluginMode>,
    /// 入参为选中文本（后续可扩为选区 payload）。
    pub run: UnsyncCallback<String, ()>,
}

/// AI 聊天气泡栏（单槽：后注册覆盖前者，注销时回退为空）。
///
/// React 版在 Dock 重构后已没有消费点，但扩展点保留；Rust 注册表同样保留。
#[derive(Clone)]
pub struct ChatRailDef {
    pub key: String,
    pub modes: Vec<PluginMode>,
    pub render: UnsyncCallback<(), AnyView>,
}

/// 跨模块能力（capability）。
///
/// 与 React 版一致：能力是共享面，**不按模式隔离**，同名后注册覆盖。
/// `provider` 目前是占位回调；后续按能力名定义强类型签名。
#[derive(Clone)]
pub struct CapabilityDef {
    pub name: String,
    pub description: Option<String>,
    pub provider: UnsyncCallback<(), ()>,
}

/// 技能图标映射（key = 技能 id）。
///
/// React 版值是 Lucide 组件；Rust 侧先存图标名/emoji，由壳层解析。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillIconDef {
    pub skill_id: String,
    pub icon: String,
}

/// 插件 Web 面迁移状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginStatus {
    /// 内置插件：Rust 侧已登记元数据与扩展点占位，UI 迁移中。
    BuiltinTodo,
    /// 动态第三方插件：由 iframe 兼容层承载。
    CompatLayer,
    /// 已完全迁移为 Rust/Leptos。
    Migrated,
}

/// Rust 侧插件描述（React 版没有同名类型，这里用于 F8 迁移台账）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginDescriptor {
    pub id: String,
    pub display_name: String,
    /// 由插件父目录推导（manual / auto / shared）。
    pub modes: Vec<PluginMode>,
    /// 对应 React 版 Web 入口，便于迁移时对照。
    pub web_entry: String,
    pub status: PluginStatus,
    pub notes: Option<String>,
}
