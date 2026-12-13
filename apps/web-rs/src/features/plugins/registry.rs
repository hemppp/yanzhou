//! Rust 侧插件注册表（Leptos 信号驱动）。
//!
//! # 定位
//!
//! 这是 **内置插件迁移**（全 Rust）的注册中心，对应 React 版
//! `apps/web/src/plugin/registry.ts`。所有注册写入 `RwSignal`，壳层组件读取信号
//! 后会自动重渲染。
//!
//! # 与 React 版的差异
//!
//! - React 用 Zustand；Rust 用 `RwSignal` / `StoredValue`（CSR）。
//! - 条目含回调（`UnsyncCallback`），因此列表放在 `RwSignal<_, LocalStorage>`；
//!   纯数据（打开的 panel key、序号计数器）仍用普通信号 / `StoredValue`。
//! - 注册函数返回 [`Unregister`] 撤销句柄；撤销是**幂等且按注册令牌匹配**的 ——
//!   同 key 被后者覆盖后，旧句柄再撤销不会误删新条目（与 React 版 slot 语义一致）。
//! - 重复 key 采用「后者覆盖并警告」；位置（首次注册顺序）保持不变。
//!
//! # 兼容层
//!
//! 动态第三方插件不在这里直接注册 React 组件，而是经
//! `apps/web-rs/src/features/plugins/compat.rs` 的 iframe 宿主把远端面板描述
//! 写入本注册表（`PanelKind::Remote`）。

use std::collections::{HashMap, HashSet};
use std::fmt;

use leptos::prelude::*;

use super::types::{
    modes_apply, CapabilityDef, ChatRailDef, CommandDef, EditorExtensionDef,
    EditorToolbarItemDef, PanelDef, PanelKind, PluginDescriptor, ProjectMode,
    SelectionActionDef, SettingsSectionDef,
};

/// 注册表内部槽位：key + 值 + 排序/撤销元数据。
#[derive(Clone)]
struct Slot<T> {
    key: String,
    value: T,
    order: i32,
    seq: u64,
    token: u64,
}

type LocalList<T> = RwSignal<Vec<Slot<T>>, LocalStorage>;

#[derive(Clone)]
struct CapabilitySlot {
    token: u64,
    def: CapabilityDef,
}

#[derive(Clone)]
struct ChatRailSlot {
    token: u64,
    def: ChatRailDef,
}

#[derive(Clone)]
struct SkillIconSlot {
    token: u64,
    icon: String,
}

/// 注册撤销句柄。
///
/// **注意**：`Unregister` 在 `Drop` 时**不会**自动注销 —— 否则
/// `let _ = registry.register_command(...)` 这类临时值会立刻把刚注册的条目删掉。
/// 需要撤销时显式调用 [`Unregister::dispose`]。
pub struct Unregister {
    action: Option<Box<dyn FnOnce() + 'static>>,
}

impl Unregister {
    pub fn new(action: impl FnOnce() + 'static) -> Self {
        Self {
            action: Some(Box::new(action)),
        }
    }

    /// 执行撤销（幂等；第二次调用不做任何事）。
    pub fn dispose(mut self) {
        if let Some(action) = self.action.take() {
            action();
        }
    }
}

impl fmt::Debug for Unregister {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Unregister")
    }
}

/// 插件注册表。
///
/// `Copy`：所有字段都是信号句柄，可以像 React 的 store hook 一样到处传递。
/// 通过 [`use_plugin_registry`] 放进 Leptos context 后，壳层任意组件都能取用。
#[derive(Clone, Copy)]
pub struct PluginRegistry {
    plugins: LocalList<PluginDescriptor>,
    project_panels: LocalList<PanelDef>,
    builtin_panels: LocalList<PanelDef>,
    commands: LocalList<CommandDef>,
    settings_sections: LocalList<SettingsSectionDef>,
    editor_extensions: LocalList<EditorExtensionDef>,
    editor_toolbar_items: LocalList<EditorToolbarItemDef>,
    selection_actions: LocalList<SelectionActionDef>,
    chat_rail: RwSignal<Option<ChatRailSlot>, LocalStorage>,
    capabilities: RwSignal<HashMap<String, CapabilitySlot>, LocalStorage>,
    skill_icons: RwSignal<HashMap<String, SkillIconSlot>, LocalStorage>,
    /// 已打开的 panel key（壳层据此渲染）。
    open_panels: RwSignal<Vec<String>>,
    /// 注册序号（同 order 时按注册先后稳定排序）。
    seq: StoredValue<u64>,
    /// 注册令牌（撤销时用于避免误删后来者）。
    token: StoredValue<u64>,
}

impl Default for PluginRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl PluginRegistry {
    /// 是否已经登记过内置插件（用于页面挂载时只注册一次）。
    pub fn is_initialized(&self) -> bool {
        !values(self.plugins).is_empty()
    }

    pub fn new() -> Self {
        Self {
            plugins: RwSignal::new_local(Vec::new()),
            project_panels: RwSignal::new_local(Vec::new()),
            builtin_panels: RwSignal::new_local(Vec::new()),
            commands: RwSignal::new_local(Vec::new()),
            settings_sections: RwSignal::new_local(Vec::new()),
            editor_extensions: RwSignal::new_local(Vec::new()),
            editor_toolbar_items: RwSignal::new_local(Vec::new()),
            selection_actions: RwSignal::new_local(Vec::new()),
            chat_rail: RwSignal::new_local(None),
            capabilities: RwSignal::new_local(HashMap::new()),
            skill_icons: RwSignal::new_local(HashMap::new()),
            open_panels: RwSignal::new(Vec::new()),
            seq: StoredValue::new(0u64),
            token: StoredValue::new(0u64),
        }
    }

    fn next(counter: StoredValue<u64>) -> u64 {
        counter
            .try_update_value(|n| {
                *n = n.saturating_add(1);
                *n
            })
            .unwrap_or(0)
    }

    fn next_seq(&self) -> u64 {
        Self::next(self.seq)
    }

    fn next_token(&self) -> u64 {
        Self::next(self.token)
    }

    /// 有序 upsert：同 key 覆盖（保留首次位置）并按 (order, seq) 稳定排序。
    fn upsert<T: 'static>(
        &self,
        signal: LocalList<T>,
        value: T,
        key: String,
        order: i32,
        kind: &'static str,
    ) -> Unregister {
        let seq = self.next_seq();
        let token = self.next_token();
        let mut replaced = false;

        signal.update(|slots| {
            if let Some(slot) = slots.iter_mut().find(|slot| slot.key == key) {
                replaced = true;
                slot.value = value;
                slot.order = order;
                slot.token = token;
            } else {
                slots.push(Slot {
                    key: key.clone(),
                    value,
                    order,
                    seq,
                    token,
                });
            }
            slots.sort_by_key(|slot| (slot.order, slot.seq));
        });

        if replaced {
            leptos::logging::warn!("[plugin-registry] {kind} 重复 key `{key}`，后者覆盖前者");
        }

        Unregister::new(move || {
            signal.update(|slots| {
                slots.retain(|slot| !(slot.key == key && slot.token == token));
            });
        })
    }

    // ------------------------------------------------------------------
    // 插件描述（F8 迁移台账）
    // ------------------------------------------------------------------

    pub fn register_plugin(&self, descriptor: PluginDescriptor) -> Unregister {
        let key = descriptor.id.clone();
        self.upsert(self.plugins, descriptor, key, 0, "plugin")
    }

    pub fn plugins(&self) -> Vec<PluginDescriptor> {
        values(self.plugins)
    }

    pub fn plugins_for(&self, mode: ProjectMode) -> Vec<PluginDescriptor> {
        self.plugins()
            .into_iter()
            .filter(|plugin| modes_apply(&plugin.modes, mode))
            .collect()
    }

    // ------------------------------------------------------------------
    // 面板（project panel / floating panel）
    // ------------------------------------------------------------------

    /// 注册普通项目面板（React `registerProjectPanel`）。
    pub fn register_panel(&self, panel: PanelDef) -> Unregister {
        let key = panel.key.clone();
        let order = panel.order;
        self.upsert(self.project_panels, panel, key, order, "panel")
    }

    /// 注册内核内置面板槽（React `registerBuiltinPanel`，如 chapters / ai-chat）。
    pub fn register_builtin_panel(&self, panel: PanelDef) -> Unregister {
        let key = panel.key.clone();
        let order = panel.order;
        self.upsert(
            self.builtin_panels,
            panel,
            key,
            order,
            "builtin-panel",
        )
    }

    /// 普通项目面板（按 order 排序）。
    pub fn project_panels(&self) -> Vec<PanelDef> {
        values(self.project_panels)
    }

    /// 内置面板槽（按 order 排序）。
    pub fn builtin_panels(&self) -> Vec<PanelDef> {
        values(self.builtin_panels)
    }

    /// 合并候选池：内置槽优先，项目面板补充同 key 空缺（对齐 React
    /// `ProjectLayout` 的 `builtinPanels ∪ projectPanels` 去重规则）。
    pub fn all_panels(&self) -> Vec<PanelDef> {
        let mut seen = HashSet::new();
        let mut merged = Vec::new();
        for panel in self
            .builtin_panels()
            .into_iter()
            .chain(self.project_panels())
        {
            if seen.insert(panel.key.clone()) {
                merged.push(panel);
            }
        }
        merged
    }

    /// 按当前项目模式过滤后的面板候选池。
    pub fn panels_for(&self, mode: ProjectMode) -> Vec<PanelDef> {
        self.all_panels()
            .into_iter()
            .filter(|panel| modes_apply(&panel.modes, mode))
            .collect()
    }

    // ------------------------------------------------------------------
    // 命令 / 设置 / 编辑器扩展 / 选区动作
    // ------------------------------------------------------------------

    pub fn register_command(&self, command: CommandDef) -> Unregister {
        let key = command.id.clone();
        let order = command.order;
        self.upsert(self.commands, command, key, order, "command")
    }

    pub fn commands(&self) -> Vec<CommandDef> {
        values(self.commands)
    }

    pub fn commands_for(&self, mode: ProjectMode) -> Vec<CommandDef> {
        self.commands()
            .into_iter()
            .filter(|command| modes_apply(&command.modes, mode))
            .collect()
    }

    pub fn register_settings_section(&self, section: SettingsSectionDef) -> Unregister {
        let key = section.key.clone();
        let order = section.order;
        self.upsert(
            self.settings_sections,
            section,
            key,
            order,
            "settings-section",
        )
    }

    pub fn settings_sections(&self) -> Vec<SettingsSectionDef> {
        values(self.settings_sections)
    }

    pub fn settings_sections_for(&self, mode: ProjectMode) -> Vec<SettingsSectionDef> {
        self.settings_sections()
            .into_iter()
            .filter(|section| modes_apply(&section.modes, mode))
            .collect()
    }

    pub fn register_editor_extension(&self, extension: EditorExtensionDef) -> Unregister {
        let key = extension.key.clone();
        let order = extension.order;
        self.upsert(
            self.editor_extensions,
            extension,
            key,
            order,
            "editor-extension",
        )
    }

    pub fn editor_extensions(&self) -> Vec<EditorExtensionDef> {
        values(self.editor_extensions)
    }

    pub fn editor_extensions_for(&self, mode: ProjectMode) -> Vec<EditorExtensionDef> {
        self.editor_extensions()
            .into_iter()
            .filter(|extension| modes_apply(&extension.modes, mode))
            .collect()
    }

    pub fn register_editor_toolbar_item(&self, item: EditorToolbarItemDef) -> Unregister {
        let key = item.key.clone();
        let order = item.order;
        self.upsert(
            self.editor_toolbar_items,
            item,
            key,
            order,
            "editor-toolbar-item",
        )
    }

    pub fn editor_toolbar_items(&self) -> Vec<EditorToolbarItemDef> {
        values(self.editor_toolbar_items)
    }

    pub fn editor_toolbar_items_for(&self, mode: ProjectMode) -> Vec<EditorToolbarItemDef> {
        self.editor_toolbar_items()
            .into_iter()
            .filter(|item| modes_apply(&item.modes, mode))
            .collect()
    }

    pub fn register_selection_action(&self, action: SelectionActionDef) -> Unregister {
        let key = action.key.clone();
        let order = action.order;
        self.upsert(
            self.selection_actions,
            action,
            key,
            order,
            "selection-action",
        )
    }

    pub fn selection_actions(&self) -> Vec<SelectionActionDef> {
        values(self.selection_actions)
    }

    pub fn selection_actions_for(&self, mode: ProjectMode) -> Vec<SelectionActionDef> {
        self.selection_actions()
            .into_iter()
            .filter(|action| modes_apply(&action.modes, mode))
            .collect()
    }

    // ------------------------------------------------------------------
    // AI 聊天气泡栏（单槽）
    // ------------------------------------------------------------------

    pub fn register_chat_rail(&self, def: ChatRailDef) -> Unregister {
        let token = self.next_token();
        let key = def.key.clone();
        let replaced = self
            .chat_rail
            .try_update(|slot| {
                let replaced = slot.is_some();
                *slot = Some(ChatRailSlot { token, def });
                replaced
            })
            .unwrap_or(false);
        if replaced {
            leptos::logging::warn!("[plugin-registry] chat-rail 重复 key `{key}`，后者覆盖前者");
        }

        let signal = self.chat_rail;
        Unregister::new(move || {
            signal.update(|slot| {
                if matches!(slot.as_ref(), Some(current) if current.token == token) {
                    *slot = None;
                }
            });
        })
    }

    pub fn chat_rail(&self) -> Option<ChatRailDef> {
        self.chat_rail.get().map(|slot| slot.def)
    }

    pub fn chat_rail_for(&self, mode: ProjectMode) -> Option<ChatRailDef> {
        self.chat_rail
            .get()
            .map(|slot| slot.def)
            .filter(|def| modes_apply(&def.modes, mode))
    }

    // ------------------------------------------------------------------
    // 跨模块能力（不按模式隔离）
    // ------------------------------------------------------------------

    pub fn register_capability(&self, capability: CapabilityDef) -> Unregister {
        let name = capability.name.clone();
        let token = self.next_token();
        let replaced = self
            .capabilities
            .try_update(|map| {
                map.insert(
                    name.clone(),
                    CapabilitySlot {
                        token,
                        def: capability,
                    },
                )
                .is_some()
            })
            .unwrap_or(false);
        if replaced {
            leptos::logging::warn!("[plugin-registry] capability 重复 name `{name}`，后者覆盖前者");
        }

        let signal = self.capabilities;
        Unregister::new(move || {
            signal.update(|map| {
                if matches!(map.get(&name), Some(slot) if slot.token == token) {
                    map.remove(&name);
                }
            });
        })
    }

    pub fn get_capability(&self, name: &str) -> Option<CapabilityDef> {
        self.capabilities.get().get(name).map(|slot| slot.def.clone())
    }

    pub fn capabilities(&self) -> Vec<CapabilityDef> {
        let mut list: Vec<_> = self
            .capabilities
            .get()
            .into_values()
            .map(|slot| slot.def)
            .collect();
        list.sort_by(|a, b| a.name.cmp(&b.name));
        list
    }

    // ------------------------------------------------------------------
    // 技能图标
    // ------------------------------------------------------------------

    /// 批量注册技能图标；同 key 后注册覆盖并警告。
    pub fn register_skill_icons<I, K, V>(&self, icons: I) -> Unregister
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        let mut registered: Vec<(String, u64)> = Vec::new();
        self.skill_icons.update(|map| {
            for (skill_id, icon) in icons {
                let skill_id = skill_id.into();
                let icon = icon.into();
                let token = Self::next(self.token);
                if map
                    .insert(
                        skill_id.clone(),
                        SkillIconSlot { token, icon },
                    )
                    .is_some()
                {
                    leptos::logging::warn!(
                        "[plugin-registry] skill-icon 重复 key `{skill_id}`，后者覆盖前者"
                    );
                }
                registered.push((skill_id, token));
            }
        });

        let signal = self.skill_icons;
        Unregister::new(move || {
            signal.update(|map| {
                for (skill_id, token) in &registered {
                    if matches!(map.get(skill_id), Some(slot) if slot.token == *token) {
                        map.remove(skill_id);
                    }
                }
            });
        })
    }

    pub fn register_skill_icon(
        &self,
        skill_id: impl Into<String>,
        icon: impl Into<String>,
    ) -> Unregister {
        self.register_skill_icons([(skill_id.into(), icon.into())])
    }

    /// 技能 id → 图标名。
    pub fn skill_icons(&self) -> HashMap<String, String> {
        self.skill_icons
            .get()
            .into_iter()
            .map(|(key, slot)| (key, slot.icon))
            .collect()
    }

    pub fn skill_icon(&self, skill_id: &str) -> Option<String> {
        self.skill_icons
            .get()
            .get(skill_id)
            .map(|slot| slot.icon.clone())
    }

    // ------------------------------------------------------------------
    // 面板打开状态（壳层消费）
    // ------------------------------------------------------------------

    pub fn open_panel_keys(&self) -> Vec<String> {
        self.open_panels.get()
    }

    pub fn is_panel_open(&self, key: &str) -> bool {
        self.open_panels.get().iter().any(|item| item == key)
    }

    pub fn open_panel(&self, key: impl Into<String>) {
        let key = key.into();
        self.open_panels.update(|keys| {
            if !keys.iter().any(|item| item == &key) {
                keys.push(key.clone());
            }
        });
    }

    pub fn close_panel(&self, key: &str) {
        self.open_panels
            .update(|keys| keys.retain(|item| item != key));
    }

    pub fn toggle_panel(&self, key: impl Into<String>) {
        let key = key.into();
        let signal = self.open_panels;
        signal.update(|keys| {
            if let Some(index) = keys.iter().position(|item| item == &key) {
                keys.remove(index);
            } else {
                keys.push(key.clone());
            }
        });
    }

    // ------------------------------------------------------------------
    // 重置
    // ------------------------------------------------------------------

    /// 清空所有注册（测试 / 热重载用）。壳层正常运行时不需要调用。
    pub fn reset(&self) {
        self.plugins.set(Vec::new());
        self.project_panels.set(Vec::new());
        self.builtin_panels.set(Vec::new());
        self.commands.set(Vec::new());
        self.settings_sections.set(Vec::new());
        self.editor_extensions.set(Vec::new());
        self.editor_toolbar_items.set(Vec::new());
        self.selection_actions.set(Vec::new());
        self.chat_rail.set(None);
        self.capabilities.set(HashMap::new());
        self.skill_icons.set(HashMap::new());
        self.open_panels.set(Vec::new());
    }

    /// 面板是否由兼容层（iframe）持有。
    pub fn is_remote_panel(&self, key: &str) -> bool {
        self.all_panels()
            .iter()
            .any(|panel| panel.key == key && panel.kind == PanelKind::Remote)
    }
}

fn values<T: Clone + 'static>(signal: LocalList<T>) -> Vec<T> {
    signal
        .get()
        .into_iter()
        .map(|slot| slot.value)
        .collect()
}

/// 取（必要时创建并放入 context 的）插件注册表。
///
/// 必须在 Leptos 组件 / owner 内调用：注册表内部使用 `LocalStorage` 信号，
/// 生命周期跟随当前 owner。**首次调用（以及 `register_builtin`）应放在应用根**
/// （`app::App`）—— 注册项里的 `UnsyncCallback` 会绑定创建时的 owner，
/// 若在路由页面里注册，离开页面后回调即失效，再次进入会读到已释放的
/// reactive value 并 panic。
pub fn use_plugin_registry() -> PluginRegistry {
    if let Some(registry) = use_context::<PluginRegistry>() {
        return registry;
    }
    let registry = PluginRegistry::new();
    provide_context(registry);
    registry
}

