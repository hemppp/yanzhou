//! 关系图谱数据模型与构图口径（纯函数，不碰 DOM）。
//!
//! 口径见 `docs/design/relation-graph-optimization-contract.md`：
//! - 三视图：角色关系 / 物品流转 / 地点关联；
//! - 只读：只用三个实体列表接口；
//! - 每条关系一条边（同一对多关系保留方向/说明/章节，用并行弧线分开）；
//! - 节点按 `data-node-key` 升序、边按 id 升序，遍历不依赖 HashMap 顺序。

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

// ---------------------------------------------------------------------------
// 反序列化：区分「字段缺失」与「显式 null」（章节已删除徽标依赖这一点）
// ---------------------------------------------------------------------------

fn deserialize_present<'de, D>(deserializer: D) -> Result<Option<Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Value::deserialize(deserializer).map(Some)
}

// ---------------------------------------------------------------------------
// 接口 DTO（只收图谱用到的字段；未知字段忽略）
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Character {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub backstory: Option<String>,
    #[serde(default)]
    pub personality: Option<String>,
    #[serde(default)]
    pub appearance: Option<String>,
    /// 构图唯一来源；`backRelations` 是只读镜像，不参与构图。
    #[serde(default)]
    pub relations: Vec<CharacterRelation>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterRelation {
    #[serde(default)]
    pub target_id: String,
    #[serde(rename = "type", default)]
    pub rel_type: String,
    #[serde(default)]
    pub direction: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub chapter_id: Option<String>,
    /// 缺失 → `None`；显式 `null` → `Some(Value::Null)`；数字 → `Some(Number)`。
    #[serde(default, deserialize_with = "deserialize_present")]
    pub chapter: Option<Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "type", default)]
    pub item_type: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// 接口契约为 `string[]`；宽松按 Value 收，兼容对象形式。
    #[serde(default)]
    pub current_holders: Vec<Value>,
    #[serde(default)]
    pub holders: Vec<ItemHolder>,
    #[serde(default)]
    pub relations: Vec<ItemRelation>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemHolder {
    #[serde(default)]
    pub character_id: String,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub chapter_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_present")]
    pub chapter: Option<Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemRelation {
    #[serde(default)]
    pub target_item_id: String,
    #[serde(rename = "type", default)]
    pub rel_type: String,
    #[serde(default)]
    pub description: Option<String>,
    /// 物品关系只有旧数字章节序（无 chapterId）。
    #[serde(default, deserialize_with = "deserialize_present")]
    pub chapter: Option<Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Location {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub world: Option<String>,
    #[serde(default)]
    pub relations: Vec<LocationRelation>,
    // 地图 2.0 追加字段（`#[serde(default)]` 向后兼容；图谱构图不读这些字段）。
    #[serde(default)]
    pub latitude: Option<f64>,
    #[serde(default)]
    pub longitude: Option<f64>,
    /// 旧列：地图忽略、不读不写（视图状态只进 localStorage）。
    #[serde(default)]
    pub map_zoom: Option<i64>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// 章节 id 字符串数组（旧数字章序由后端写入规范化兜底）。
    #[serde(default)]
    pub chapters: Vec<Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocationRelation {
    #[serde(default)]
    pub target_id: String,
    #[serde(default)]
    pub target_kind: Option<String>,
    #[serde(rename = "type", default)]
    pub rel_type: String,
    #[serde(default)]
    pub description: Option<String>,
    /// 关系章节锚点（后端按活跃章节投影 `chapter`：章序或 null）。
    #[serde(default)]
    pub chapter_id: Option<String>,
    /// 兼容旧数据：数字章序（迁移后不再为数字 order 做 UI 兼容）。
    #[serde(default, deserialize_with = "deserialize_present")]
    pub chapter: Option<Value>,
}

// ---------------------------------------------------------------------------
// 视图 / 节点 / 边模型
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GraphView {
    Characters,
    Items,
    Locations,
}

impl GraphView {
    pub const ALL: [GraphView; 3] = [
        GraphView::Characters,
        GraphView::Items,
        GraphView::Locations,
    ];

    pub fn label(self) -> &'static str {
        match self {
            GraphView::Characters => "角色关系",
            GraphView::Items => "物品流转",
            GraphView::Locations => "地点关联",
        }
    }

    /// DOM / aria 用的稳定键。
    pub fn key(self) -> &'static str {
        match self {
            GraphView::Characters => "characters",
            GraphView::Items => "items",
            GraphView::Locations => "locations",
        }
    }

    /// 空数据（该视图主实体 0 个）时的空态文案。
    pub fn empty_state(self) -> (&'static str, &'static str) {
        match self {
            GraphView::Characters => ("还没有角色", "先在「角色」页签创建角色与关系"),
            GraphView::Items => ("还没有物品", "先在「物品」页签创建物品与持有者"),
            GraphView::Locations => ("还没有地点", "先在「地点」页签创建地点与关系"),
        }
    }

    /// 有实体但无边时的提示。
    pub fn isolated_hint(self) -> &'static str {
        match self {
            GraphView::Characters => "暂无角色关系",
            GraphView::Items => "暂无持有或物品关系",
            GraphView::Locations => "暂无地点关系",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub enum NodeKind {
    Character,
    Item,
    Location,
}

impl NodeKind {
    pub fn prefix(self) -> &'static str {
        match self {
            NodeKind::Character => "char",
            NodeKind::Item => "item",
            NodeKind::Location => "loc",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            NodeKind::Character => "角色",
            NodeKind::Item => "物品",
            NodeKind::Location => "地点",
        }
    }
}

/// 节点键：`char:{id}` / `item:{id}` / `loc:{id}`。
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeKey {
    pub kind: NodeKind,
    pub id: String,
}

impl NodeKey {
    pub fn character(id: impl Into<String>) -> Self {
        Self { kind: NodeKind::Character, id: id.into() }
    }

    pub fn item(id: impl Into<String>) -> Self {
        Self { kind: NodeKind::Item, id: id.into() }
    }

    pub fn location(id: impl Into<String>) -> Self {
        Self { kind: NodeKind::Location, id: id.into() }
    }

    pub fn dom_key(&self) -> String {
        format!("{}:{}", self.kind.prefix(), self.id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeKind {
    CharacterRelation,
    Hold,
    ItemRelation,
    LocationRelation,
}

/// 物品流转史的一行（详情侧栏展示；未知角色条目在构图时已跳过）。
#[derive(Clone, Debug, PartialEq)]
pub struct HolderHistoryRow {
    pub character_name: String,
    pub chapter: Option<String>,
    pub action: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GraphNode {
    pub key: NodeKey,
    /// 完整名称（trim 后空 → 「未命名」）；画布上展示时再截 12 字符。
    pub label: String,
    pub role: Option<String>,
    pub item_type: Option<String>,
    pub world: Option<String>,
    pub aliases: Vec<String>,
    pub bio: Option<String>,
    pub description: Option<String>,
    pub tags: Vec<String>,
    /// 物品节点：有效当前持有者（角色节点键）。
    pub current_holders: Vec<NodeKey>,
    /// 物品节点：流转史（原数组顺序，已跳过未知角色）。
    pub holder_history: Vec<HolderHistoryRow>,
    pub radius: f64,
    pub degree: usize,
    pub x: f64,
    pub y: f64,
    pub vx: f64,
    pub vy: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GraphEdge {
    pub id: String,
    /// `source` 是箭头起点、`target` 是箭头终点；无箭头边仅用于定位标签。
    pub source: usize,
    pub target: usize,
    pub kind: EdgeKind,
    pub label: String,
    /// trim 后的关系类型原文（去重键用）。
    pub rel_type: String,
    pub directed: bool,
    pub description: Option<String>,
    pub chapter_id: Option<String>,
    pub chapter: Option<Value>,
    pub dashed: bool,
    /// 同一对节点的并行弧线编号（按边 id 升序）。
    pub parallel_index: usize,
    pub parallel_count: usize,
}

impl GraphEdge {
    pub fn chapter_text(&self) -> Option<String> {
        chapter_text(&self.chapter, self.chapter_id.as_deref())
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Selection {
    #[default]
    None,
    Node(NodeKey),
    Edge(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct RelationRow {
    pub edge_id: String,
    pub other_key: NodeKey,
    pub other_label: String,
    /// 相对当前节点的方向：`→` 指出 / `←` 指入 / `—` 无向。
    pub arrow: &'static str,
    pub label: String,
    pub chapter: Option<String>,
    pub description: Option<String>,
}

// ---------------------------------------------------------------------------
// 文本 / 标签 / 章节
// ---------------------------------------------------------------------------

/// 按 Unicode 字符截断，超长加「…」。
pub fn truncate_chars(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max).collect();
    out.push('…');
    out
}

/// 画布上的节点显示名（截 12 字符）。
pub fn display_label(node: &GraphNode) -> String {
    truncate_chars(&node.label, 12)
}

fn trim_non_empty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn opt_trim(value: &Option<String>) -> Option<String> {
    value.as_deref().and_then(trim_non_empty)
}

fn first_non_empty(values: [&Option<String>; 3]) -> Option<String> {
    values.into_iter().find_map(opt_trim)
}

fn display_name(name: &str) -> String {
    trim_non_empty(name).unwrap_or_else(|| "未命名".to_string())
}

pub fn normalize_direction(direction: Option<&str>) -> &'static str {
    match direction.map(str::trim).unwrap_or_default() {
        "from" => "from",
        "to" => "to",
        _ => "mutual",
    }
}

pub fn role_label(role: Option<&str>) -> &'static str {
    match role.map(str::trim).unwrap_or_default() {
        "protagonist" => "主角",
        "femaleLead" => "女主",
        "supporting" => "配角",
        "minor" => "路人甲",
        _ => "未设定",
    }
}

pub fn item_type_label(item_type: Option<&str>) -> String {
    let Some(raw) = item_type.map(str::trim).filter(|value| !value.is_empty()) else {
        return "未分类".to_string();
    };
    match raw {
        "weapon" => "武器".to_string(),
        "armor" => "防具".to_string(),
        "clothing" => "衣物".to_string(),
        "treasure" => "宝物".to_string(),
        "token" => "信物".to_string(),
        "artifact" => "法器".to_string(),
        "medicine" => "药物".to_string(),
        "potion" => "丹药".to_string(),
        "book" => "书籍".to_string(),
        "scroll" => "卷轴".to_string(),
        "document" => "文书".to_string(),
        "key" => "钥匙".to_string(),
        "gem" => "宝石".to_string(),
        "vehicle" => "载具".to_string(),
        "tool" => "工具".to_string(),
        "food" => "食物".to_string(),
        "plant" => "植物".to_string(),
        "animal" => "动物".to_string(),
        "prop" => "道具".to_string(),
        "other" => "其他".to_string(),
        _ => raw.to_string(),
    }
}

pub fn item_relation_label(rel_type: &str) -> String {
    match rel_type.trim() {
        "paired_with" => "配对".to_string(),
        "contains" => "包含".to_string(),
        "part_of" => "部件".to_string(),
        "opposite_of" => "对立".to_string(),
        "transforms_into" => "变形".to_string(),
        "related_to" => "关联".to_string(),
        "" => "关联".to_string(),
        other => other.to_string(),
    }
}

pub fn location_relation_label(rel_type: &str) -> String {
    match rel_type.trim() {
        "located_in" => "位于".to_string(),
        "nearby" => "邻近".to_string(),
        "routes_to" => "通往".to_string(),
        "related_to" => "关联".to_string(),
        "" => "关联".to_string(),
        other => other.to_string(),
    }
}

pub fn holder_action_label(action: Option<&str>) -> &'static str {
    match action.map(str::trim).unwrap_or_default() {
        "gained" => "获得",
        "lost" => "失去",
        "transferred" => "转移",
        "held" => "持有",
        _ => "持有",
    }
}

fn chapter_number(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|value| value.round() as i64)),
        Value::String(text) => text.trim().parse::<i64>().ok(),
        _ => None,
    }
}

/// 章节徽标：
/// - `chapter` 为数字 → `第 N 章`；
/// - `chapter` 显式为 `null` 且 `chapterId` 非空 → `章节已删除`；
/// - 其它（字段缺失 / null 且无 chapterId）→ 不显示。
pub fn chapter_text(chapter: &Option<Value>, chapter_id: Option<&str>) -> Option<String> {
    match chapter {
        Some(Value::Null) => chapter_id
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(|_| "章节已删除".to_string()),
        Some(value) => chapter_number(value).map(|order| format!("第 {order} 章")),
        None => None,
    }
}

// ---------------------------------------------------------------------------
// 有效当前持有者
// ---------------------------------------------------------------------------

fn holder_id_from_value(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => trim_non_empty(text),
        Value::Object(map) => map
            .get("characterId")
            .or_else(|| map.get("id"))
            .and_then(Value::as_str)
            .and_then(trim_non_empty),
        _ => None,
    }
}

/// 有效当前持有者：
/// 1. `currentHolders` 过滤有效角色后非空 → 直接用；
/// 2. 为空 → 按章节序（数字；缺失 / null → `i64::MAX`，同键保持数组顺序）重放
///    `holders`：`gained` / `transferred` 加入（去重），`lost` 移除，其余不改变。
pub fn effective_current_holders(item: &Item, valid_characters: &HashSet<String>) -> Vec<String> {
    let mut direct = Vec::new();
    for value in &item.current_holders {
        if let Some(id) = holder_id_from_value(value) {
            if valid_characters.contains(&id) && !direct.contains(&id) {
                direct.push(id);
            }
        }
    }
    if !direct.is_empty() {
        return direct;
    }

    let mut indexed: Vec<(usize, &ItemHolder)> = item.holders.iter().enumerate().collect();
    indexed.sort_by_key(|(index, holder)| {
        let order = holder
            .chapter
            .as_ref()
            .and_then(chapter_number)
            .unwrap_or(i64::MAX);
        (order, *index)
    });

    let mut current: Vec<String> = Vec::new();
    for (_, holder) in indexed {
        let Some(id) = trim_non_empty(&holder.character_id) else {
            continue;
        };
        if !valid_characters.contains(&id) {
            continue;
        }
        match holder.action.as_deref().map(str::trim).unwrap_or_default() {
            "gained" | "transferred" => {
                if !current.contains(&id) {
                    current.push(id);
                }
            }
            "lost" => {
                current.retain(|existing| existing != &id);
            }
            _ => {}
        }
    }
    current
}

// ---------------------------------------------------------------------------
// 节点半径 / 公共收尾
// ---------------------------------------------------------------------------

fn character_base_radius(role: Option<&str>) -> f64 {
    match role.map(str::trim).unwrap_or_default() {
        "protagonist" => 20.0,
        "femaleLead" => 18.0,
        "supporting" => 15.0,
        "minor" => 12.0,
        _ => 14.0,
    }
}

fn base_radius(node: &GraphNode) -> f64 {
    match node.key.kind {
        NodeKind::Character => character_base_radius(node.role.as_deref()),
        NodeKind::Item => 15.0,
        NodeKind::Location => 17.0,
    }
}

fn finalize_nodes(mut nodes: Vec<GraphNode>, mut edges: Vec<GraphEdge>) -> (Vec<GraphNode>, Vec<GraphEdge>) {
    edges.sort_by(|a, b| a.id.cmp(&b.id));

    let mut degrees = vec![0usize; nodes.len()];
    for edge in &edges {
        if let Some(slot) = degrees.get_mut(edge.source) {
            *slot += 1;
        }
        if let Some(slot) = degrees.get_mut(edge.target) {
            *slot += 1;
        }
    }
    for (index, node) in nodes.iter_mut().enumerate() {
        let degree = degrees[index];
        node.degree = degree;
        node.radius = base_radius(node) + 0.5 * (degree.min(8) as f64);
    }

    // 同一对节点（无序）的并行弧线编号：边已按 id 升序，组内顺序即 id 升序。
    let mut groups: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (index, edge) in edges.iter().enumerate() {
        let pair = if edge.source <= edge.target {
            (edge.source, edge.target)
        } else {
            (edge.target, edge.source)
        };
        groups.entry(pair).or_default().push(index);
    }
    for members in groups.values() {
        let count = members.len();
        for (order, &edge_index) in members.iter().enumerate() {
            edges[edge_index].parallel_index = order;
            edges[edge_index].parallel_count = count;
        }
    }

    (nodes, edges)
}

fn sort_and_dedup_characters(characters: &[Character]) -> Vec<(String, &Character)> {
    let mut items: Vec<(String, &Character)> = characters
        .iter()
        .filter_map(|character| {
            let id = trim_non_empty(&character.id)?;
            Some((id, character))
        })
        .collect();
    items.sort_by(|a, b| a.0.cmp(&b.0));
    let mut seen = HashSet::new();
    items.retain(|(id, _)| seen.insert(id.clone()));
    items
}

fn sort_and_dedup_items(items: &[Item]) -> Vec<(String, &Item)> {
    let mut list: Vec<(String, &Item)> = items
        .iter()
        .filter_map(|item| {
            let id = trim_non_empty(&item.id)?;
            Some((id, item))
        })
        .collect();
    list.sort_by(|a, b| a.0.cmp(&b.0));
    let mut seen = HashSet::new();
    list.retain(|(id, _)| seen.insert(id.clone()));
    list
}

fn sort_and_dedup_locations(locations: &[Location]) -> Vec<(String, &Location)> {
    let mut list: Vec<(String, &Location)> = locations
        .iter()
        .filter_map(|location| {
            let id = trim_non_empty(&location.id)?;
            Some((id, location))
        })
        .collect();
    list.sort_by(|a, b| a.0.cmp(&b.0));
    let mut seen = HashSet::new();
    list.retain(|(id, _)| seen.insert(id.clone()));
    list
}

fn character_node(id: &str, character: &Character) -> GraphNode {
    let role = opt_trim(&character.role);
    let aliases: Vec<String> = character
        .aliases
        .iter()
        .filter_map(|alias| trim_non_empty(alias))
        .collect();
    GraphNode {
        key: NodeKey::character(id),
        label: display_name(&character.name),
        bio: first_non_empty([&character.backstory, &character.personality, &character.appearance]),
        role,
        item_type: None,
        world: None,
        aliases,
        description: None,
        tags: Vec::new(),
        current_holders: Vec::new(),
        holder_history: Vec::new(),
        radius: 0.0,
        degree: 0,
        x: 0.0,
        y: 0.0,
        vx: 0.0,
        vy: 0.0,
    }
}

fn empty_node(key: NodeKey, label: String) -> GraphNode {
    GraphNode {
        key,
        label,
        role: None,
        item_type: None,
        world: None,
        aliases: Vec::new(),
        bio: None,
        description: None,
        tags: Vec::new(),
        current_holders: Vec::new(),
        holder_history: Vec::new(),
        radius: 0.0,
        degree: 0,
        x: 0.0,
        y: 0.0,
        vx: 0.0,
        vy: 0.0,
    }
}

// ---------------------------------------------------------------------------
// 构图：角色关系
// ---------------------------------------------------------------------------

pub fn build_character_graph(characters: &[Character]) -> (Vec<GraphNode>, Vec<GraphEdge>) {
    let list = sort_and_dedup_characters(characters);
    let mut nodes: Vec<GraphNode> = list
        .iter()
        .map(|(id, character)| character_node(id, character))
        .collect();

    let index_of: HashMap<&str, usize> = list
        .iter()
        .enumerate()
        .map(|(index, (id, _))| (id.as_str(), index))
        .collect();

    let mut edges = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (owner_index, (owner_id, character)) in list.iter().enumerate() {
        for relation in &character.relations {
            let Some(target_id) = trim_non_empty(&relation.target_id) else {
                continue;
            };
            if target_id == *owner_id {
                continue;
            }
            let Some(&target_index) = index_of.get(target_id.as_str()) else {
                continue;
            };
            let rel_type = relation.rel_type.trim().to_string();
            let direction = normalize_direction(relation.direction.as_deref());
            let (lo, hi) = if owner_id.as_str() <= target_id.as_str() {
                (owner_id.as_str(), target_id.as_str())
            } else {
                (target_id.as_str(), owner_id.as_str())
            };
            let canon_dir = match direction {
                "mutual" => "mutual",
                "from" if owner_id.as_str() == lo => "lo_hi",
                "from" => "hi_lo",
                "to" if owner_id.as_str() == lo => "hi_lo",
                _ => "lo_hi",
            };
            let id = format!("crel:{lo}:{hi}:{rel_type}:{canon_dir}");
            if !seen.insert(id.clone()) {
                continue;
            }
            let (source, target) = match direction {
                "to" => (target_index, owner_index),
                _ => (owner_index, target_index),
            };
            edges.push(GraphEdge {
                id,
                source,
                target,
                kind: EdgeKind::CharacterRelation,
                label: if rel_type.is_empty() { "关系".to_string() } else { rel_type.clone() },
                rel_type,
                directed: direction != "mutual",
                description: opt_trim(&relation.description),
                chapter_id: opt_trim(&relation.chapter_id),
                chapter: relation.chapter.clone(),
                dashed: false,
                parallel_index: 0,
                parallel_count: 0,
            });
        }
    }

    nodes.shrink_to_fit();
    finalize_nodes(nodes, edges)
}

// ---------------------------------------------------------------------------
// 构图：物品流转
// ---------------------------------------------------------------------------

pub fn build_item_graph(items: &[Item], characters: &[Character]) -> (Vec<GraphNode>, Vec<GraphEdge>) {
    let char_list = sort_and_dedup_characters(characters);
    let char_by_id: HashMap<&str, &Character> = char_list
        .iter()
        .map(|(id, character)| (id.as_str(), *character))
        .collect();
    let valid_chars: HashSet<String> = char_list.iter().map(|(id, _)| id.clone()).collect();
    let item_list = sort_and_dedup_items(items);
    let valid_items: HashSet<&str> = item_list.iter().map(|(id, _)| id.as_str()).collect();

    // 每个物品的有效当前持有者（按物品节点序计算一次）。
    let mut holders_by_item: Vec<Vec<String>> = Vec::with_capacity(item_list.len());
    for (_, item) in &item_list {
        holders_by_item.push(effective_current_holders(item, &valid_chars));
    }

    // 角色节点：出现在有效当前持有者或 holders[].characterId 中、且存在于角色列表。
    let mut char_ids: Vec<String> = Vec::new();
    let mut char_seen: HashSet<String> = HashSet::new();
    for (item_index, (_, item)) in item_list.iter().enumerate() {
        for holder_id in &holders_by_item[item_index] {
            if valid_chars.contains(holder_id) && char_seen.insert(holder_id.clone()) {
                char_ids.push(holder_id.clone());
            }
        }
        for holder in &item.holders {
            if let Some(holder_id) = trim_non_empty(&holder.character_id) {
                if valid_chars.contains(&holder_id) && char_seen.insert(holder_id.clone()) {
                    char_ids.push(holder_id.clone());
                }
            }
        }
    }
    char_ids.sort();

    // 节点：角色（char:）在前、物品（item:）在后，按 dom key 升序。
    let mut nodes: Vec<GraphNode> = Vec::new();
    for char_id in &char_ids {
        if let Some(character) = char_by_id.get(char_id.as_str()) {
            nodes.push(character_node(char_id, character));
        }
    }
    let mut char_index: HashMap<String, usize> = HashMap::new();
    for (index, node) in nodes.iter().enumerate() {
        if node.key.kind == NodeKind::Character {
            char_index.insert(node.key.id.clone(), index);
        }
    }
    let mut item_index: HashMap<String, usize> = HashMap::new();
    for (item_index_in_list, (item_id, item)) in item_list.iter().enumerate() {
        let node_index = nodes.len();
        item_index.insert(item_id.clone(), node_index);
        let effective = &holders_by_item[item_index_in_list];
        let current_holders: Vec<NodeKey> = effective
            .iter()
            .filter(|holder_id| char_index.contains_key(holder_id.as_str()))
            .map(|holder_id| NodeKey::character(holder_id.clone()))
            .collect();
        let mut holder_history = Vec::new();
        for holder in &item.holders {
            let Some(holder_id) = trim_non_empty(&holder.character_id) else {
                continue;
            };
            let Some(character) = char_by_id.get(holder_id.as_str()) else {
                continue;
            };
            holder_history.push(HolderHistoryRow {
                character_name: display_name(&character.name),
                chapter: chapter_text(&holder.chapter, holder.chapter_id.as_deref()),
                action: holder_action_label(holder.action.as_deref()),
            });
        }
        let tags: Vec<String> = item
            .tags
            .iter()
            .filter_map(|tag| trim_non_empty(tag))
            .collect();
        nodes.push(GraphNode {
            key: NodeKey::item(item_id.clone()),
            label: display_name(&item.name),
            role: None,
            item_type: opt_trim(&item.item_type),
            world: None,
            aliases: Vec::new(),
            bio: None,
            description: opt_trim(&item.description),
            tags,
            current_holders,
            holder_history,
            radius: 0.0,
            degree: 0,
            x: 0.0,
            y: 0.0,
            vx: 0.0,
            vy: 0.0,
        });
    }

    let mut edges = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    // 持有边：角色 → 物品。
    for (item_list_index, (item_id, _)) in item_list.iter().enumerate() {
        let Some(&target_index) = item_index.get(item_id.as_str()) else {
            continue;
        };
        for holder_id in &holders_by_item[item_list_index] {
            let Some(&source_index) = char_index.get(holder_id.as_str()) else {
                continue;
            };
            let id = format!("hold:{holder_id}:{item_id}");
            if !seen.insert(id.clone()) {
                continue;
            }
            edges.push(GraphEdge {
                id,
                source: source_index,
                target: target_index,
                kind: EdgeKind::Hold,
                label: "持有".to_string(),
                rel_type: "hold".to_string(),
                directed: true,
                description: None,
                chapter_id: None,
                chapter: None,
                dashed: false,
                parallel_index: 0,
                parallel_count: 0,
            });
        }
    }

    // 物品间关系。
    for (owner_id, item) in &item_list {
        let Some(&owner_index) = item_index.get(owner_id.as_str()) else {
            continue;
        };
        for relation in &item.relations {
            let Some(target_id) = trim_non_empty(&relation.target_item_id) else {
                continue;
            };
            if target_id == *owner_id || !valid_items.contains(target_id.as_str()) {
                continue;
            }
            let Some(&target_index) = item_index.get(target_id.as_str()) else {
                continue;
            };
            let rel_type = relation.rel_type.trim().to_string();
            let (lo, hi) = if owner_id.as_str() <= target_id.as_str() {
                (owner_id.as_str(), target_id.as_str())
            } else {
                (target_id.as_str(), owner_id.as_str())
            };
            let id = format!("irel:{lo}:{hi}:{rel_type}");
            if !seen.insert(id.clone()) {
                continue;
            }
            let symmetric = matches!(
                rel_type.as_str(),
                "paired_with" | "opposite_of" | "related_to"
            );
            edges.push(GraphEdge {
                id,
                source: owner_index,
                target: target_index,
                kind: EdgeKind::ItemRelation,
                label: item_relation_label(&rel_type),
                rel_type: rel_type.clone(),
                directed: !symmetric,
                description: opt_trim(&relation.description),
                chapter_id: None,
                chapter: relation.chapter.clone(),
                dashed: rel_type == "related_to",
                parallel_index: 0,
                parallel_count: 0,
            });
        }
    }

    nodes.shrink_to_fit();
    finalize_nodes(nodes, edges)
}

// ---------------------------------------------------------------------------
// 构图：地点关联
// ---------------------------------------------------------------------------

pub fn build_location_graph(
    locations: &[Location],
    characters: &[Character],
) -> (Vec<GraphNode>, Vec<GraphEdge>) {
    let char_list = sort_and_dedup_characters(characters);
    let char_by_id: HashMap<&str, &Character> = char_list
        .iter()
        .map(|(id, character)| (id.as_str(), *character))
        .collect();
    let valid_chars: HashSet<String> = char_list.iter().map(|(id, _)| id.clone()).collect();
    let location_list = sort_and_dedup_locations(locations);
    let location_by_id: HashMap<&str, &Location> = location_list
        .iter()
        .map(|(id, location)| (id.as_str(), *location))
        .collect();
    let valid_locations: HashSet<&str> = location_list.iter().map(|(id, _)| id.as_str()).collect();

    // 角色节点：只收显式 relations 中 targetKind=character 且存在的角色。
    let mut char_ids: Vec<String> = Vec::new();
    let mut char_seen: HashSet<String> = HashSet::new();
    for (location_id, location) in &location_list {
        for relation in &location.relations {
            let target_kind = relation.target_kind.as_deref().map(str::trim).unwrap_or_default();
            if target_kind != "character" {
                continue;
            }
            let Some(target_id) = trim_non_empty(&relation.target_id) else {
                continue;
            };
            if target_id == *location_id || !valid_chars.contains(&target_id) {
                continue;
            }
            if char_seen.insert(target_id.clone()) {
                char_ids.push(target_id);
            }
        }
    }
    char_ids.sort();

    let mut nodes: Vec<GraphNode> = Vec::new();
    for char_id in &char_ids {
        if let Some(character) = char_by_id.get(char_id.as_str()) {
            nodes.push(character_node(char_id, character));
        }
    }
    let mut char_index: HashMap<String, usize> = HashMap::new();
    for (index, node) in nodes.iter().enumerate() {
        if node.key.kind == NodeKind::Character {
            char_index.insert(node.key.id.clone(), index);
        }
    }
    let mut location_index: HashMap<String, usize> = HashMap::new();
    for (location_id, location) in &location_list {
        let node_index = nodes.len();
        location_index.insert(location_id.clone(), node_index);
        let mut node = empty_node(NodeKey::location(location_id.clone()), display_name(&location.name));
        node.world = opt_trim(&location.world);
        node.description = opt_trim(&location.description);
        nodes.push(node);
    }

    let mut edges = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (location_id, location) in &location_list {
        let Some(&owner_index) = location_index.get(location_id.as_str()) else {
            continue;
        };
        for relation in &location.relations {
            let Some(target_id) = trim_non_empty(&relation.target_id) else {
                continue;
            };
            if target_id == *location_id {
                continue;
            }
            let target_kind = relation.target_kind.as_deref().map(str::trim).unwrap_or_default();
            let (target_index, target_is_character) = match target_kind {
                "location" => {
                    if !valid_locations.contains(target_id.as_str()) {
                        continue;
                    }
                    let Some(&index) = location_index.get(target_id.as_str()) else {
                        continue;
                    };
                    (index, false)
                }
                "character" => {
                    let Some(&index) = char_index.get(target_id.as_str()) else {
                        continue;
                    };
                    (index, true)
                }
                _ => continue,
            };
            let rel_type = relation.rel_type.trim().to_string();
            let (lo, hi) = if location_id.as_str() <= target_id.as_str() {
                (location_id.as_str(), target_id.as_str())
            } else {
                (target_id.as_str(), location_id.as_str())
            };
            let id = format!("lrel:{lo}:{hi}:{target_kind}:{rel_type}");
            if !seen.insert(id.clone()) {
                continue;
            }
            let (source, target, directed) = if rel_type == "nearby" {
                (owner_index, target_index, false)
            } else if rel_type == "located_in" && target_is_character {
                // 「角色 位于 地点」：边方向翻转成 角色 → 地点。
                (target_index, owner_index, true)
            } else {
                (owner_index, target_index, true)
            };
            edges.push(GraphEdge {
                id,
                source,
                target,
                kind: EdgeKind::LocationRelation,
                label: location_relation_label(&rel_type),
                rel_type: rel_type.clone(),
                directed,
                description: opt_trim(&relation.description),
                chapter_id: relation
                    .chapter_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .map(str::to_string),
                chapter: relation.chapter.clone(),
                dashed: false,
                parallel_index: 0,
                parallel_count: 0,
            });
        }
    }

    // 保证地点节点存在（location_by_id 仅用于校验；避免未使用警告）。
    let _ = location_by_id;

    nodes.shrink_to_fit();
    finalize_nodes(nodes, edges)
}

// ---------------------------------------------------------------------------
// 签名
// ---------------------------------------------------------------------------

/// 规范化 JSON 签名（字段顺序由结构体定义固定）。
pub fn signature<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

/// 两个资源合并签名（物品/地点视图依赖角色列表）。
pub fn signature_pair<A: Serialize, B: Serialize>(a: &A, b: &B) -> String {
    serde_json::to_string(&(a, b)).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// 搜索 / 详情行 / 读法 / aria
// ---------------------------------------------------------------------------

fn node_matches(node: &GraphNode, query_lower: &str) -> bool {
    let name_hit = node.label.to_lowercase().contains(query_lower);
    if name_hit {
        return true;
    }
    match node.key.kind {
        NodeKind::Character => node
            .aliases
            .iter()
            .any(|alias| alias.to_lowercase().contains(query_lower)),
        NodeKind::Item => node
            .tags
            .iter()
            .any(|tag| tag.to_lowercase().contains(query_lower)),
        NodeKind::Location => false,
    }
}

/// 搜索命中（全部节点，供命中环/降透明使用）。
pub fn search_matches(nodes: &[GraphNode], query: &str) -> HashSet<NodeKey> {
    let query_lower = query.trim().to_lowercase();
    if query_lower.is_empty() {
        return HashSet::new();
    }
    nodes
        .iter()
        .filter(|node| node_matches(node, &query_lower))
        .map(|node| node.key.clone())
        .collect()
}

/// 搜索结果列表：按名称小写升序、节点键升序；`limit` 截断（契约 8）。
pub fn search_nodes<'a>(nodes: &'a [GraphNode], query: &str, limit: usize) -> Vec<&'a GraphNode> {
    let query_lower = query.trim().to_lowercase();
    if query_lower.is_empty() || limit == 0 {
        return Vec::new();
    }
    let mut hits: Vec<&GraphNode> = nodes
        .iter()
        .filter(|node| node_matches(node, &query_lower))
        .collect();
    hits.sort_by(|a, b| {
        a.label
            .to_lowercase()
            .cmp(&b.label.to_lowercase())
            .then_with(|| a.key.dom_key().cmp(&b.key.dom_key()))
    });
    hits.truncate(limit);
    hits
}

/// 节点详情里的关系行：与该节点相连的全部边，按对端名称、边 id 升序。
pub fn node_relation_rows(
    node_key: &NodeKey,
    nodes: &[GraphNode],
    edges: &[GraphEdge],
) -> Vec<RelationRow> {
    let Some(node_index) = nodes.iter().position(|node| &node.key == node_key) else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for edge in edges {
        let (other_index, arrow) = if edge.source == node_index {
            (edge.target, if edge.directed { "→" } else { "—" })
        } else if edge.target == node_index {
            (edge.source, if edge.directed { "←" } else { "—" })
        } else {
            continue;
        };
        let Some(other) = nodes.get(other_index) else {
            continue;
        };
        rows.push(RelationRow {
            edge_id: edge.id.clone(),
            other_key: other.key.clone(),
            other_label: other.label.clone(),
            arrow,
            label: edge.label.clone(),
            chapter: edge.chapter_text(),
            description: edge.description.clone(),
        });
    }
    rows.sort_by(|a, b| {
        a.other_label
            .to_lowercase()
            .cmp(&b.other_label.to_lowercase())
            .then_with(|| a.edge_id.cmp(&b.edge_id))
    });
    rows
}

/// 同一对节点（无序）的全部边，按边 id 升序。
pub fn pair_edges<'a>(
    edge_id: &str,
    nodes: &[GraphNode],
    edges: &'a [GraphEdge],
) -> Vec<&'a GraphEdge> {
    let Some(edge) = edges.iter().find(|edge| edge.id == edge_id) else {
        return Vec::new();
    };
    let (Some(source), Some(target)) = (nodes.get(edge.source), nodes.get(edge.target)) else {
        return Vec::new();
    };
    let a = source.key.dom_key();
    let b = target.key.dom_key();
    let pair = if a <= b { (a, b) } else { (b, a) };
    let mut out: Vec<&GraphEdge> = edges
        .iter()
        .filter(|candidate| {
            let (Some(s), Some(t)) = (nodes.get(candidate.source), nodes.get(candidate.target)) else {
                return false;
            };
            let x = s.key.dom_key();
            let y = t.key.dom_key();
            let candidate_pair = if x <= y { (x, y) } else { (y, x) };
            candidate_pair == pair
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

pub fn edge_reading(edge: &GraphEdge, nodes: &[GraphNode]) -> String {
    let source = nodes.get(edge.source).map(|node| node.label.as_str()).unwrap_or("?");
    let target = nodes.get(edge.target).map(|node| node.label.as_str()).unwrap_or("?");
    let arrow = if edge.directed { "→" } else { "—" };
    format!("{source} {arrow} {target}")
}

pub fn edge_aria_label(edge: &GraphEdge, nodes: &[GraphNode]) -> String {
    format!("{}，类型：{}", edge_reading(edge, nodes), edge.label)
}

pub fn node_aria_label(node: &GraphNode) -> String {
    match node.key.kind {
        NodeKind::Character => format!(
            "角色 {}，{}，{} 条关系",
            node.label,
            role_label(node.role.as_deref()),
            node.degree
        ),
        NodeKind::Item => format!(
            "物品 {}，{}，{} 条关系",
            node.label,
            item_type_label(node.item_type.as_deref()),
            node.degree
        ),
        NodeKind::Location => format!("地点 {}，{} 条关系", node.label, node.degree),
    }
}

// ---------------------------------------------------------------------------
// 单测
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn character(id: &str, name: &str, role: Option<&str>) -> Character {
        Character {
            id: id.to_string(),
            name: name.to_string(),
            role: role.map(str::to_string),
            ..Default::default()
        }
    }

    fn rel(target: &str, rel_type: &str, direction: &str) -> CharacterRelation {
        CharacterRelation {
            target_id: target.to_string(),
            rel_type: rel_type.to_string(),
            direction: Some(direction.to_string()),
            ..Default::default()
        }
    }

    fn node_by_key<'a>(nodes: &'a [GraphNode], key: &NodeKey) -> &'a GraphNode {
        nodes.iter().find(|node| &node.key == key).expect("node exists")
    }

    // M1：节点数 = 角色数；每条有效关系一条边；同对两条不同关系 → 2 条边且 id 不同。
    #[test]
    fn character_graph_keeps_each_relation() {
        let mut a = character("a", "甲", Some("protagonist"));
        a.relations.push(rel("b", "师徒", "from"));
        a.relations.push(rel("b", "宿敌", "mutual"));
        let b = character("b", "乙", Some("supporting"));
        let (nodes, edges) = build_character_graph(&[a, b]);
        assert_eq!(nodes.len(), 2);
        assert_eq!(edges.len(), 2);
        assert_ne!(edges[0].id, edges[1].id);
        assert_eq!(nodes[0].key.dom_key(), "char:a");
        assert_eq!(nodes[1].key.dom_key(), "char:b");
        assert!(edges.iter().any(|edge| edge.label == "师徒" && edge.directed));
        assert!(edges.iter().any(|edge| edge.label == "宿敌" && !edge.directed));
        // 同对并行弧线编号 0 / 1。
        assert_eq!(edges.iter().filter(|e| e.parallel_count == 2).count(), 2);
    }

    // M2：方向：from → owner→target；to → target→owner；mutual → 无箭头。
    #[test]
    fn character_directions() {
        let mut a = character("a", "甲", None);
        a.relations.push(rel("b", "from关系", "from"));
        a.relations.push(rel("c", "to关系", "to"));
        a.relations.push(rel("d", "mutual关系", "mutual"));
        let (nodes, edges) = build_character_graph(&[
            a,
            character("b", "乙", None),
            character("c", "丙", None),
            character("d", "丁", None),
        ]);
        let index = |id: &str| nodes.iter().position(|n| n.key.id == id).unwrap();
        let edge = |label: &str| edges.iter().find(|e| e.label == label).unwrap();

        let from = edge("from关系");
        assert!(from.directed);
        assert_eq!((from.source, from.target), (index("a"), index("b")));

        let to = edge("to关系");
        assert!(to.directed);
        assert_eq!((to.source, to.target), (index("c"), index("a")));

        let mutual = edge("mutual关系");
        assert!(!mutual.directed);
        assert_eq!(edge_reading(mutual, &nodes), "甲 — 丁");
        assert_eq!(edge_reading(from, &nodes), "甲 → 乙");
        assert_eq!(edge_reading(to, &nodes), "丙 → 甲");
    }

    // M3：镜像重复只留 1 条；不同方向的两条（A→B 与 B→A 同类型）保留 2 条。
    #[test]
    fn character_mirror_dedupe() {
        let mut a = character("a", "甲", None);
        a.relations.push(rel("b", "师徒", "from"));
        let mut b = character("b", "乙", None);
        // 镜像：B 视角 owner=hi，direction=to 等价于 A→B。
        b.relations.push(rel("a", "师徒", "to"));
        let (_, edges) = build_character_graph(&[a.clone(), b.clone()]);
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].id, "crel:a:b:师徒:lo_hi");

        // 真正反向：B→A 与 A→B 并存。
        let mut b2 = character("b", "乙", None);
        b2.relations.push(rel("a", "师徒", "from"));
        let (_, edges) = build_character_graph(&[a, b2]);
        assert_eq!(edges.len(), 2);
        assert!(edges.iter().any(|e| e.id == "crel:a:b:师徒:lo_hi"));
        assert!(edges.iter().any(|e| e.id == "crel:a:b:师徒:hi_lo"));
    }

    // M4：未知 target、自环、缺字段条目被忽略。
    #[test]
    fn character_ignores_invalid_relations() {
        let mut a = character("a", "甲", None);
        a.relations.push(rel("ghost", "未知", "from"));
        a.relations.push(rel("a", "自环", "from"));
        a.relations.push(CharacterRelation::default());
        let b = character("b", "乙", None);
        let (nodes, edges) = build_character_graph(&[a, b]);
        assert_eq!(nodes.len(), 2);
        assert!(edges.is_empty());
    }

    // M5：物品节点 = 全部物品 + 持有/流转史中的有效角色；currentHolders 为空时重放 holders。
    #[test]
    fn item_graph_nodes_and_effective_holders() {
        let chars = vec![
            character("c1", "甲", None),
            character("c2", "乙", None),
            character("c3", "丙", None),
        ];
        let valid: HashSet<String> = ["c1", "c2", "c3"].iter().map(|s| s.to_string()).collect();

        let item_a = Item {
            id: "i1".into(),
            name: "玉佩".into(),
            current_holders: vec![json!("c1"), json!("c2"), json!("ghost")],
            ..Default::default()
        };
        let item_b = Item {
            id: "i2".into(),
            name: "长剑".into(),
            holders: vec![
                ItemHolder { character_id: "c1".into(), action: Some("gained".into()), chapter: Some(json!(1)), ..Default::default() },
                ItemHolder { character_id: "c1".into(), action: Some("lost".into()), chapter: Some(json!(3)), ..Default::default() },
                ItemHolder { character_id: "c2".into(), action: Some("gained".into()), chapter: Some(json!(2)), ..Default::default() },
                ItemHolder { character_id: "c2".into(), action: Some("transferred".into()), chapter: Some(json!(4)), ..Default::default() },
            ],
            ..Default::default()
        };
        assert_eq!(effective_current_holders(&item_a, &valid), vec!["c1", "c2"]);
        assert_eq!(effective_current_holders(&item_b, &valid), vec!["c2"]);

        let (nodes, edges) = build_item_graph(&[item_a, item_b], &chars);
        // 节点：全部物品 + 出现过的有效角色（c1、c2），c3 不入图。
        assert_eq!(nodes.len(), 4);
        assert!(nodes.iter().any(|n| n.key == NodeKey::character("c1")));
        assert!(nodes.iter().any(|n| n.key == NodeKey::character("c2")));
        assert!(!nodes.iter().any(|n| n.key == NodeKey::character("c3")));
        // 持有边：角色 → 物品；i1 两个持有者，i2 重放后 c2 一个持有者。
        assert_eq!(edges.iter().filter(|e| e.kind == EdgeKind::Hold).count(), 3);
        let hold = edges.iter().find(|e| e.id == "hold:c1:i1").unwrap();
        assert!(hold.directed);
        assert_eq!(hold.label, "持有");
        assert_eq!(nodes[hold.source].key, NodeKey::character("c1"));
        assert_eq!(nodes[hold.target].key, NodeKey::item("i1"));
        assert_eq!(edges.iter().find(|e| e.id == "hold:c2:i2").is_some(), true);
        assert_eq!(edges.iter().find(|e| e.id == "hold:c1:i2").is_none(), true);
        // 不生成「同属」派生边。
        assert!(edges.iter().all(|e| e.kind == EdgeKind::Hold));
    }

    // M6：物品关系对称/有向/未知类型/反向去重。
    #[test]
    fn item_relations_direction_and_dedupe() {
        let mut a = Item { id: "a".into(), name: "剑".into(), ..Default::default() };
        a.relations = vec![
            ItemRelation { target_item_id: "b".into(), rel_type: "paired_with".into(), ..Default::default() },
            ItemRelation { target_item_id: "c".into(), rel_type: "contains".into(), ..Default::default() },
            ItemRelation { target_item_id: "d".into(), rel_type: "custom_type".into(), ..Default::default() },
            ItemRelation { target_item_id: "ghost".into(), rel_type: "related_to".into(), ..Default::default() },
        ];
        let mut b = Item { id: "b".into(), name: "鞘".into(), ..Default::default() };
        // 反向重复存储：B.relations[A] 同一配对。
        b.relations = vec![ItemRelation { target_item_id: "a".into(), rel_type: "paired_with".into(), ..Default::default() }];
        let items = vec![
            a,
            b,
            Item { id: "c".into(), name: "匣".into(), ..Default::default() },
            Item { id: "d".into(), name: "异".into(), ..Default::default() },
        ];
        let (nodes, edges) = build_item_graph(&items, &[]);
        assert_eq!(edges.len(), 3);
        let paired = edges.iter().find(|e| e.label == "配对").unwrap();
        assert!(!paired.directed);
        let contains = edges.iter().find(|e| e.label == "包含").unwrap();
        assert!(contains.directed);
        assert_eq!(nodes[contains.source].key, NodeKey::item("a"));
        assert_eq!(nodes[contains.target].key, NodeKey::item("c"));
        let custom = edges.iter().find(|e| e.label == "custom_type").unwrap();
        assert!(custom.directed);
        assert_eq!(custom.id, "irel:a:d:custom_type");
        assert_eq!(edges.iter().filter(|e| e.id == "irel:a:b:paired_with").count(), 1);
    }

    // M7：地点视图只画显式 relations；共现不产生边；nearby 无箭头；located_in+character 翻转。
    #[test]
    fn location_graph_directions_and_explicit_only() {
        let chars = vec![
            Character { id: "p1".into(), name: "甲".into(), ..Default::default() },
            Character { id: "p2".into(), name: "乙".into(), ..Default::default() },
        ];
        let locations = vec![
            Location {
                id: "l1".into(),
                name: "青云宗".into(),
                world: Some("玄界".into()),
                relations: vec![
                    LocationRelation { target_id: "l2".into(), target_kind: Some("location".into()), rel_type: "located_in".into(), ..Default::default() },
                    LocationRelation { target_id: "l2".into(), target_kind: Some("location".into()), rel_type: "nearby".into(), ..Default::default() },
                    LocationRelation { target_id: "p1".into(), target_kind: Some("character".into()), rel_type: "located_in".into(), ..Default::default() },
                    LocationRelation { target_id: "ghost".into(), target_kind: Some("location".into()), rel_type: "routes_to".into(), ..Default::default() },
                    LocationRelation { target_id: "p2".into(), target_kind: Some("weird".into()), rel_type: "related_to".into(), ..Default::default() },
                ],
                ..Default::default()
            },
            Location { id: "l2".into(), name: "山门".into(), ..Default::default() },
            Location { id: "l3".into(), name: "孤峰".into(), ..Default::default() },
        ];
        let (nodes, edges) = build_location_graph(&locations, &chars);
        // 地点 3 个 + 显式关系里的角色 1 个（p2 非法 targetKind 不入图）。
        assert_eq!(nodes.len(), 4);
        assert!(nodes.iter().any(|n| n.key == NodeKey::character("p1")));
        assert!(!nodes.iter().any(|n| n.key == NodeKey::character("p2")));
        assert!(nodes.iter().any(|n| n.key == NodeKey::location("l3")));
        // l3 孤立，不产生共现边。
        assert!(node_relation_rows(&NodeKey::location("l3"), &nodes, &edges).is_empty());
        assert_eq!(edges.len(), 3);

        let index = |key: NodeKey| nodes.iter().position(|n| n.key == key).unwrap();
        let located = edges.iter().find(|e| e.id == "lrel:l1:l2:location:located_in").unwrap();
        assert!(located.directed);
        assert_eq!((located.source, located.target), (index(NodeKey::location("l1")), index(NodeKey::location("l2"))));

        let nearby = edges.iter().find(|e| e.id == "lrel:l1:l2:location:nearby").unwrap();
        assert!(!nearby.directed);
        assert_eq!(nearby.label, "邻近");

        let char_located = edges.iter().find(|e| e.id == "lrel:l1:p1:character:located_in").unwrap();
        assert!(char_located.directed);
        assert_eq!(
            (char_located.source, char_located.target),
            (index(NodeKey::character("p1")), index(NodeKey::location("l1")))
        );
        assert_eq!(edge_reading(char_located, &nodes), "甲 → 青云宗");
        assert_eq!(char_located.label, "位于");

        // 地点↔地点反向重复存储合并。
        let mut l2 = locations[1].clone();
        l2.relations.push(LocationRelation { target_id: "l1".into(), target_kind: Some("location".into()), rel_type: "located_in".into(), ..Default::default() });
        let (_, edges) = build_location_graph(&[locations[0].clone(), l2, locations[2].clone()], &chars);
        assert_eq!(edges.iter().filter(|e| e.id == "lrel:l1:l2:location:located_in").count(), 1);
    }

    // M8：边 id 唯一、稳定、按 id 升序；节点按 data-node-key 升序。
    #[test]
    fn ids_sorted_and_unique() {
        let mut a = character("z", "甲", None);
        a.relations.push(rel("m", "师徒", "from"));
        a.relations.push(rel("m", "师徒", "from"));
        let mut m = character("m", "乙", None);
        m.relations.push(rel("a", "对手", "to"));
        let (nodes, edges) = build_character_graph(&[a, m, character("a", "丙", None)]);
        let keys: Vec<String> = nodes.iter().map(|n| n.key.dom_key()).collect();
        let mut sorted_keys = keys.clone();
        sorted_keys.sort();
        assert_eq!(keys, sorted_keys);
        let ids: Vec<&str> = edges.iter().map(|e| e.id.as_str()).collect();
        let mut sorted_ids = ids.clone();
        sorted_ids.sort();
        assert_eq!(ids, sorted_ids);
        let unique: HashSet<&str> = ids.iter().copied().collect();
        assert_eq!(unique.len(), ids.len());
    }

    // M9：chapter_text。
    #[test]
    fn chapter_badges() {
        assert_eq!(chapter_text(&Some(json!(3)), None), Some("第 3 章".to_string()));
        assert_eq!(chapter_text(&Some(json!("12")), None), Some("第 12 章".to_string()));
        assert_eq!(chapter_text(&Some(Value::Null), Some("ch-1")), Some("章节已删除".to_string()));
        assert_eq!(chapter_text(&Some(Value::Null), None), None);
        assert_eq!(chapter_text(&None, Some("ch-1")), None);
        // 物品/地点关系只有旧数字序：null/缺失都不显示。
        assert_eq!(chapter_text(&Some(Value::Null), None), None);
        let edge = GraphEdge {
            id: "x".into(), source: 0, target: 1, kind: EdgeKind::ItemRelation,
            label: "关联".into(), rel_type: "related_to".into(), directed: false,
            description: None, chapter_id: Some("ignored".into()), chapter: Some(json!(2)),
            dashed: true, parallel_index: 0, parallel_count: 1,
        };
        assert_eq!(edge.chapter_text(), Some("第 2 章".to_string()));
    }

    // M10：搜索名称/别名/标签大小写不敏感；排序与截断；空查询不筛选。
    #[test]
    fn search_matches_and_sorts() {
        let nodes = vec![
            GraphNode { key: NodeKey::character("c2"), label: "Beta".into(), aliases: vec!["小乙".into()], ..empty_node(NodeKey::character("c2"), "Beta".into()) },
            GraphNode { key: NodeKey::character("c1"), label: "alpha".into(), aliases: vec!["BetaAlias".into()], ..empty_node(NodeKey::character("c1"), "alpha".into()) },
            GraphNode { key: NodeKey::item("i1"), label: "令牌".into(), tags: vec!["信物Tag".into()], ..empty_node(NodeKey::item("i1"), "令牌".into()) },
            GraphNode { key: NodeKey::location("l1"), label: "青云宗".into(), ..empty_node(NodeKey::location("l1"), "青云宗".into()) },
        ];
        assert!(search_nodes(&nodes, "   ", 8).is_empty());
        assert!(search_matches(&nodes, "  ").is_empty());

        let hits = search_nodes(&nodes, "beta", 8);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].key, NodeKey::character("c1")); // alpha < Beta
        assert_eq!(hits[1].key, NodeKey::character("c2"));
        assert_eq!(search_matches(&nodes, "beta").len(), 2);

        assert_eq!(search_nodes(&nodes, "小乙", 8).len(), 1);
        assert_eq!(search_nodes(&nodes, "信物tag", 8).len(), 1);
        assert!(search_nodes(&nodes, "青云", 8).len() == 1);

        // limit 截断。
        let many: Vec<GraphNode> = (0..12)
            .map(|i| empty_node(NodeKey::character(format!("c{i:02}")), format!("角色{i:02}")))
            .collect();
        let hits = search_nodes(&many, "角色", 8);
        assert_eq!(hits.len(), 8);
        assert_eq!(hits[0].key.id, "c00");
        assert_eq!(hits[7].key.id, "c07");
    }

    // M16：边读法（含 located_in + character 翻转）。
    #[test]
    fn edge_reading_and_aria() {
        let nodes = vec![
            empty_node(NodeKey::character("a"), "甲".into()),
            empty_node(NodeKey::location("l"), "某地".into()),
        ];
        let mut edge = GraphEdge {
            id: "lrel:a:l:character:located_in".into(),
            source: 0,
            target: 1,
            kind: EdgeKind::LocationRelation,
            label: "位于".into(),
            rel_type: "located_in".into(),
            directed: true,
            description: None,
            chapter_id: None,
            chapter: None,
            dashed: false,
            parallel_index: 0,
            parallel_count: 1,
        };
        assert_eq!(edge_reading(&edge, &nodes), "甲 → 某地");
        assert_eq!(edge_aria_label(&edge, &nodes), "甲 → 某地，类型：位于");
        edge.directed = false;
        assert_eq!(edge_reading(&edge, &nodes), "甲 — 某地");
    }

    #[test]
    fn truncation_and_labels() {
        assert_eq!(truncate_chars("一二三四五六七八九十十一十二", 12), "一二三四五六七八九十十一…");
        assert_eq!(truncate_chars("短", 12), "短");
        assert_eq!(display_name("  "), "未命名");
        assert_eq!(item_type_label(None), "未分类");
        assert_eq!(item_type_label(Some("token")), "信物");
        assert_eq!(item_type_label(Some("custom")), "custom");
        assert_eq!(holder_action_label(Some("transferred")), "转移");
        assert_eq!(holder_action_label(Some("unknown")), "持有");
        assert_eq!(location_relation_label("nearby"), "邻近");
        assert_eq!(location_relation_label(""), "关联");
    }

    #[test]
    fn node_relation_rows_and_pair_edges() {
        let mut a = character("a", "甲", None);
        a.relations.push(rel("b", "师徒", "from"));
        a.relations.push(rel("b", "宿敌", "mutual"));
        let mut b = character("b", "乙", None);
        b.relations.push(rel("a", "同门", "to"));
        let (nodes, edges) = build_character_graph(&[a, b]);
        let rows_a = node_relation_rows(&NodeKey::character("a"), &nodes, &edges);
        assert_eq!(rows_a.len(), 3);
        // 对端同名，按边 id 升序：crel:a:b:同门:hi_lo < crel:a:b:宿敌:mutual < crel:a:b:师徒:lo_hi
        assert_eq!(rows_a[0].label, "同门");
        assert_eq!(rows_a[0].arrow, "→");
        assert_eq!(rows_a[1].label, "宿敌");
        assert_eq!(rows_a[1].arrow, "—");
        assert_eq!(rows_a[2].label, "师徒");
        assert_eq!(rows_a[2].arrow, "→");

        let rows_b = node_relation_rows(&NodeKey::character("b"), &nodes, &edges);
        let shitu = rows_b.iter().find(|row| row.label == "师徒").unwrap();
        assert_eq!(shitu.arrow, "←");

        let pair = pair_edges("crel:a:b:师徒:lo_hi", &nodes, &edges);
        assert_eq!(pair.len(), 3);
        let ids: Vec<&str> = pair.iter().map(|e| e.id.as_str()).collect();
        let mut sorted = ids.clone();
        sorted.sort();
        assert_eq!(ids, sorted);
    }

    #[test]
    fn serde_chapter_null_vs_missing() {
        let rel_present: CharacterRelation = serde_json::from_value(json!({
            "targetId": "b",
            "type": "师徒",
            "direction": "from",
            "chapterId": "ch-1",
            "chapter": null
        }))
        .unwrap();
        assert_eq!(rel_present.chapter, Some(Value::Null));
        assert_eq!(chapter_text(&rel_present.chapter, rel_present.chapter_id.as_deref()), Some("章节已删除".to_string()));

        let rel_missing: CharacterRelation = serde_json::from_value(json!({
            "targetId": "b",
            "type": "师徒"
        }))
        .unwrap();
        assert_eq!(rel_missing.chapter, None);
        assert_eq!(rel_missing.direction.as_deref(), None);
        assert_eq!(normalize_direction(rel_missing.direction.as_deref()), "mutual");
    }

    #[test]
    fn item_holder_history_skips_unknown_and_preserves_order() {
        let chars = vec![character("c1", "甲", None), character("c2", "乙", None)];
        let item = Item {
            id: "i1".into(),
            name: "剑".into(),
            holders: vec![
                ItemHolder { character_id: "c2".into(), action: Some("gained".into()), chapter: Some(json!(2)), ..Default::default() },
                ItemHolder { character_id: "ghost".into(), action: Some("gained".into()), chapter: Some(json!(3)), ..Default::default() },
                ItemHolder { character_id: "c1".into(), action: Some("transferred".into()), chapter: Some(json!(1)), ..Default::default() },
            ],
            ..Default::default()
        };
        let (nodes, _) = build_item_graph(&[item], &chars);
        let item_node = node_by_key(&nodes, &NodeKey::item("i1"));
        assert_eq!(item_node.holder_history.len(), 2);
        assert_eq!(item_node.holder_history[0].character_name, "乙");
        assert_eq!(item_node.holder_history[0].chapter.as_deref(), Some("第 2 章"));
        assert_eq!(item_node.holder_history[0].action, "获得");
        assert_eq!(item_node.holder_history[1].character_name, "甲");
        assert_eq!(item_node.holder_history[1].action, "转移");
        assert_eq!(item_node.holder_history[1].chapter.as_deref(), Some("第 1 章"));
    }

    #[test]
    fn signatures_are_stable_and_sensitive() {
        let a = vec![character("a", "甲", Some("protagonist"))];
        let b = vec![character("a", "甲", Some("protagonist"))];
        assert_eq!(signature(&a), signature(&b));
        let c = vec![character("a", "甲改名", Some("protagonist"))];
        assert_ne!(signature(&a), signature(&c));
        assert_eq!(signature_pair(&a, &b), signature_pair(&b, &a));
    }
}
