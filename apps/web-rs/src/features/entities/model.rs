//! 资料实体面板的公共契约。
//!
//! 七类实体（角色 / 地点 / 物品 / 事件 / 伏笔 / 书角标记 / 标注）共享同一套
//! 列表 / 详情 / 编辑流程。各实体只负责：
//! - 自己的 serde 模型与 REST 函数（见同目录 `characters.rs` 等）；
//! - `EntityModel`：字段定义、搜索匹配、创建/更新请求体。
//!
//! 面板本身只依赖 `EntityModel`，因此新增实体不需要复制 UI。

use std::rc::Rc;

use serde_json::Value;

/// 实体种类。与后端路由前缀一一对应。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntityKind {
    Characters,
    Locations,
    Items,
    Events,
    Foreshadows,
    Earmarks,
    Annotations,
}

impl EntityKind {
    /// 侧栏 / 标题上的中文名（单数）。
    pub fn singular(self) -> &'static str {
        match self {
            Self::Characters => "角色",
            Self::Locations => "地点",
            Self::Items => "物品",
            Self::Events => "事件",
            Self::Foreshadows => "伏笔",
            Self::Earmarks => "书角标记",
            Self::Annotations => "标注",
        }
    }

    /// 面板标题。
    pub fn label(self) -> &'static str {
        match self {
            Self::Characters => "角色管理",
            Self::Locations => "地点管理",
            Self::Items => "物品管理",
            Self::Events => "事件管理",
            Self::Foreshadows => "伏笔管理",
            Self::Earmarks => "书角标记",
            Self::Annotations => "标注管理",
        }
    }

    /// 稳定英文标识：用于 `nm:entities-changed` 事件的 `detail.kind`。
    pub fn slug(self) -> &'static str {
        match self {
            Self::Characters => "characters",
            Self::Locations => "locations",
            Self::Items => "items",
            Self::Events => "events",
            Self::Foreshadows => "foreshadows",
            Self::Earmarks => "earmarks",
            Self::Annotations => "annotations",
        }
    }

    /// 列表接口路径（项目级，调用前会设置 `X-Project-Id`）。
    pub fn list_path(self, project_id: &str) -> String {
        match self {
            Self::Characters => format!("/characters/projects/{project_id}"),
            Self::Locations => format!("/locations/projects/{project_id}"),
            Self::Items => format!("/items/projects/{project_id}"),
            Self::Events => format!("/events/projects/{project_id}"),
            Self::Foreshadows => format!("/foreshadows/projects/{project_id}"),
            Self::Earmarks => format!("/earmarks/projects/{project_id}"),
            Self::Annotations => format!("/annotations/projects/{project_id}"),
        }
    }

    /// 创建接口路径。
    pub fn create_path(self) -> &'static str {
        match self {
            Self::Characters => "/characters",
            Self::Locations => "/locations",
            Self::Items => "/items",
            Self::Events => "/events",
            Self::Foreshadows => "/foreshadows",
            Self::Earmarks => "/earmarks",
            Self::Annotations => "/annotations",
        }
    }

    /// 单条详情 / 更新 / 删除路径。
    pub fn item_path(self, id: &str) -> String {
        match self {
            Self::Characters => format!("/characters/{id}"),
            Self::Locations => format!("/locations/{id}"),
            Self::Items => format!("/items/{id}"),
            Self::Events => format!("/events/{id}"),
            Self::Foreshadows => format!("/foreshadows/{id}"),
            Self::Earmarks => format!("/earmarks/{id}"),
            Self::Annotations => format!("/annotations/{id}"),
        }
    }
}

/// 表单字段的输入形态。
#[derive(Clone, Copy, Debug)]
pub enum FieldKind {
    /// 单行文本。
    Text,
    /// 多行文本。
    TextArea,
    /// 数字（整数或小数，交给各实体自行解析）。
    Number,
    /// 逗号分隔的列表；保存时转成 JSON 字符串数组。
    List,
    /// 固定枚举；值 → 中文标签。
    Select(&'static [(&'static str, &'static str)]),
}

/// 一个可编辑字段（同时用于详情展示）。
#[derive(Clone, Debug)]
pub struct FieldDef {
    /// 后端 camelCase 字段名。
    pub key: &'static str,
    /// 中文标签。
    pub label: &'static str,
    pub kind: FieldKind,
    /// 表单里的字符串值；列表用逗号连接。
    pub value: String,
}

/// 统一后的实体句柄。面板持有一组句柄，不关心具体类型。
pub type EntityHandle = Rc<dyn EntityModel>;

/// 面板需要的最小实体行为。
pub trait EntityModel {
    fn kind(&self) -> EntityKind;
    fn id(&self) -> &str;
    fn project_id(&self) -> &str;
    /// 列表 / 标题上显示的文本。
    fn display_name(&self) -> String;
    /// 搜索匹配（大小写不敏感）。
    fn matches(&self, query: &str) -> bool;
    /// 详情只读行（已过滤空值）。
    fn detail_rows(&self) -> Vec<(String, String)>;
    /// 当前可编辑字段。
    fn fields(&self) -> Vec<FieldDef>;
    /// 把表单值写回一份副本，返回新的实体句柄。
    fn with_fields(&self, fields: &[FieldDef]) -> EntityHandle;
    /// 创建请求体。
    fn create_body(&self, project_id: &str) -> Value;
    /// 更新请求体（部分字段为空时后端会保留旧值）。
    fn update_body(&self) -> Value;
}
