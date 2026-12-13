//! 技能库功能域：技能库 / 写作 agent / 智能体 三页签面板。
//!
//! - [`models`]  `LibrarySkill` / `SkillTargetView` / `TargetSkill` 等 DTO；
//! - [`api`]     技能库、安装 / 删除、技能开关（均走 `{data}` 包装）；
//! - [`switch`]  「左关右开」技能开关；
//! - [`panel`]   `SkillsPanel`（三页签）与通用件 `AgentSkillList`。

pub mod api;
pub mod models;
pub mod panel;
pub mod switch;

#[allow(unused_imports)]
pub use models::{
    InstallSkillInput, LibraryData, LibrarySkill, SkillTargetView, TargetSkill, TargetsData,
};
#[allow(unused_imports)]
pub use panel::SkillsPanel;
#[allow(unused_imports)]
pub use switch::SkillSwitch;
