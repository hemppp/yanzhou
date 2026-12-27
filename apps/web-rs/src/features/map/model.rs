//! 世界地图 2.0 数据模型与纯函数（不碰 DOM）。
//!
//! 口径：`.tmp/map-2.0-architecture.md` §3.4/§4 + 总控裁决（2026-12-27）：
//! - 世界分组：`trim(world)` 非空 → 原名，否则 `__none__`（「未分世界」）；
//! - 投影：真等距线性投影 `((lng + lat)·cos30, (lng - lat)·sin30)`（北 → 右上、东 → 右下）；
//! - 节点屏幕定尺寸（`8 + 0.65·min(度,6)` px，8–11.9px），画布一律墨绿、**不用** `location.color`；
//! - 本章 = 标签下石青批注线 + 节点本体 2px 石青短标记（标签被避让隐藏时仍可见）；
//! - 边不可选中（只画线，无热区），同对多边并行弧线间距 34 world；
//! - 地形 = KDE 密度等高线（确定性、固定网格上限、>200 地点降级为同形环）；**地形是背景、不参与 fit**（fit 只按 places 包围盒，24px 留白、上限 800%，允许裁切地形）；
//! - 章节引用只按 id 解析，不再为旧数字章序做 UI 兼容（未知 → 「已删除章节」）；
//! - 合法 hex 颜色只用于详情/列表 8px 色点（`#rgb` / `#rrggbb`），不进画布。
//!
//! 关系图谱的构图/文案/章节投影复用 `features::graph::model`（不复制）。

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::features::graph::model::{
    build_location_graph, node_relation_rows, truncate_chars, Character, EdgeKind, GraphEdge,
    GraphNode, Location, NodeKey, NodeKind, RelationRow,
};

// ---------------------------------------------------------------------------
// 常量
// ---------------------------------------------------------------------------

pub const COS30: f64 = 0.8660254037844386;
pub const SIN30: f64 = 0.5;

/// 未分世界的内部键（不展示给用户）。
pub const WORLD_NONE: &str = "__none__";
pub const WORLD_NONE_LABEL: &str = "未分世界";

pub const MAP_MIN_ZOOM: f64 = 0.25;
/// 手动缩放上限（总控 seq 313 裁决：25%–800%）。
pub const MAP_MAX_ZOOM: f64 = 8.0;
/// fit 的缩放上限（与手动一致 800%：单点/小世界盘面也能铺满画布；地形仍是背景、不参与 fit）。
pub const FIT_MAX_ZOOM: f64 = 8.0;
/// fit 留白（复用 `graph::layout::FIT_PAD` 口径）。
pub const FIT_PAD: f64 = 24.0;
pub const DEFAULT_VIEWPORT_W: f64 = 960.0;
pub const DEFAULT_VIEWPORT_H: f64 = 560.0;

/// 同对多边并行弧线法向间距（world；34 保证两条 2 字标签并排不相撞）。
pub const PARALLEL_SPACING: f64 = 34.0;

pub const LABEL_FONT: f64 = 13.0;
pub const LABEL_HEIGHT: f64 = 16.0;
pub const LABEL_PAD_X: f64 = 8.0;
pub const LABEL_GAP: f64 = 4.0;
/// 单世界地点数超过该值：跳过候选搜索，只保留高优先级标签。
pub const LABEL_COLLISION_LIMIT: usize = 300;
pub const EDGE_LABEL_FONT: f64 = 12.0;
pub const EDGE_LABEL_HEIGHT: f64 = 16.0;
pub const EDGE_LABEL_PAD_X: f64 = 8.0;
/// 缩放低于该值不显示边标签。
pub const EDGE_LABEL_MIN_ZOOM: f64 = 0.5;
/// 边数不超过该值时常显边标签。
pub const EDGE_LABEL_ALWAYS_LIMIT: usize = 6;

pub const VIEW_STATE_VERSION: u32 = 1;

// 地形 KDE（见 §4.2 与设计稿 §3.3）
const TERRAIN_EXT: f64 = 1.9;
const TERRAIN_GRID: usize = 96;
const TERRAIN_GRID_LARGE: usize = 64;
const TERRAIN_SIGMA: f64 = 0.24;
const TERRAIN_LEVELS: [f64; 4] = [0.22, 0.40, 0.60, 0.80];
/// 地点数超过该值：网格从 96 降到 64（固定网格上限，控制 KDE 成本）。
const TERRAIN_GRID_LIMIT: usize = 100;
/// 地点数超过该值：放弃 KDE，降级为 seed 同形环（不阻塞交互）。
const TERRAIN_KDE_LIMIT: usize = 200;
const TERRAIN_RING_SCALES: [f64; 4] = [0.82, 0.64, 0.46, 0.30];
/// 地形包围盒最小半跨度（度）：单地点也有一片「地图」。
const TERRAIN_MIN_HALF_SPAN: f64 = 30.0;

// ---------------------------------------------------------------------------
// 章节元数据（`GET /chapters/projects/{id}` 只取 id/order/title，不含 content）
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ChapterMeta {
    pub id: String,
    pub order: i64,
    pub title: String,
}

/// 去重（按 id）并按 `(order, id)` 升序。
pub fn sort_chapters(chapters: &[ChapterMeta]) -> Vec<ChapterMeta> {
    let mut list: Vec<ChapterMeta> = chapters
        .iter()
        .filter(|chapter| !chapter.id.trim().is_empty())
        .cloned()
        .collect();
    list.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
    let mut seen = HashSet::new();
    list.retain(|chapter| seen.insert(chapter.id.clone()));
    list
}

/// 当前章 id 仅当在活跃章节列表中才生效。
pub fn active_chapter_id(current: Option<&str>, chapters: &[ChapterMeta]) -> Option<String> {
    let id = current?.trim();
    if id.is_empty() {
        return None;
    }
    chapters
        .iter()
        .any(|chapter| chapter.id == id)
        .then(|| id.to_string())
}

// ---------------------------------------------------------------------------
// 世界分组
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldTab {
    pub key: String,
    pub label: String,
    pub count: usize,
}

pub fn world_key(location: &Location) -> String {
    match location.world.as_deref().map(str::trim) {
        Some(world) if !world.is_empty() => world.to_string(),
        _ => WORLD_NONE.to_string(),
    }
}

pub fn world_label(key: &str) -> &str {
    if key == WORLD_NONE {
        WORLD_NONE_LABEL
    } else {
        key
    }
}

/// 世界 Tab：具名世界按 `(label.to_lowercase(), label)` 升序，`__none__` 固定最后。
pub fn world_tabs(locations: &[Location]) -> Vec<WorldTab> {
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut tabs: Vec<WorldTab> = Vec::new();
    for location in locations {
        let key = world_key(location);
        match index.get(&key).copied() {
            Some(at) => tabs[at].count += 1,
            None => {
                index.insert(key.clone(), tabs.len());
                tabs.push(WorldTab {
                    label: world_label(&key).to_string(),
                    key,
                    count: 1,
                });
            }
        }
    }
    tabs.sort_by(|a, b| {
        let ua = a.key == WORLD_NONE;
        let ub = b.key == WORLD_NONE;
        ua.cmp(&ub)
            .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
            .then_with(|| a.label.cmp(&b.label))
    });
    tabs
}

/// 默认 Tab：持久化的 world 仍在 tabs 中则用它，否则第一个 Tab。
pub fn default_tab(tabs: &[WorldTab], saved_world: Option<&str>) -> Option<String> {
    if let Some(saved) = saved_world {
        if tabs.iter().any(|tab| tab.key == saved) {
            return Some(saved.to_string());
        }
    }
    tabs.first().map(|tab| tab.key.clone())
}

// ---------------------------------------------------------------------------
// 章节引用（只按 id；旧数字章序不再兼容）
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum ChapterChip {
    Active { id: String, order: i64, title: String },
    Deleted { raw: String },
}

impl ChapterChip {
    pub fn label(&self) -> String {
        match self {
            ChapterChip::Active { order, title, .. } => {
                let title = title.trim();
                if title.is_empty() {
                    format!("第 {order} 章")
                } else {
                    format!("第 {order} 章 · {title}")
                }
            }
            ChapterChip::Deleted { .. } => "已删除章节".to_string(),
        }
    }
}

/// 地点「出场章节」chips：活跃章节按 `(order, id)` 升序；找不到/非字符串 → 「已删除章节」。
pub fn location_chapter_chips(location: &Location, chapters: &[ChapterMeta]) -> Vec<ChapterChip> {
    let by_id: HashMap<&str, &ChapterMeta> = chapters
        .iter()
        .filter(|chapter| !chapter.id.trim().is_empty())
        .map(|chapter| (chapter.id.as_str(), chapter))
        .collect();
    let mut active: Vec<ChapterChip> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut deleted: Vec<ChapterChip> = Vec::new();
    for raw in &location.chapters {
        match raw.as_str() {
            Some(id) => match by_id.get(id.trim()) {
                Some(chapter) => {
                    if seen.insert(chapter.id.clone()) {
                        active.push(ChapterChip::Active {
                            id: chapter.id.clone(),
                            order: chapter.order,
                            title: chapter.title.clone(),
                        });
                    }
                }
                None => deleted.push(ChapterChip::Deleted { raw: id.to_string() }),
            },
            None => deleted.push(ChapterChip::Deleted { raw: raw.to_string() }),
        }
    }
    active.sort_by(|a, b| match (a, b) {
        (
            ChapterChip::Active { order: oa, id: ia, .. },
            ChapterChip::Active { order: ob, id: ib, .. },
        ) => oa.cmp(ob).then_with(|| ia.cmp(ib)),
        _ => std::cmp::Ordering::Equal,
    });
    active.extend(deleted);
    active
}

fn location_has_chapter(location: &Location, chapter_id: &str) -> bool {
    location
        .chapters
        .iter()
        .any(|raw| raw.as_str().map(str::trim) == Some(chapter_id))
}

/// 跨全部世界：当前章命中的地点 id（按世界分组，id 升序）。当前章不在活跃章节 → 空。
pub fn current_matches_by_world(
    locations: &[Location],
    chapters: &[ChapterMeta],
    current: Option<&str>,
) -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    let Some(current) = active_chapter_id(current, chapters) else {
        return out;
    };
    let mut seen: HashSet<String> = HashSet::new();
    for location in locations {
        let id = location.id.trim();
        if id.is_empty() || !seen.insert(id.to_string()) {
            continue;
        }
        if location_has_chapter(location, &current) {
            out.entry(world_key(location)).or_default().push(id.to_string());
        }
    }
    for ids in out.values_mut() {
        ids.sort();
    }
    out
}

// ---------------------------------------------------------------------------
// 投影 / 坐标
// ---------------------------------------------------------------------------

/// 真等距线性投影：北（lat+）→ 右上，东（lng+）→ 右下。
pub fn project(lat: f64, lng: f64) -> (f64, f64) {
    ((lng + lat) * COS30, (lng - lat) * SIN30)
}

/// 地点坐标：两项都必须是有限数，否则视为无坐标。
pub fn coords(location: &Location) -> Option<(f64, f64)> {
    let lat = location.latitude?;
    let lng = location.longitude?;
    (lat.is_finite() && lng.is_finite()).then_some((lat, lng))
}

pub fn format_coord(lat: f64, lng: f64) -> String {
    let ns = if lat >= 0.0 { "北纬" } else { "南纬" };
    let ew = if lng >= 0.0 { "东经" } else { "西经" };
    format!("{ns} {:.1}° · {ew} {:.1}°", lat.abs(), lng.abs())
}

pub fn location_name(location: &Location) -> String {
    let trimmed = location.name.trim();
    if trimmed.is_empty() {
        "未命名".to_string()
    } else {
        trimmed.to_string()
    }
}

/// 合法 hex 颜色（`#rgb` / `#rrggbb`）；其余一律 `None`（回落默认 token）。
/// 只用于详情/列表 8px 色点，**不进画布**（避免 `url(...)` 注入与破坏色板纪律）。
pub fn valid_hex_color(raw: Option<&str>) -> Option<String> {
    let value = raw?.trim();
    let bytes = value.as_bytes();
    let ok = (bytes.len() == 4 || bytes.len() == 7)
        && bytes[0] == b'#'
        && bytes[1..].iter().all(|byte| byte.is_ascii_hexdigit());
    ok.then(|| value.to_string())
}

// ---------------------------------------------------------------------------
// 地图模型
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct MapPlace {
    pub id: String,
    /// 画布标签（`truncate_chars(full_name, 12)`）。
    pub name: String,
    pub full_name: String,
    pub world_key: String,
    /// 投影后的世界坐标。
    pub x: f64,
    pub y: f64,
    pub lat: f64,
    pub lng: f64,
    /// 屏幕定尺寸半对角线（px）：`8 + 0.65·min(度, 6)`（8–11.9px）。
    pub radius: f64,
    /// 当前世界画布边数（地点↔地点）。
    pub degree: usize,
    pub has_coords: bool,
    pub chapter_ids: Vec<String>,
    pub tags: Vec<String>,
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MapEdge {
    /// 复用 `lrel:...` 边 id。
    pub id: String,
    pub source: usize,
    pub target: usize,
    pub label: String,
    pub rel_type: String,
    pub directed: bool,
    pub description: Option<String>,
    pub chapter_text: Option<String>,
    pub parallel_index: usize,
    pub parallel_count: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerrainBox {
    /// 四角（NW / NE / SE / SW）投影后的世界坐标。
    pub corners: [(f64, f64); 4],
    pub min_x: f64,
    pub max_x: f64,
    pub min_y: f64,
    pub max_y: f64,
    pub seed: u64,
}

impl TerrainBox {
    pub fn center(&self) -> (f64, f64) {
        ((self.min_x + self.max_x) / 2.0, (self.min_y + self.max_y) / 2.0)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MapModel {
    pub world_key: String,
    /// 仅当前世界、有坐标的地点，按 id 升序。
    pub places: Vec<MapPlace>,
    /// 当前世界、无坐标的地点 id（按 id 升序）。
    pub unplaced: Vec<String>,
    /// 仅两端都在 places 的地点↔地点边，按 id 升序。
    pub edges: Vec<MapEdge>,
    /// places 为空 → None。
    pub terrain: Option<TerrainBox>,
    /// 地形等高线路径（每层一条 `d`；索引即层级）。
    pub terrain_layers: Vec<String>,
    /// `build_location_graph` 原样（含角色节点），供抽屉使用。
    pub full_nodes: Vec<GraphNode>,
    pub full_edges: Vec<GraphEdge>,
}

/// 屏幕定尺寸节点半对角线：8 → 11.9px。
pub fn place_radius(degree: usize) -> f64 {
    8.0 + 0.65 * (degree.min(6) as f64)
}

fn sort_and_dedup_locations(locations: &[Location]) -> Vec<&Location> {
    let mut list: Vec<(String, &Location)> = locations
        .iter()
        .filter_map(|location| {
            let id = location.id.trim();
            (!id.is_empty()).then(|| (id.to_string(), location))
        })
        .collect();
    list.sort_by(|a, b| a.0.cmp(&b.0));
    let mut seen = HashSet::new();
    list.retain(|(id, _)| seen.insert(id.clone()));
    list.into_iter().map(|(_, location)| location).collect()
}

fn chapter_ids_of(location: &Location) -> Vec<String> {
    let mut out: Vec<String> = location
        .chapters
        .iter()
        .filter_map(|raw| raw.as_str().map(str::trim))
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .collect();
    out.sort();
    out.dedup();
    out
}

/// 构建某个世界的地图模型（纯函数，确定性）。
pub fn build_map(locations: &[Location], characters: &[Character], world_key: &str) -> MapModel {
    let (full_nodes, full_edges) = build_location_graph(locations, characters);

    let mut places: Vec<MapPlace> = Vec::new();
    let mut unplaced: Vec<String> = Vec::new();
    for location in sort_and_dedup_locations(locations) {
        if world_key_of(location) != world_key {
            continue;
        }
        let id = location.id.trim().to_string();
        match coords(location) {
            Some((lat, lng)) => {
                let (x, y) = project(lat, lng);
                let full_name = location_name(location);
                places.push(MapPlace {
                    name: truncate_chars(&full_name, 12),
                    full_name,
                    world_key: world_key_of(location),
                    x,
                    y,
                    lat,
                    lng,
                    id,
                    radius: place_radius(0),
                    degree: 0,
                    has_coords: true,
                    chapter_ids: chapter_ids_of(location),
                    tags: location
                        .tags
                        .iter()
                        .map(|tag| tag.trim().to_string())
                        .filter(|tag| !tag.is_empty())
                        .collect(),
                    description: location
                        .description
                        .as_deref()
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .map(str::to_string),
                });
            }
            None => unplaced.push(id),
        }
    }
    places.sort_by(|a, b| a.id.cmp(&b.id));
    unplaced.sort();

    let place_index: HashMap<&str, usize> = places
        .iter()
        .enumerate()
        .map(|(index, place)| (place.id.as_str(), index))
        .collect();

    let mut edges: Vec<MapEdge> = Vec::new();
    for edge in &full_edges {
        if edge.kind != EdgeKind::LocationRelation {
            continue;
        }
        let (Some(source), Some(target)) = (full_nodes.get(edge.source), full_nodes.get(edge.target))
        else {
            continue;
        };
        if source.key.kind != NodeKind::Location || target.key.kind != NodeKind::Location {
            continue;
        }
        let (Some(&si), Some(&ti)) = (
            place_index.get(source.key.id.as_str()),
            place_index.get(target.key.id.as_str()),
        ) else {
            continue;
        };
        edges.push(MapEdge {
            id: edge.id.clone(),
            source: si,
            target: ti,
            label: edge.label.clone(),
            rel_type: edge.rel_type.clone(),
            directed: edge.directed,
            description: edge.description.clone(),
            chapter_text: edge.chapter_text(),
            parallel_index: 0,
            parallel_count: 0,
        });
    }
    edges.sort_by(|a, b| a.id.cmp(&b.id));

    // 同对多边并行弧线编号：边已按 id 升序，组内顺序即 id 升序。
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

    let mut degrees = vec![0usize; places.len()];
    for edge in &edges {
        if let Some(slot) = degrees.get_mut(edge.source) {
            *slot += 1;
        }
        if let Some(slot) = degrees.get_mut(edge.target) {
            *slot += 1;
        }
    }
    for (index, place) in places.iter_mut().enumerate() {
        place.degree = degrees[index];
        place.radius = place_radius(place.degree);
    }

    let (terrain, terrain_layers) = if places.is_empty() {
        (None, Vec::new())
    } else {
        let (box_, layers) = build_terrain(&places, world_key);
        (Some(box_), layers)
    };

    MapModel {
        world_key: world_key.to_string(),
        places,
        unplaced,
        edges,
        terrain,
        terrain_layers,
        full_nodes,
        full_edges,
    }
}

fn world_key_of(location: &Location) -> String {
    world_key(location)
}

// ---------------------------------------------------------------------------
// 地形：包围盒 + KDE 密度等高线（确定性；>100 降网格，>200 降同形环）
// ---------------------------------------------------------------------------

fn djb2(text: &str) -> u64 {
    let mut hash: i32 = 5381;
    for unit in text.encode_utf16() {
        hash = hash.wrapping_mul(33).wrapping_add(unit as i32);
    }
    (hash as u32) as u64
}

struct TerrainFrame {
    center_lat: f64,
    center_lng: f64,
    half_lat: f64,
    half_lng: f64,
}

impl TerrainFrame {
    fn from_places(places: &[MapPlace]) -> Self {
        let mut min_lat = f64::INFINITY;
        let mut max_lat = f64::NEG_INFINITY;
        let mut min_lng = f64::INFINITY;
        let mut max_lng = f64::NEG_INFINITY;
        for place in places {
            min_lat = min_lat.min(place.lat);
            max_lat = max_lat.max(place.lat);
            min_lng = min_lng.min(place.lng);
            max_lng = max_lng.max(place.lng);
        }
        let center_lat = (min_lat + max_lat) / 2.0;
        let center_lng = (min_lng + max_lng) / 2.0;
        let half_lat = ((max_lat - min_lat) / 2.0 * 1.35 + 10.0).max(TERRAIN_MIN_HALF_SPAN);
        let half_lng = ((max_lng - min_lng) / 2.0 * 1.35 + 10.0).max(TERRAIN_MIN_HALF_SPAN);
        Self {
            center_lat,
            center_lng,
            half_lat,
            half_lng,
        }
    }

    fn corners_lat_lng(&self) -> [(f64, f64); 4] {
        [
            (self.center_lat + self.half_lat, self.center_lng - self.half_lng), // NW
            (self.center_lat + self.half_lat, self.center_lng + self.half_lng), // NE
            (self.center_lat - self.half_lat, self.center_lng + self.half_lng), // SE
            (self.center_lat - self.half_lat, self.center_lng - self.half_lng), // SW
        ]
    }

    fn box_for(&self, world_key: &str) -> TerrainBox {
        let corners = self.corners_lat_lng().map(|(lat, lng)| project(lat, lng));
        let min_x = corners.iter().map(|c| c.0).fold(f64::INFINITY, f64::min);
        let max_x = corners.iter().map(|c| c.0).fold(f64::NEG_INFINITY, f64::max);
        let min_y = corners.iter().map(|c| c.1).fold(f64::INFINITY, f64::min);
        let max_y = corners.iter().map(|c| c.1).fold(f64::NEG_INFINITY, f64::max);
        TerrainBox {
            corners,
            min_x,
            max_x,
            min_y,
            max_y,
            seed: djb2(world_key),
        }
    }
}

fn build_terrain(places: &[MapPlace], world_key: &str) -> (TerrainBox, Vec<String>) {
    let frame = TerrainFrame::from_places(places);
    let box_ = frame.box_for(world_key);
    let layers = if places.len() > TERRAIN_KDE_LIMIT {
        ring_layers(&box_)
    } else {
        kde_layers(places, &frame)
    };
    (box_, layers)
}

/// 降级：以包围盒中心内缩的同形环（确定性，只用 corners）。
fn ring_layers(box_: &TerrainBox) -> Vec<String> {
    let (cx, cy) = box_.center();
    TERRAIN_RING_SCALES
        .iter()
        .map(|scale| {
            let pts: Vec<(f64, f64)> = box_
                .corners
                .iter()
                .map(|(x, y)| (cx + (x - cx) * scale, cy + (y - cy) * scale))
                .collect();
            let mut d = format!("M{:.1} {:.1}", pts[0].0, pts[0].1);
            for (x, y) in pts.iter().skip(1) {
                d.push_str(&format!("L{:.1} {:.1}", x, y));
            }
            d.push('Z');
            d
        })
        .collect()
}

fn kde_layers(places: &[MapPlace], frame: &TerrainFrame) -> Vec<String> {
    let grid = if places.len() > TERRAIN_GRID_LIMIT {
        TERRAIN_GRID_LARGE
    } else {
        TERRAIN_GRID
    };
    let stride = grid + 1;
    let inv = 2.0 * TERRAIN_SIGMA * TERRAIN_SIGMA;
    let points: Vec<(f64, f64)> = places
        .iter()
        .map(|place| {
            (
                (place.lng - frame.center_lng) / frame.half_lng,
                (place.lat - frame.center_lat) / frame.half_lat,
            )
        })
        .collect();
    let mut vals = vec![0.0f64; stride * stride];
    let mut max = 0.0f64;
    for gy in 0..=grid {
        let v = -TERRAIN_EXT + 2.0 * TERRAIN_EXT * gy as f64 / grid as f64;
        for gx in 0..=grid {
            let u = -TERRAIN_EXT + 2.0 * TERRAIN_EXT * gx as f64 / grid as f64;
            let mut sum = 0.0;
            for &(pu, pv) in &points {
                let dx = u - pu;
                let dy = v - pv;
                sum += (-(dx * dx + dy * dy) / inv).exp();
            }
            vals[gy * stride + gx] = sum;
            if sum > max {
                max = sum;
            }
        }
    }
    if max <= 0.0 {
        return Vec::new();
    }
    let cell = 2.0 * TERRAIN_EXT / grid as f64;
    let to_world = |point: (f64, f64)| -> (f64, f64) {
        let u = -TERRAIN_EXT + point.0 * cell;
        let v = -TERRAIN_EXT + point.1 * cell;
        project(
            frame.center_lat + v * frame.half_lat,
            frame.center_lng + u * frame.half_lng,
        )
    };
    let mut layers = Vec::new();
    for level in TERRAIN_LEVELS {
        let loops = marching_squares(&vals, grid, max * level);
        let mut d = String::new();
        for line in loops {
            if line.len() < 4 {
                continue;
            }
            let pts: Vec<(f64, f64)> = line.iter().map(|point| to_world(*point)).collect();
            let n = pts.len();
            let mid = |i: usize| {
                let a = pts[i];
                let b = pts[(i + 1) % n];
                ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)
            };
            let m0 = mid(0);
            d.push_str(&format!("M{:.1} {:.1}", m0.0, m0.1));
            for (i, point) in pts.iter().enumerate().skip(1) {
                let m = mid(i);
                d.push_str(&format!(
                    "Q{:.1} {:.1} {:.1} {:.1}",
                    point.0, point.1, m.0, m.1
                ));
            }
            let m_end = mid(0);
            d.push_str(&format!(
                "Q{:.1} {:.1} {:.1} {:.1}Z",
                pts[0].0, pts[0].1, m_end.0, m_end.1
            ));
        }
        if !d.is_empty() {
            layers.push(d);
        }
    }
    layers
}

fn marching_squares(vals: &[f64], grid: usize, level: f64) -> Vec<Vec<(f64, f64)>> {
    let stride = grid + 1;
    let mut segs: Vec<[(f64, f64); 2]> = Vec::new();
    let t = |v1: f64, v2: f64| (level - v1) / (v2 - v1);
    for y in 0..grid {
        for x in 0..grid {
            let a = vals[y * stride + x];
            let b = vals[y * stride + x + 1];
            let c = vals[(y + 1) * stride + x + 1];
            let d = vals[(y + 1) * stride + x];
            let code = (if a > level { 8 } else { 0 })
                | (if b > level { 4 } else { 0 })
                | (if c > level { 2 } else { 0 })
                | (if d > level { 1 } else { 0 });
            if code == 0 || code == 15 {
                continue;
            }
            let top = (x as f64 + t(a, b), y as f64);
            let right = (x as f64 + 1.0, y as f64 + t(b, c));
            let bottom = (x as f64 + t(d, c), y as f64 + 1.0);
            let left = (x as f64, y as f64 + t(a, d));
            match code {
                1 | 14 => segs.push([left, bottom]),
                2 | 13 => segs.push([bottom, right]),
                3 | 12 => segs.push([left, right]),
                4 | 11 => segs.push([top, right]),
                6 | 9 => segs.push([top, bottom]),
                7 | 8 => segs.push([left, top]),
                5 => {
                    segs.push([left, top]);
                    segs.push([bottom, right]);
                }
                10 => {
                    segs.push([top, right]);
                    segs.push([left, bottom]);
                }
                _ => {}
            }
        }
    }

    let key = |p: (f64, f64)| -> (i64, i64) {
        ((p.0 * 1000.0).round() as i64, (p.1 * 1000.0).round() as i64)
    };
    let mut links: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (index, seg) in segs.iter().enumerate() {
        for point in seg {
            links.entry(key(*point)).or_default().push(index);
        }
    }
    let mut used = vec![false; segs.len()];
    let next_at = |k: (i64, i64), used: &[bool]| -> Option<usize> {
        links
            .get(&k)
            .and_then(|list| list.iter().copied().find(|&index| !used[index]))
    };
    let mut loops: Vec<Vec<(f64, f64)>> = Vec::new();
    for start in 0..segs.len() {
        if used[start] {
            continue;
        }
        used[start] = true;
        let mut line: Vec<(f64, f64)> = vec![segs[start][0], segs[start][1]];
        let mut current = segs[start][1];
        loop {
            let k = key(current);
            let Some(next) = next_at(k, &used) else {
                break;
            };
            used[next] = true;
            let seg = segs[next];
            current = if key(seg[0]) == k { seg[1] } else { seg[0] };
            line.push(current);
        }
        let mut head = line[0];
        let mut prefix: Vec<(f64, f64)> = Vec::new();
        loop {
            let k = key(head);
            let Some(prev) = next_at(k, &used) else {
                break;
            };
            used[prev] = true;
            let seg = segs[prev];
            head = if key(seg[1]) == k { seg[0] } else { seg[1] };
            prefix.push(head);
        }
        if !prefix.is_empty() {
            prefix.reverse();
            prefix.extend(line);
            line = prefix;
        }
        if line.len() >= 2 && key(line[0]) == key(line[line.len() - 1]) {
            line.pop();
        }
        if line.len() >= 4 {
            loops.push(line);
        }
    }
    loops
}

// ---------------------------------------------------------------------------
// fit / 缩放 / 平移
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapFit {
    pub zoom: f64,
    pub pan_x: f64,
    pub pan_y: f64,
}

pub fn clamp_map_zoom(zoom: f64) -> f64 {
    if !zoom.is_finite() {
        return 1.0;
    }
    zoom.clamp(MAP_MIN_ZOOM, MAP_MAX_ZOOM)
}

type Bbox = (f64, f64, f64, f64);

fn centers_bbox(model: &MapModel) -> Option<Bbox> {
    if model.places.is_empty() {
        return None;
    }
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for place in &model.places {
        min_x = min_x.min(place.x);
        max_x = max_x.max(place.x);
        min_y = min_y.min(place.y);
        max_y = max_y.max(place.y);
    }
    Some((min_x, max_x, min_y, max_y))
}

fn union_bbox(a: Bbox, b: Bbox) -> Bbox {
    (a.0.min(b.0), a.1.max(b.1), a.2.min(b.2), a.3.max(b.3))
}

fn zoom_for_bbox(bbox: Bbox, w: f64, h: f64) -> f64 {
    let bw = (bbox.1 - bbox.0).max(0.001);
    let bh = (bbox.3 - bbox.2).max(0.001);
    ((w - 2.0 * FIT_PAD) / bw)
        .min((h - 2.0 * FIT_PAD) / bh)
        .clamp(MAP_MIN_ZOOM, FIT_MAX_ZOOM)
}

/// 节点 + 标签包围盒（世界坐标）：按 `zoom` 下的屏幕布局（`layout_labels`）计算，
/// 每个地点取「标记框（半径 + 3px）∪ 标签框」，再换算回世界坐标。
/// 标签是屏幕定尺寸（13px），高缩放下比节点本身宽得多，必须计入 fit 才不会在画布边缘被裁切。
fn places_bbox(model: &MapModel, zoom: f64, current: &HashSet<String>) -> Option<Bbox> {
    if model.places.is_empty() {
        return None;
    }
    let z = if zoom.is_finite() && zoom > 0.0 { zoom } else { 1.0 };
    // 与画布运行时一致的标签上下文：本章地点在低缩放（tier 0/1）也参与避让与优先级，
    // 否则 fit 漏算这些标签，运行时一旦挤出画布（QA Q12 768px）。
    let labels = layout_labels(
        &model.places,
        z,
        None,
        None,
        &HashSet::new(),
        &HashSet::new(),
        current,
    );
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for place in &model.places {
        let sx = place.x * z;
        let sy = place.y * z;
        let r = place.radius + 3.0;
        let (mut x0, mut x1, mut y0, mut y1) = (sx - r, sx + r, sy - r, sy + r);
        if let Some(label) = labels.get(&place.id) {
            x0 = x0.min(label.x);
            x1 = x1.max(label.x + label.w);
            y0 = y0.min(label.y);
            y1 = y1.max(label.y + label.h);
        }
        min_x = min_x.min(x0 / z);
        max_x = max_x.max(x1 / z);
        min_y = min_y.min(y0 / z);
        max_y = max_y.max(y1 / z);
    }
    Some((min_x, max_x, min_y, max_y))
}

/// fit：包围盒**只按 places（节点 + 标签）包围盒**（总控 seq 308 裁决：地形是背景，允许被视口
/// 裁切，不参与 fit；总控 seq 313 裁决：缩放上限 800%，小世界盘面也能铺满画布）。
/// PAD = 24；`zoom = clamp(min((W−2·PAD)/bw, (H−2·PAD)/bh), 0.25, 8.0)`；`pan = 视口中心 − zoom·中心`。
/// 标签是屏幕定尺寸，其世界范围随 zoom 变化，故做单调扩张的不动点迭代（取并集，zoom 只降不升），
/// 收敛后标签与节点都在留白内。`current` 是当前章命中地点集合（与 `layout_labels` 运行时一致）。
pub fn fit_map(model: &MapModel, width: f64, height: f64, current: &HashSet<String>) -> MapFit {
    let (w, h) = if width > 0.0 && height > 0.0 {
        (width, height)
    } else {
        (DEFAULT_VIEWPORT_W, DEFAULT_VIEWPORT_H)
    };
    let Some(centers) = centers_bbox(model) else {
        return MapFit {
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
        };
    };
    let mut bbox = centers;
    let mut zoom = zoom_for_bbox(bbox, w, h);
    for _ in 0..32 {
        let Some(ext) = places_bbox(model, zoom, current) else {
            break;
        };
        let next = union_bbox(bbox, ext);
        let next_zoom = zoom_for_bbox(next, w, h);
        let settled = (next_zoom - zoom).abs() < 1e-9 && next == bbox;
        bbox = next;
        zoom = next_zoom;
        if settled {
            break;
        }
    }
    let cx = (bbox.0 + bbox.1) / 2.0;
    let cy = (bbox.2 + bbox.3) / 2.0;
    MapFit {
        zoom,
        pan_x: w / 2.0 - zoom * cx,
        pan_y: h / 2.0 - zoom * cy,
    }
}

/// 以锚点（屏幕坐标）缩放：`k = next/zoom; pan = anchor − (anchor − pan)·k`。
pub fn zoom_at(
    zoom: f64,
    pan_x: f64,
    pan_y: f64,
    anchor_x: f64,
    anchor_y: f64,
    next_zoom: f64,
) -> (f64, f64, f64) {
    let next = clamp_map_zoom(next_zoom);
    if !zoom.is_finite() || zoom <= 0.0 {
        return (next, pan_x, pan_y);
    }
    let k = next / zoom;
    (
        next,
        anchor_x - (anchor_x - pan_x) * k,
        anchor_y - (anchor_y - pan_y) * k,
    )
}

pub fn zoom_by_factor(
    zoom: f64,
    pan_x: f64,
    pan_y: f64,
    anchor_x: f64,
    anchor_y: f64,
    factor: f64,
) -> (f64, f64, f64) {
    zoom_at(zoom, pan_x, pan_y, anchor_x, anchor_y, zoom * factor)
}

/// 按钮缩放：以视口中心为锚。
pub fn zoom_button(
    zoom: f64,
    pan_x: f64,
    pan_y: f64,
    width: f64,
    height: f64,
    factor: f64,
) -> (f64, f64, f64) {
    zoom_at(zoom, pan_x, pan_y, width / 2.0, height / 2.0, zoom * factor)
}

/// 屏幕坐标 → 世界坐标。
pub fn screen_to_world(screen_x: f64, screen_y: f64, pan_x: f64, pan_y: f64, zoom: f64) -> (f64, f64) {
    let z = if zoom.abs() < 0.0001 { 0.0001 } else { zoom };
    ((screen_x - pan_x) / z, (screen_y - pan_y) / z)
}

// ---------------------------------------------------------------------------
// 边几何（屏幕定尺寸节点半径裁剪；同对多弧线间距 34）
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct MapEdgeGeom {
    pub start: (f64, f64),
    pub end: (f64, f64),
    /// 二次贝塞尔控制点（同对多边时存在）。
    pub curve: Option<(f64, f64)>,
    /// 边标签锚点：直线中点 / 弧线顶点。
    pub label: (f64, f64),
}

impl MapEdgeGeom {
    pub fn path_d(&self) -> String {
        match self.curve {
            Some((cx, cy)) => format!(
                "M{:.2} {:.2} Q{:.2} {:.2} {:.2} {:.2}",
                self.start.0, self.start.1, cx, cy, self.end.0, self.end.1
            ),
            None => format!(
                "M{:.2} {:.2} L{:.2} {:.2}",
                self.start.0, self.start.1, self.end.0, self.end.1
            ),
        }
    }
}

pub fn map_edge_geometry(edge: &MapEdge, places: &[MapPlace], zoom: f64) -> Option<MapEdgeGeom> {
    let source = places.get(edge.source)?;
    let target = places.get(edge.target)?;
    let (sx, sy) = (source.x, source.y);
    let (tx, ty) = (target.x, target.y);
    let dx = tx - sx;
    let dy = ty - sy;
    let dist = (dx * dx + dy * dy).sqrt();
    let (ux, uy) = if dist > 0.001 {
        (dx / dist, dy / dist)
    } else {
        (1.0, 0.0)
    };
    let z = if zoom.abs() < 0.0001 { 0.0001 } else { zoom };
    let start_clip = (source.radius + 4.0) / z;
    let end_clip = (target.radius + if edge.directed { 11.0 } else { 4.0 }) / z;
    let start = (sx + ux * start_clip, sy + uy * start_clip);
    let end = (tx - ux * end_clip, ty - uy * end_clip);
    let mid = ((start.0 + end.0) / 2.0, (start.1 + end.1) / 2.0);
    if edge.parallel_count > 1 {
        let count = edge.parallel_count as f64;
        let order = edge.parallel_index as f64;
        let offset = (order - (count - 1.0) / 2.0) * PARALLEL_SPACING;
        // 法向按无序节点对（低索引 → 高索引）统一，避免反向存储的同对边叠在一起。
        let (nx, ny) = if edge.source <= edge.target {
            (-uy, ux)
        } else {
            (uy, -ux)
        };
        let control = (mid.0 + nx * offset * 2.0, mid.1 + ny * offset * 2.0);
        let label = (mid.0 + nx * offset, mid.1 + ny * offset);
        Some(MapEdgeGeom {
            start,
            end,
            curve: Some(control),
            label,
        })
    } else {
        Some(MapEdgeGeom {
            start,
            end,
            curve: None,
            label: mid,
        })
    }
}

/// 地点关系读法：`甲 → 乙`（无向 `—`）。
pub fn map_edge_reading(edge: &MapEdge, places: &[MapPlace]) -> String {
    let source = places.get(edge.source).map(|p| p.full_name.as_str()).unwrap_or("?");
    let target = places.get(edge.target).map(|p| p.full_name.as_str()).unwrap_or("?");
    let arrow = if edge.directed { "→" } else { "—" };
    format!("{source} {arrow} {target}")
}

// ---------------------------------------------------------------------------
// 标签避让（屏幕空间贪心；与 pan 无关）
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LabelPlacement {
    /// 标签框左上角（屏幕坐标，pan = 0）。
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// 候选方位：0 右 / 1 左 / 2 上 / 3 下 / 4 右上 / 5 左上 / 6 右下 / 7 左下。
    pub side: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeLabelPlacement {
    pub edge_index: usize,
    /// 标签锚点（世界坐标；渲染时 `translate(anchor) scale(1/zoom)`）。
    pub anchor_x: f64,
    pub anchor_y: f64,
    /// 相对锚点的基线 y（屏幕 px）。
    pub dy: f64,
    /// 屏幕框（pan = 0），供避让与测试。
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Clone, Copy, Debug)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

fn intersects(a: Rect, b: Rect, gap: f64) -> bool {
    !(a.x + a.w + gap <= b.x
        || b.x + b.w + gap <= a.x
        || a.y + a.h + gap <= b.y
        || b.y + b.h + gap <= a.y)
}

pub fn label_text_width(text: &str, font: f64) -> f64 {
    font * text.chars().count() as f64 + LABEL_PAD_X
}

fn marker_boxes(places: &[MapPlace], zoom: f64) -> Vec<Rect> {
    places
        .iter()
        .map(|place| {
            let sx = place.x * zoom;
            let sy = place.y * zoom;
            let r = place.radius;
            Rect {
                x: sx - r - 3.0,
                y: sy - r - 3.0,
                w: 2.0 * r + 6.0,
                h: 2.0 * r + 6.0,
            }
        })
        .collect()
}

fn candidate_rects(sx: f64, sy: f64, sr: f64, w: f64, h: f64) -> [Rect; 8] {
    [
        Rect { x: sx + sr + 6.0, y: sy - 8.0, w, h },
        Rect { x: sx - sr - 6.0 - w, y: sy - 8.0, w, h },
        Rect { x: sx - w / 2.0, y: sy - sr - 8.0 - h, w, h },
        Rect { x: sx - w / 2.0, y: sy + sr + 8.0, w, h },
        Rect { x: sx + sr * 0.75 + 4.0, y: sy - sr * 0.75 - h - 2.0, w, h },
        Rect { x: sx - sr * 0.75 - 4.0 - w, y: sy - sr * 0.75 - h - 2.0, w, h },
        Rect { x: sx + sr * 0.75 + 4.0, y: sy + sr * 0.75 + 2.0, w, h },
        Rect { x: sx - sr * 0.75 - 4.0 - w, y: sy + sr * 0.75 + 2.0, w, h },
    ]
}

fn label_priority(
    place: &MapPlace,
    selected: Option<&str>,
    hovered: Option<&str>,
    matched: &HashSet<String>,
    neighbors: &HashSet<String>,
    current: &HashSet<String>,
) -> u8 {
    if selected == Some(place.id.as_str()) {
        0
    } else if hovered == Some(place.id.as_str()) {
        1
    } else if matched.contains(&place.id) {
        2
    } else if neighbors.contains(&place.id) {
        3
    } else if current.contains(&place.id) {
        4
    } else if place.degree == 0 {
        6
    } else {
        5
    }
}

/// 节点标签布局（确定性贪心）：
/// - 层级：`zoom < 0.5` 仅 选中/悬停/搜索命中/邻接/本章；`< 0.8` 加 度 ≥ 2；否则全部；
/// - 优先级：选中 > 悬停 > 搜索命中 > 邻接 > 本章 > 其余（度降序、名称小写、id）；孤立点最后；
/// - 与其它标记框（间隔 0）及已放标签框（间隔 4）不相交；选中/悬停强制显示（候选 0）；
/// - `places > 300`：跳过候选搜索，只保留 选中/悬停/搜索命中/邻接/本章/度 ≥ 3。
#[allow(clippy::too_many_arguments)]
pub fn layout_labels(
    places: &[MapPlace],
    zoom: f64,
    selected: Option<&str>,
    hovered: Option<&str>,
    matched: &HashSet<String>,
    neighbors: &HashSet<String>,
    current: &HashSet<String>,
) -> HashMap<String, LabelPlacement> {
    let z = if zoom.is_finite() && zoom > 0.0 { zoom } else { 1.0 };
    let markers = marker_boxes(places, z);
    let tier = if z < 0.5 {
        0
    } else if z < 0.8 {
        1
    } else {
        2
    };
    let large = places.len() > LABEL_COLLISION_LIMIT;
    let mut order: Vec<usize> = (0..places.len()).collect();
    order.sort_by(|&ia, &ib| {
        let a = &places[ia];
        let b = &places[ib];
        label_priority(a, selected, hovered, matched, neighbors, current)
            .cmp(&label_priority(b, selected, hovered, matched, neighbors, current))
            .then_with(|| b.degree.cmp(&a.degree))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut placed: Vec<Rect> = Vec::new();
    let mut out: HashMap<String, LabelPlacement> = HashMap::new();
    for index in order {
        let place = &places[index];
        let id = place.id.as_str();
        let forced = selected == Some(id) || hovered == Some(id);
        let in_chapter = current.contains(id);
        let is_matched = matched.contains(id);
        let is_neighbor = neighbors.contains(id);
        if large {
            if !(forced || is_matched || is_neighbor || in_chapter || place.degree >= 3) {
                continue;
            }
            let sx = place.x * z;
            let sy = place.y * z;
            let w = label_text_width(&place.name, LABEL_FONT);
            let rect = candidate_rects(sx, sy, place.radius, w, LABEL_HEIGHT)[0];
            placed.push(rect);
            out.insert(
                place.id.clone(),
                LabelPlacement {
                    x: rect.x,
                    y: rect.y,
                    w: rect.w,
                    h: rect.h,
                    side: 0,
                },
            );
            continue;
        }
        let eligible = forced || is_matched || is_neighbor || in_chapter || match tier {
            0 => false,
            1 => place.degree >= 2,
            _ => true,
        };
        if !eligible {
            continue;
        }
        let sx = place.x * z;
        let sy = place.y * z;
        let w = label_text_width(&place.name, LABEL_FONT);
        let cands = candidate_rects(sx, sy, place.radius, w, LABEL_HEIGHT);
        let mut chosen: Option<(u8, Rect)> = None;
        for (side, rect) in cands.iter().enumerate() {
            if markers
                .iter()
                .enumerate()
                .any(|(other, marker)| other != index && intersects(*rect, *marker, 0.0))
            {
                continue;
            }
            if placed.iter().any(|taken| intersects(*rect, *taken, LABEL_GAP)) {
                continue;
            }
            chosen = Some((side as u8, *rect));
            break;
        }
        if chosen.is_none() && forced {
            chosen = Some((0, cands[0]));
        }
        if let Some((side, rect)) = chosen {
            placed.push(rect);
            out.insert(
                place.id.clone(),
                LabelPlacement {
                    x: rect.x,
                    y: rect.y,
                    w: rect.w,
                    h: rect.h,
                    side,
                },
            );
        }
    }
    out
}

/// 边标签布局：`zoom < 0.5` 不显示；边数 ≤ 6 常显，否则仅 选中/悬停节点的邻接边；
/// 参与同一避让（与已放标签间隔 1px、与标记框间隔 1px），放不下就隐藏。
pub fn layout_edge_labels(
    places: &[MapPlace],
    edges: &[MapEdge],
    zoom: f64,
    selected: Option<&str>,
    hovered: Option<&str>,
    node_labels: &HashMap<String, LabelPlacement>,
) -> Vec<EdgeLabelPlacement> {
    if !zoom.is_finite() || zoom < EDGE_LABEL_MIN_ZOOM {
        return Vec::new();
    }
    let always = edges.len() <= EDGE_LABEL_ALWAYS_LIMIT;
    let focus = selected.or(hovered);
    let markers = marker_boxes(places, zoom);
    let mut placed: Vec<Rect> = node_labels
        .values()
        .map(|label| Rect {
            x: label.x,
            y: label.y,
            w: label.w,
            h: label.h,
        })
        .collect();
    let mut out = Vec::new();
    for (index, edge) in edges.iter().enumerate() {
        let incident = focus
            .map(|focus| {
                places.get(edge.source).map(|p| p.id == focus).unwrap_or(false)
                    || places.get(edge.target).map(|p| p.id == focus).unwrap_or(false)
            })
            .unwrap_or(false);
        if !always && !incident {
            continue;
        }
        let Some(geom) = map_edge_geometry(edge, places, zoom) else {
            continue;
        };
        let lx = geom.label.0 * zoom;
        let ly = geom.label.1 * zoom;
        let w = label_text_width(&edge.label, EDGE_LABEL_FONT);
        let h = EDGE_LABEL_HEIGHT;
        let cands = [
            (-5.0, Rect { x: lx - w / 2.0 - 2.0, y: ly - 20.0, w: w + 4.0, h }),
            (16.0, Rect { x: lx - w / 2.0 - 2.0, y: ly + 3.0, w: w + 4.0, h }),
        ];
        let mut chosen: Option<(f64, Rect)> = None;
        for (dy, rect) in cands {
            if placed.iter().any(|taken| intersects(rect, *taken, 1.0)) {
                continue;
            }
            if markers.iter().any(|marker| intersects(rect, *marker, 1.0)) {
                continue;
            }
            chosen = Some((dy, rect));
            break;
        }
        let Some((dy, rect)) = chosen else { continue };
        placed.push(rect);
        out.push(EdgeLabelPlacement {
            edge_index: index,
            anchor_x: geom.label.0,
            anchor_y: geom.label.1,
            dy,
            x: rect.x,
            y: rect.y,
            w,
            h,
        });
    }
    out
}

// ---------------------------------------------------------------------------
// 搜索
// ---------------------------------------------------------------------------

fn location_matches(location: &Location, query_lower: &str) -> bool {
    if location.name.to_lowercase().contains(query_lower) {
        return true;
    }
    location
        .tags
        .iter()
        .any(|tag| tag.to_lowercase().contains(query_lower))
}

/// 搜索地点（跨全部世界）：名称或标签不区分大小写子串；按 `(名称小写, id)` 升序；截断 `limit`。
pub fn search_locations<'a>(locations: &'a [Location], query: &str, limit: usize) -> Vec<&'a Location> {
    let query_lower = query.trim().to_lowercase();
    if query_lower.is_empty() || limit == 0 {
        return Vec::new();
    }
    let mut seen: HashSet<&str> = HashSet::new();
    let mut hits: Vec<&Location> = locations
        .iter()
        .filter(|location| !location.id.trim().is_empty())
        .filter(|location| seen.insert(location.id.as_str()))
        .filter(|location| location_matches(location, &query_lower))
        .collect();
    hits.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    hits.truncate(limit);
    hits
}

// ---------------------------------------------------------------------------
// 详情侧栏：关系行拆分（角色 / 地点）
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawerRelations {
    pub characters: Vec<RelationRow>,
    pub locations: Vec<RelationRow>,
}

/// 抽屉关系行：复用 `node_relation_rows`，按对端类型拆成「关联角色」与「地点关系」。
pub fn drawer_relations(
    location_id: &str,
    full_nodes: &[GraphNode],
    full_edges: &[GraphEdge],
) -> DrawerRelations {
    let rows = node_relation_rows(&NodeKey::location(location_id), full_nodes, full_edges);
    let mut characters = Vec::new();
    let mut locations = Vec::new();
    for row in rows {
        if row.other_key.kind == NodeKind::Character {
            characters.push(row);
        } else {
            locations.push(row);
        }
    }
    DrawerRelations {
        characters,
        locations,
    }
}

// ---------------------------------------------------------------------------
// 视图状态持久化（localStorage：`nm:web-rs:map:{project_id}`）
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MapViewState {
    pub v: u32,
    pub world: String,
    pub zoom: f64,
    pub pan_x: f64,
    pub pan_y: f64,
    pub user_moved: bool,
}

impl MapViewState {
    pub fn new(world: &str, zoom: f64, pan_x: f64, pan_y: f64, user_moved: bool) -> Self {
        Self {
            v: VIEW_STATE_VERSION,
            world: world.to_string(),
            zoom,
            pan_x,
            pan_y,
            user_moved,
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

pub fn storage_key(project_id: &str) -> String {
    format!("nm:web-rs:map:{project_id}")
}

/// 解析并校验持久化状态：`v != 1`、解析失败、zoom/pan 非有限或越界 → `None`。
pub fn parse_view_state(raw: &str) -> Option<MapViewState> {
    let state: MapViewState = serde_json::from_str(raw).ok()?;
    if state.v != VIEW_STATE_VERSION {
        return None;
    }
    if !state.zoom.is_finite()
        || state.zoom < MAP_MIN_ZOOM
        || state.zoom > MAP_MAX_ZOOM
        || !state.pan_x.is_finite()
        || !state.pan_y.is_finite()
    {
        return None;
    }
    Some(state)
}

#[derive(Clone, Debug, PartialEq)]
pub struct RestoredView {
    pub world: String,
    /// `Some((zoom, pan_x, pan_y))` → 采用持久化视图；`None` → fit。
    pub view: Option<(f64, f64, f64)>,
    pub user_moved: bool,
}

/// 恢复规则：world 不在 tabs → 默认 Tab + fit；`userMoved == false` → fit；
/// 否则采用持久化的 zoom/pan 并置 `user_moved = true`。
pub fn restore_view(saved: Option<&MapViewState>, tabs: &[WorldTab]) -> RestoredView {
    let fallback = |world: String| RestoredView {
        world,
        view: None,
        user_moved: false,
    };
    let Some(saved) = saved else {
        return fallback(default_tab(tabs, None).unwrap_or_default());
    };
    if !tabs.iter().any(|tab| tab.key == saved.world) {
        return fallback(default_tab(tabs, None).unwrap_or_default());
    }
    if saved.user_moved {
        RestoredView {
            world: saved.world.clone(),
            view: Some((saved.zoom, saved.pan_x, saved.pan_y)),
            user_moved: true,
        }
    } else {
        fallback(saved.world.clone())
    }
}

// ---------------------------------------------------------------------------
// 单测（F1–F11）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::graph::model::LocationRelation;
    use serde_json::Value;

    fn loc(
        id: &str,
        name: &str,
        world: Option<&str>,
        lat: Option<f64>,
        lng: Option<f64>,
    ) -> Location {
        Location {
            id: id.to_string(),
            name: name.to_string(),
            world: world.map(str::to_string),
            latitude: lat,
            longitude: lng,
            ..Default::default()
        }
    }

    fn rel(target_id: &str, target_kind: &str, rel_type: &str) -> LocationRelation {
        LocationRelation {
            target_id: target_id.to_string(),
            target_kind: Some(target_kind.to_string()),
            rel_type: rel_type.to_string(),
            ..Default::default()
        }
    }

    fn char_(id: &str, name: &str) -> Character {
        Character {
            id: id.to_string(),
            name: name.to_string(),
            ..Default::default()
        }
    }

    fn set(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    // ---- F1 世界分组 ----

    #[test]
    fn f1_world_tabs_sort_and_unassigned_last() {
        let locations = vec![
            loc("l1", "甲", Some("九州"), Some(1.0), Some(2.0)),
            loc("l2", "乙", Some("北境"), Some(3.0), Some(4.0)),
            loc("l3", "丙", Some("九州"), Some(5.0), Some(6.0)),
            loc("l4", "丁", None, None, None),
            loc("l5", "戊", Some("   "), None, None),
        ];
        let tabs = world_tabs(&locations);
        assert_eq!(
            tabs.iter().map(|t| t.key.as_str()).collect::<Vec<_>>(),
            vec!["九州", "北境", WORLD_NONE]
        );
        assert_eq!(tabs[0].count, 2);
        assert_eq!(tabs[1].count, 1);
        assert_eq!(tabs[2].label, "未分世界");
        assert_eq!(tabs[2].count, 2);
        assert_eq!(world_label("九州"), "九州");
        assert_eq!(world_label(WORLD_NONE), "未分世界");
        // 无地点 → 无 Tab
        assert!(world_tabs(&[]).is_empty());
    }

    #[test]
    fn f1_default_tab_prefers_saved_when_present() {
        let tabs = world_tabs(&[
            loc("a", "甲", Some("九州"), None, None),
            loc("b", "乙", Some("北境"), None, None),
            loc("c", "丙", None, None, None),
        ]);
        assert_eq!(default_tab(&tabs, Some("北境")).as_deref(), Some("北境"));
        assert_eq!(default_tab(&tabs, Some("不存在")).as_deref(), Some("九州"));
        assert_eq!(default_tab(&tabs, None).as_deref(), Some("九州"));
        assert_eq!(default_tab(&[], Some("九州")), None);
    }

    // ---- F2 投影 ----

    #[test]
    fn f2_project_north_up_right_east_down_right() {
        let (x0, y0) = project(0.0, 0.0);
        assert!(x0.abs() < 1e-12 && y0.abs() < 1e-12);
        // 北（lat+）→ 右上：x+，y−
        let (nx, ny) = project(1.0, 0.0);
        assert!((nx - COS30).abs() < 1e-12);
        assert!((ny - (-SIN30)).abs() < 1e-12);
        // 东（lng+）→ 右下：x+，y+
        let (ex, ey) = project(0.0, 1.0);
        assert!((ex - COS30).abs() < 1e-12);
        assert!((ey - SIN30).abs() < 1e-12);
        // 线性：project(2, 4) = 2·project(2,0)… 验证可加性
        let (px, py) = project(2.0, 4.0);
        assert!(((4.0 + 2.0) * COS30 - px).abs() < 1e-12);
        assert!(((4.0 - 2.0) * SIN30 - py).abs() < 1e-12);
    }

    // ---- F3 build_map ----

    fn sample_world() -> Vec<Location> {
        let mut a = loc("a", "山神庙", Some("九州"), Some(10.0), Some(20.0));
        a.relations = vec![
            rel("b", "location", "located_in"),
            rel("b", "location", "routes_to"),
            rel("c", "location", "nearby"),
            rel("char1", "character", "located_in"),
            rel("n1", "location", "nearby"), // 跨世界
        ];
        a.tags = vec!["庙宇".into(), "  ".into()];
        a.description = Some("  山腰的小庙  ".into());
        a.chapters = vec![Value::String("ch-01".into()), Value::String("ch-02".into())];
        let mut b = loc("b", "渡口", Some("九州"), Some(11.0), Some(21.0));
        b.relations = vec![rel("a", "location", "located_in")];
        let c = loc("c", "落霞原", Some("九州"), Some(9.0), Some(19.0));
        let d = loc("d", "旧码头", Some("九州"), None, None);
        let n1 = loc("n1", "雪岭关", Some("北境"), Some(30.0), Some(40.0));
        let n2 = loc("n2", "风谷", Some("北境"), Some(31.0), Some(41.0));
        vec![a, b, c, d, n1, n2]
    }

    #[test]
    fn f3_build_map_places_edges_degrees_and_parallel() {
        let locations = sample_world();
        let characters = vec![char_("char1", "沈青")];
        let model = build_map(&locations, &characters, "九州");
        assert_eq!(model.world_key, "九州");
        assert_eq!(
            model.places.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "b", "c"]
        );
        assert_eq!(model.unplaced, vec!["d".to_string()]);
        // 投影
        let a = &model.places[0];
        assert_eq!((a.x, a.y), project(10.0, 20.0));
        assert_eq!(a.full_name, "山神庙");
        assert_eq!(a.tags, vec!["庙宇".to_string()]);
        assert_eq!(a.description.as_deref(), Some("山腰的小庙"));
        assert_eq!(a.chapter_ids, vec!["ch-01".to_string(), "ch-02".to_string()]);
        assert!(a.has_coords);

        // 边：只保留两端都在当前世界且有坐标的地点↔地点边
        assert_eq!(model.edges.len(), 3, "edges: {:?}", model.edges);
        for edge in &model.edges {
            assert_eq!(edge.rel_type != "nearby", edge.directed);
            assert!(edge.source < model.places.len() && edge.target < model.places.len());
        }
        // a↔b 两条平行边：id 升序 → parallel_index 0/1，count 2
        let ab: Vec<&MapEdge> = model
            .edges
            .iter()
            .filter(|e| {
                let (s, t) = (model.places[e.source].id.as_str(), model.places[e.target].id.as_str());
                (s == "a" && t == "b") || (s == "b" && t == "a")
            })
            .collect();
        assert_eq!(ab.len(), 2);
        assert_eq!(ab[0].parallel_count, 2);
        assert_eq!(ab[1].parallel_count, 2);
        assert_eq!((ab[0].parallel_index, ab[1].parallel_index), (0, 1));
        assert!(ab.iter().any(|e| e.label == "位于" && e.directed));
        assert!(ab.iter().any(|e| e.label == "通往" && e.directed));
        let ac = model
            .edges
            .iter()
            .find(|e| e.label == "邻近")
            .expect("nearby edge");
        assert!(!ac.directed);
        assert_eq!(ac.parallel_count, 1);

        // 度与屏幕定尺寸半径
        let deg: HashMap<&str, usize> = model
            .places
            .iter()
            .map(|p| (p.id.as_str(), p.degree))
            .collect();
        assert_eq!(deg["a"], 3);
        assert_eq!(deg["b"], 2);
        assert_eq!(deg["c"], 1);
        assert!((a.radius - (8.0 + 0.65 * 3.0)).abs() < 1e-9);
        assert!((model.places[2].radius - (8.0 + 0.65)).abs() < 1e-9);

        // full_nodes/full_edges 保留角色节点与地点↔角色边（供抽屉）
        assert!(model.full_nodes.iter().any(|n| n.key == NodeKey::character("char1")));
        assert!(model.full_edges.iter().any(|e| e.kind == EdgeKind::LocationRelation
            && model
                .full_nodes
                .get(e.source)
                .map(|n| n.key.kind == NodeKind::Character)
                .unwrap_or(false)));

        // 另一个世界独立：北境只有 n1/n2，且跨世界边 n1→? 被排除
        let north = build_map(&locations, &characters, "北境");
        assert_eq!(north.places.len(), 2);
        assert_eq!(north.edges.len(), 0);
        assert!(north.unplaced.is_empty());
    }

    #[test]
    fn f3_build_map_non_finite_coords_are_unplaced() {
        let locations = vec![
            loc("a", "甲", Some("九州"), Some(f64::NAN), Some(1.0)),
            loc("b", "乙", Some("九州"), Some(1.0), Some(f64::INFINITY)),
            loc("c", "丙", Some("九州"), Some(1.0), Some(2.0)),
        ];
        let model = build_map(&locations, &[], "九州");
        assert_eq!(model.places.len(), 1);
        assert_eq!(model.places[0].id, "c");
        assert_eq!(model.unplaced, vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn f3_build_map_empty_world_has_no_terrain() {
        let model = build_map(&[loc("a", "甲", Some("九州"), None, None)], &[], "九州");
        assert!(model.places.is_empty());
        assert!(model.terrain.is_none());
        assert!(model.terrain_layers.is_empty());
        assert_eq!(model.unplaced, vec!["a".to_string()]);
    }

    // ---- F4 地形 ----

    #[test]
    fn f4_terrain_box_min_span_corners_and_seed() {
        let locations = vec![loc("a", "甲", Some("九州"), Some(10.0), Some(20.0))];
        let model = build_map(&locations, &[], "九州");
        let terrain = model.terrain.expect("terrain box");
        // 最小半跨度 30° → NW/NE/SE/SW
        let expected = [
            project(40.0, -10.0),
            project(40.0, 50.0),
            project(-20.0, 50.0),
            project(-20.0, -10.0),
        ];
        for (got, want) in terrain.corners.iter().zip(expected.iter()) {
            assert!((got.0 - want.0).abs() < 1e-9 && (got.1 - want.1).abs() < 1e-9);
        }
        let min_x = expected.iter().map(|c| c.0).fold(f64::INFINITY, f64::min);
        let max_x = expected.iter().map(|c| c.0).fold(f64::NEG_INFINITY, f64::max);
        let min_y = expected.iter().map(|c| c.1).fold(f64::INFINITY, f64::min);
        let max_y = expected.iter().map(|c| c.1).fold(f64::NEG_INFINITY, f64::max);
        assert!((terrain.min_x - min_x).abs() < 1e-9);
        assert!((terrain.max_x - max_x).abs() < 1e-9);
        assert!((terrain.min_y - min_y).abs() < 1e-9);
        assert!((terrain.max_y - max_y).abs() < 1e-9);
        // 投影后跨度：半高 30° 经 2 倍投影 → 高度 60；宽度 2·COS30·60 ≈ 103.9
        assert!(((terrain.max_x - terrain.min_x) - 120.0 * COS30).abs() < 1e-6);
        assert!(((terrain.max_y - terrain.min_y) - 60.0).abs() < 1e-6);
        // djb2：5381 → "九州" = 6545952
        assert_eq!(terrain.seed, 6545952);
        assert_eq!(djb2(""), 5381);
        assert_eq!(djb2("九州"), terrain.seed);
    }

    #[test]
    fn f4_terrain_box_expands_with_spread() {
        let locations = vec![
            loc("a", "甲", Some("九州"), Some(0.0), Some(0.0)),
            loc("b", "乙", Some("九州"), Some(40.0), Some(60.0)),
        ];
        let model = build_map(&locations, &[], "九州");
        let terrain = model.terrain.expect("terrain");
        // span_lat 40 → half_lat = 20·1.35 + 10 = 37；span_lng 60 → half_lng = 30·1.35 + 10 = 50.5
        let nw = project(20.0 + 37.0, 30.0 - 50.5);
        assert!((terrain.corners[0].0 - nw.0).abs() < 1e-9);
        assert!((terrain.corners[0].1 - nw.1).abs() < 1e-9);
    }

    #[test]
    fn f4_kde_is_deterministic_and_non_empty() {
        let locations = vec![
            loc("a", "甲", Some("九州"), Some(10.0), Some(20.0)),
            loc("b", "乙", Some("九州"), Some(10.5), Some(20.5)),
            loc("c", "丙", Some("九州"), Some(12.0), Some(23.0)),
        ];
        let m1 = build_map(&locations, &[], "九州");
        let m2 = build_map(&locations, &[], "九州");
        assert_eq!(m1.terrain_layers, m2.terrain_layers);
        assert!(!m1.terrain_layers.is_empty());
        assert!(m1.terrain_layers.len() <= 4);
        for layer in &m1.terrain_layers {
            assert!(layer.starts_with('M'));
            assert!(layer.ends_with('Z'));
        }
        // 不同世界名 seed 不同（地形形状只用地点位置）
        assert_ne!(djb2("九州"), djb2("北境"));
    }

    #[test]
    fn f4_terrain_degrades_for_large_worlds() {
        let mut locations = Vec::new();
        for i in 0..=TERRAIN_KDE_LIMIT {
            let lat = (i as f64) * 0.01;
            let lng = (i as f64) * 0.01;
            locations.push(loc(&format!("l{i:03}"), &format!("地点{i}"), Some("大世界"), Some(lat), Some(lng)));
        }
        let model = build_map(&locations, &[], "大世界");
        assert_eq!(model.places.len(), TERRAIN_KDE_LIMIT + 1);
        // 降级为 4 条同形环（多边形路径）
        assert_eq!(model.terrain_layers.len(), 4);
        assert!(model.terrain_layers[0].contains('L'));
        assert!(model.terrain_layers[0].ends_with('Z'));
    }

    // ---- F5 fit / 缩放 ----

    #[test]
    fn f5_fit_map_keeps_places_inside_padding() {
        let locations = sample_world();
        let model = build_map(&locations, &[], "九州");
        let (w, h) = (960.0, 560.0);
        let fit = fit_map(&model, w, h, &HashSet::new());
        assert!(fit.zoom >= MAP_MIN_ZOOM && fit.zoom <= FIT_MAX_ZOOM);
        // 节点（半径 + 3px）与标签框都在留白内（标签是屏幕定尺寸，计入 fit 包围盒）
        let labels = layout_labels(
            &model.places,
            fit.zoom,
            None,
            None,
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
        );
        for place in &model.places {
            let sx = fit.pan_x + fit.zoom * place.x;
            let sy = fit.pan_y + fit.zoom * place.y;
            let r = place.radius + 3.0;
            assert!(sx - r >= FIT_PAD - 1e-6 && sx + r <= w - FIT_PAD + 1e-6, "sx={sx}");
            assert!(sy - r >= FIT_PAD - 1e-6 && sy + r <= h - FIT_PAD + 1e-6, "sy={sy}");
            if let Some(label) = labels.get(&place.id) {
                let lx0 = fit.pan_x + label.x;
                let ly0 = fit.pan_y + label.y;
                assert!(lx0 >= FIT_PAD - 1e-6 && lx0 + label.w <= w - FIT_PAD + 1e-6, "label x={lx0} w={}", label.w);
                assert!(ly0 >= FIT_PAD - 1e-6 && ly0 + label.h <= h - FIT_PAD + 1e-6, "label y={ly0} h={}", label.h);
            }
        }
        // 只按地点中心包围盒计算时 zoom 会被 clamp 到 800%（3.46×0 world → 宽向远超上限）；
        // fit 的 zoom 不得大于该值（加入标签只会收小或不变）
        let min_x = model.places.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
        let max_x = model.places.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
        let min_y = model.places.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
        let max_y = model.places.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
        let centers_zoom = ((w - 2.0 * FIT_PAD) / (max_x - min_x).max(0.001))
            .min((h - 2.0 * FIT_PAD) / (max_y - min_y).max(0.001))
            .clamp(MAP_MIN_ZOOM, FIT_MAX_ZOOM);
        assert!((centers_zoom - FIT_MAX_ZOOM).abs() < 1e-12);
        assert!((fit.zoom - FIT_MAX_ZOOM).abs() < 1e-12, "zoom={}", fit.zoom);
    }

    #[test]
    fn f5_fit_includes_current_chapter_labels_at_low_zoom() {
        // QA Q12 768px 回归：低缩放（tier 1）下本章地点有更高标签优先级，fit 必须用同一本章上下文；
        // 否则无本章标签的 fit 会漏掉它，运行时标签从画布右侧溢出。
        let mut a = loc("a", "青石镇", Some("九州"), Some(130.0), Some(130.0));
        a.chapters = vec![Value::String("ch-01".into())];
        let mut b = loc("b", "渡口", Some("九州"), Some(105.0), Some(105.0));
        b.relations = vec![
            rel("c", "location", "nearby"),
            rel("d", "location", "nearby"),
            rel("c", "location", "routes_to"),
        ];
        let c = loc("c", "左谷", Some("九州"), Some(-130.0), Some(-130.0));
        let d = loc("d", "下原", Some("九州"), Some(-130.0), Some(130.0));
        let model = build_map(&[a, b, c, d], &[], "九州");
        let (w, h) = (380.0, 412.0);
        let current: HashSet<String> = ["a".to_string()].into_iter().collect();
        let fit = fit_map(&model, w, h, &current);
        assert!(fit.zoom < 0.8, "zoom={}", fit.zoom);
        let labels = layout_labels(
            &model.places,
            fit.zoom,
            None,
            None,
            &HashSet::new(),
            &HashSet::new(),
            &current,
        );
        let label = labels.get("a").expect("本章地点标签应被布局");
        let lx0 = fit.pan_x + label.x;
        let lx1 = lx0 + label.w;
        assert!(
            lx0 >= FIT_PAD - 1e-6 && lx1 <= w - FIT_PAD + 1e-6,
            "本章标签越出 fit 留白: lx0={lx0} lx1={lx1} w={w} zoom={}",
            fit.zoom
        );
        // 对照：不带本章上下文时 a 的标签不参与 fit，运行时同一标签会越出画布。
        let fit_plain = fit_map(&model, w, h, &HashSet::new());
        let labels_plain = layout_labels(
            &model.places,
            fit_plain.zoom,
            None,
            None,
            &HashSet::new(),
            &HashSet::new(),
            &current,
        );
        let plain = labels_plain.get("a").expect("运行时本章标签");
        assert!(
            fit_plain.pan_x + plain.x + plain.w > w,
            "对照用例应复现越界: right={} w={w}",
            fit_plain.pan_x + plain.x + plain.w
        );
    }

    #[test]
    fn f5_fit_includes_labels_so_edge_labels_stay_inside_padding() {
        // 400×300 窄画布 + 4 个 4 字名称的角落点：只按中心点 fit 时最右/最左标签会被裁切；
        // 标签计入包围盒后 zoom 收小，节点与标签框都落在 24px 留白内。
        let locations = vec![
            loc("a", "青石镇", Some("九州"), Some(0.0), Some(0.0)),
            loc("b", "落霞谷渡口", Some("九州"), Some(0.0), Some(60.0)),
            loc("c", "北岭关城", Some("九州"), Some(60.0), Some(0.0)),
            loc("d", "云梦泽畔", Some("九州"), Some(60.0), Some(60.0)),
        ];
        let model = build_map(&locations, &[], "九州");
        let (w, h) = (400.0, 300.0);
        let fit = fit_map(&model, w, h, &HashSet::new());
        let centers_zoom = ((w - 2.0 * FIT_PAD) / 103.923).min((h - 2.0 * FIT_PAD) / 60.0);
        assert!(fit.zoom < centers_zoom - 0.05, "zoom={} centers_zoom={centers_zoom}", fit.zoom);
        let labels = layout_labels(
            &model.places,
            fit.zoom,
            None,
            None,
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
        );
        let mut checked = 0;
        for place in &model.places {
            let sx = fit.pan_x + fit.zoom * place.x;
            let sy = fit.pan_y + fit.zoom * place.y;
            let r = place.radius + 3.0;
            assert!(sx - r >= FIT_PAD - 0.5 && sx + r <= w - FIT_PAD + 0.5, "sx={sx}");
            assert!(sy - r >= FIT_PAD - 0.5 && sy + r <= h - FIT_PAD + 0.5, "sy={sy}");
            if let Some(label) = labels.get(&place.id) {
                checked += 1;
                let lx0 = fit.pan_x + label.x;
                let ly0 = fit.pan_y + label.y;
                assert!(lx0 >= FIT_PAD - 0.5 && lx0 + label.w <= w - FIT_PAD + 0.5, "label x={lx0} w={}", label.w);
                assert!(ly0 >= FIT_PAD - 0.5 && ly0 + label.h <= h - FIT_PAD + 0.5, "label y={ly0} h={}", label.h);
            }
        }
        assert_eq!(checked, 4, "4 个点都应显示标签");
    }

    #[test]
    fn f5_fit_small_span_world_fills_canvas_and_crops_terrain() {
        // 150°×150° 的小跨度世界（fit 未触 800% 上限），500×360 视口：
        // 地形包围盒（±111.25° 半跨度，投影后 645×222 world）远大于地点包围盒（260×0 world）。
        // fit 只按 places（节点 + 标签）包围盒 → 地点铺满画布主要区域（≥85% 宽度），地形作为背景被裁切。
        let locations = vec![
            loc("a", "甲", Some("九州"), Some(0.0), Some(0.0)),
            loc("b", "乙", Some("九州"), Some(75.0), Some(75.0)),
            loc("c", "丙", Some("九州"), Some(150.0), Some(150.0)),
        ];
        let model = build_map(&locations, &[], "九州");
        let (w, h) = (500.0, 360.0);
        let fit = fit_map(&model, w, h, &HashSet::new());
        assert!(fit.zoom > 1.0 && fit.zoom < FIT_MAX_ZOOM, "zoom={}", fit.zoom);

        let labels = layout_labels(
            &model.places,
            fit.zoom,
            None,
            None,
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
        );
        let mut sx_min = f64::INFINITY;
        let mut sx_max = f64::NEG_INFINITY;
        for place in &model.places {
            let sx = fit.pan_x + fit.zoom * place.x;
            let sy = fit.pan_y + fit.zoom * place.y;
            assert!(sx >= FIT_PAD - 1e-6 && sx <= w - FIT_PAD + 1e-6, "sx={sx}");
            assert!(sy >= FIT_PAD - 1e-6 && sy <= h - FIT_PAD + 1e-6, "sy={sy}");
            sx_min = sx_min.min(sx);
            sx_max = sx_max.max(sx);
            if let Some(label) = labels.get(&place.id) {
                let lx0 = fit.pan_x + label.x;
                let ly0 = fit.pan_y + label.y;
                assert!(lx0 >= FIT_PAD - 1e-6 && lx0 + label.w <= w - FIT_PAD + 1e-6, "label x={lx0} w={}", label.w);
                assert!(ly0 >= FIT_PAD - 1e-6 && ly0 + label.h <= h - FIT_PAD + 1e-6, "label y={ly0} h={}", label.h);
            }
        }
        // 小跨度世界：地点铺满画布宽度主要区域（标签框占去两端少量空间，节点跨度 ≥ 85% 可用宽度）
        let span = sx_max - sx_min;
        assert!(span >= 0.85 * (w - 2.0 * FIT_PAD), "span={span}");
        assert!(span <= w - 2.0 * FIT_PAD + 1e-6, "span={span}");
        assert!(sx_min >= FIT_PAD - 1e-6 && sx_max <= w - FIT_PAD + 1e-6);

        // 地形是背景，允许超出视口（若仍把地形算进 fit，缩放会显著更小且四角在留白内）
        let terrain = model.terrain.as_ref().unwrap();
        let cropped = terrain.corners.iter().any(|(x, y)| {
            let sx = fit.pan_x + fit.zoom * x;
            let sy = fit.pan_y + fit.zoom * y;
            sx < FIT_PAD - 1.0 || sx > w - FIT_PAD + 1.0 || sy < FIT_PAD - 1.0 || sy > h - FIT_PAD + 1.0
        });
        assert!(cropped, "地形包围盒应被视口裁切（不再参与 fit）");
    }

    #[test]
    fn f5_fit_map_single_place_clamps_to_max() {
        // 缩放范围 25%–800%（总控 seq 313 裁决）
        assert_eq!(MAP_MIN_ZOOM, 0.25);
        assert_eq!(MAP_MAX_ZOOM, 8.0);
        assert_eq!(FIT_MAX_ZOOM, 8.0);

        let locations = vec![loc("a", "甲", Some("九州"), Some(10.0), Some(20.0))];
        let model = build_map(&locations, &[], "九州");
        let fit = fit_map(&model, 960.0, 560.0, &HashSet::new());
        assert!((fit.zoom - FIT_MAX_ZOOM).abs() < 1e-12);
        // 单点居中：包围盒含标签框（屏幕定尺寸），节点相对画布中心略偏左（标签在右侧），纵向居中
        let sx = fit.pan_x + fit.zoom * model.places[0].x;
        let sy = fit.pan_y + fit.zoom * model.places[0].y;
        assert!((sx - 480.0).abs() < 30.0, "sx={sx}");
        assert!((sy - 280.0).abs() < 1e-6, "sy={sy}");
        let labels = layout_labels(
            &model.places,
            fit.zoom,
            None,
            None,
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
        );
        let label = labels.get("a").expect("单点标签应显示");
        let lx0 = fit.pan_x + label.x;
        assert!(lx0 >= FIT_PAD - 1e-6 && lx0 + label.w <= 960.0 - FIT_PAD + 1e-6, "label x={lx0} w={}", label.w);
        assert!(fit.pan_y + label.y >= FIT_PAD - 1e-6 && fit.pan_y + label.y + label.h <= 560.0 - FIT_PAD + 1e-6);

        // 900px 宽画布：单点盘面（最小 60° 跨度，投影宽 120·cos30 ≈ 103.9 world）在 800% 下约 831px，覆盖画布主要区域
        let fit900 = fit_map(&model, 900.0, 560.0, &HashSet::new());
        assert!((fit900.zoom - FIT_MAX_ZOOM).abs() < 1e-12);
        let terrain = model.terrain.as_ref().unwrap();
        let board_w = (terrain.max_x - terrain.min_x) * fit900.zoom;
        assert!(board_w >= 900.0 * 0.85, "board_w={board_w}");
    }

    #[test]
    fn f5_fit_small_world_board_covers_canvas() {
        // 小跨度世界（北境 3 点：纬 38–52°、经 96–128°，地点包围盒 39.9×23 world）：
        // fit 只按 places → 理论上 zoom ≈ 21（触 800% 上限）；盘面（地形）在 800% 下约 853×493px，覆盖 900×560 画布主要区域。
        let locations = vec![
            loc("a", "雪原城", Some("北境"), Some(44.0), Some(96.0)),
            loc("b", "冰河渡", Some("北境"), Some(52.0), Some(128.0)),
            loc("c", "风息岭", Some("北境"), Some(38.0), Some(112.0)),
        ];
        let model = build_map(&locations, &[], "北境");
        let (w, h) = (900.0, 560.0);
        let fit = fit_map(&model, w, h, &HashSet::new());
        assert!((fit.zoom - FIT_MAX_ZOOM).abs() < 1e-12, "zoom={}", fit.zoom);
        for place in &model.places {
            let sx = fit.pan_x + fit.zoom * place.x;
            let sy = fit.pan_y + fit.zoom * place.y;
            assert!(sx >= FIT_PAD - 1e-6 && sx <= w - FIT_PAD + 1e-6, "sx={sx}");
            assert!(sy >= FIT_PAD - 1e-6 && sy <= h - FIT_PAD + 1e-6, "sy={sy}");
        }
        let terrain = model.terrain.as_ref().unwrap();
        let board_w = (terrain.max_x - terrain.min_x) * fit.zoom;
        let board_h = (terrain.max_y - terrain.min_y) * fit.zoom;
        assert!(board_w >= w * 0.9, "board_w={board_w}");
        assert!(board_h >= h * 0.8, "board_h={board_h}");
        // 地形作为背景允许被裁切
        let cropped = terrain.corners.iter().any(|(x, y)| {
            let sx = fit.pan_x + fit.zoom * x;
            let sy = fit.pan_y + fit.zoom * y;
            sx < FIT_PAD - 1.0 || sx > w - FIT_PAD + 1.0 || sy < FIT_PAD - 1.0 || sy > h - FIT_PAD + 1.0
        });
        assert!(cropped, "小世界盘面应铺满并被视口裁切");
    }

    #[test]
    fn f5_fit_map_empty_default_and_huge_clamps_to_min() {
        let empty = MapModel::default();
        let fit = fit_map(&empty, 960.0, 560.0, &HashSet::new());
        assert_eq!((fit.zoom, fit.pan_x, fit.pan_y), (1.0, 0.0, 0.0));

        let huge = vec![
            loc("a", "甲", Some("九州"), Some(-2000.0), Some(-2000.0)),
            loc("b", "乙", Some("九州"), Some(2000.0), Some(2000.0)),
        ];
        let model = build_map(&huge, &[], "九州");
        let fit = fit_map(&model, 960.0, 560.0, &HashSet::new());
        assert!((fit.zoom - MAP_MIN_ZOOM).abs() < 1e-12);
    }

    #[test]
    fn f5_zoom_keeps_anchor_world_point_and_clamps() {
        // 锚点 (300, 200) 下的世界点缩放前后不变
        let (zoom, pan_x, pan_y) = (1.0, 0.0, 0.0);
        let before = screen_to_world(300.0, 200.0, pan_x, pan_y, zoom);
        let (z2, px2, py2) = zoom_by_factor(zoom, pan_x, pan_y, 300.0, 200.0, 1.1);
        let after = screen_to_world(300.0, 200.0, px2, py2, z2);
        assert!((z2 - 1.1).abs() < 1e-12);
        assert!((before.0 - after.0).abs() < 1e-9 && (before.1 - after.1).abs() < 1e-9);

        // 上限 8.0 / 下限 0.25（25%–800%）
        let (z, _, _) = zoom_by_factor(7.9, 0.0, 0.0, 100.0, 100.0, 1.2);
        assert!((z - MAP_MAX_ZOOM).abs() < 1e-12);
        assert!((MAP_MAX_ZOOM - 8.0).abs() < 1e-12);
        let (z, _, _) = zoom_by_factor(0.26, 0.0, 0.0, 100.0, 100.0, 0.9);
        assert!((z - MAP_MIN_ZOOM).abs() < 1e-12);

        // 按钮：以视口中心为锚
        let (z, px, py) = zoom_button(1.0, 10.0, 20.0, 960.0, 560.0, 1.2);
        assert!((z - 1.2).abs() < 1e-12);
        let center_before = screen_to_world(480.0, 280.0, 10.0, 20.0, 1.0);
        let center_after = screen_to_world(480.0, 280.0, px, py, z);
        assert!((center_before.0 - center_after.0).abs() < 1e-9);
        assert!((center_before.1 - center_after.1).abs() < 1e-9);
        assert!((px - (480.0 - 1.2 * center_before.0)).abs() < 1e-9);
        assert!((py - (280.0 - 1.2 * center_before.1)).abs() < 1e-9);
    }

    // ---- F6 标签避让 ----

    fn label_places() -> Vec<MapPlace> {
        let locations = vec![
            loc("a", "山神庙", Some("九州"), Some(10.0), Some(20.0)),
            loc("b", "渡口", Some("九州"), Some(10.3), Some(20.3)),
            loc("c", "落霞原", Some("九州"), Some(9.0), Some(19.0)),
        ];
        let mut a = locations[0].clone();
        a.relations = vec![
            rel("b", "location", "routes_to"),
            rel("c", "location", "nearby"),
        ];
        let locations = vec![a, locations[1].clone(), locations[2].clone()];
        build_map(&locations, &[], "九州").places
    }

    #[test]
    fn f6_labels_do_not_overlap_and_are_deterministic() {
        let places = label_places();
        let empty = HashSet::new();
        let layout = layout_labels(&places, 1.0, None, None, &empty, &empty, &empty);
        assert_eq!(layout.len(), 3);
        let boxes: Vec<Rect> = layout
            .values()
            .map(|l| Rect { x: l.x, y: l.y, w: l.w, h: l.h })
            .collect();
        for i in 0..boxes.len() {
            for j in (i + 1)..boxes.len() {
                assert!(!intersects(boxes[i], boxes[j], LABEL_GAP), "labels {i}/{j} overlap");
            }
        }
        // 标签不压到其他标记
        for (id, label) in &layout {
            let rect = Rect { x: label.x, y: label.y, w: label.w, h: label.h };
            for place in &places {
                if &place.id == id {
                    continue;
                }
                let sx = place.x;
                let sy = place.y;
                let marker = Rect {
                    x: sx - place.radius - 3.0,
                    y: sy - place.radius - 3.0,
                    w: 2.0 * place.radius + 6.0,
                    h: 2.0 * place.radius + 6.0,
                };
                assert!(!intersects(rect, marker, 0.0), "label {id} hits marker");
            }
        }
        // 确定性
        let again = layout_labels(&places, 1.0, None, None, &empty, &empty, &empty);
        assert_eq!(layout, again);
        // 标签宽 = 13·字数 + 8、高 16
        let a = layout.get("a").unwrap();
        assert_eq!(a.w, 13.0 * 3.0 + 8.0);
        assert_eq!(a.h, 16.0);
    }

    #[test]
    fn f6_label_tiers_by_zoom() {
        let places = label_places();
        let empty = HashSet::new();
        let neighbors = set(&["b"]);
        let current = set(&["c"]);
        // zoom < 0.5：仅 选中/悬停/邻接/本章
        let low = layout_labels(&places, 0.4, Some("a"), None, &empty, &neighbors, &current);
        assert!(low.contains_key("a"));
        assert!(low.contains_key("b"));
        assert!(low.contains_key("c"));
        let low_none = layout_labels(&places, 0.4, None, None, &empty, &empty, &empty);
        assert!(low_none.is_empty());
        // 0.5 ≤ zoom < 0.8：以上 + 度 ≥ 2（a 度 2、b 度 1、c 度 1）
        let mid = layout_labels(&places, 0.6, None, None, &empty, &empty, &empty);
        assert!(mid.contains_key("a"));
        assert!(!mid.contains_key("b"));
        assert!(!mid.contains_key("c"));
        // ≥ 0.8：全部
        let high = layout_labels(&places, 0.8, None, None, &empty, &empty, &empty);
        assert_eq!(high.len(), 3);
    }

    #[test]
    fn f6_selected_and_hovered_always_shown() {
        // 六个地点坐标完全重合 → 普通标签放不下；选中/悬停仍强制显示
        let names = ["甲", "乙", "丙", "丁", "戊", "己"];
        let locations: Vec<Location> = names
            .iter()
            .enumerate()
            .map(|(i, suffix)| {
                loc(
                    &format!("p{i}"),
                    &format!("很长很长的地点名字{suffix}"),
                    Some("九州"),
                    Some(10.0),
                    Some(20.0),
                )
            })
            .collect();
        let places = build_map(&locations, &[], "九州").places;
        let empty = HashSet::new();
        let none = layout_labels(&places, 1.0, None, None, &empty, &empty, &empty);
        assert!(none.len() <= 4, "overlapping labels should be hidden, got {}", none.len());
        let sel = layout_labels(&places, 1.0, Some("p0"), Some("p1"), &empty, &empty, &empty);
        assert!(sel.contains_key("p0"));
        assert!(sel.contains_key("p1"));
        assert!(!sel.contains_key("p5"), "剩余普通标签仍按避让隐藏");
        // 强制项取候选 0（右）
        assert_eq!(sel["p0"].side, 0);
        // p1 右侧被 p0 占用 → 自动换到左侧（仍显示）
        assert_eq!(sel["p1"].side, 1);
    }

    #[test]
    fn f6_large_world_degrades() {
        let mut locations = Vec::new();
        for i in 0..=LABEL_COLLISION_LIMIT {
            let lat = (i / 20) as f64 * 2.0;
            let lng = (i % 20) as f64 * 2.0;
            locations.push(loc(
                &format!("l{i:03}"),
                &format!("地点{i}"),
                Some("大世界"),
                Some(lat),
                Some(lng),
            ));
        }
        // 全部加边让部分节点度 ≥ 3
        let mut relations = Vec::new();
        for i in 0..=LABEL_COLLISION_LIMIT {
            relations.push(rel("l000", "location", "related_to"));
            let _ = i;
        }
        locations[1].relations = relations;
        let places = build_map(&locations, &[], "大世界").places;
        assert_eq!(places.len(), LABEL_COLLISION_LIMIT + 1);
        let empty = HashSet::new();
        let layout = layout_labels(&places, 1.0, Some("l001"), None, &empty, &empty, &empty);
        // 选中项 + 度 ≥ 3 的 hub（l000 被 300 条边指向）→ 远少于 301
        assert!(layout.contains_key("l001"));
        assert!(layout.len() <= 3, "len={}", layout.len());
        let no_sel = layout_labels(&places, 1.0, None, None, &empty, &empty, &empty);
        assert!(no_sel.len() <= 2);
    }

    // ---- F7 搜索 ----

    #[test]
    fn f7_search_locations_by_name_or_tag_case_insensitive() {
        let mut a = loc("a", "山神庙", Some("九州"), None, None);
        a.tags = vec!["Temple".into()];
        let b = loc("b", "渡口", Some("九州"), None, None);
        let mut c = loc("c", "black forest", Some("北境"), None, None);
        c.tags = vec!["temple".into()];
        let d = loc("d", "落霞原", None, None, None);
        let locations = vec![a, b, c, d];

        let hits = search_locations(&locations, "TEMPLE", 8);
        assert_eq!(
            hits.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(),
            vec!["c", "a"]
        );
        let hits = search_locations(&locations, " 渡 ", 8);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "b");
        assert!(search_locations(&locations, "   ", 8).is_empty());
        assert!(search_locations(&locations, "无此", 8).is_empty());
        let hits = search_locations(&locations, "o", 1);
        assert_eq!(hits.len(), 1);
        // 按名称小写、id 排序："black forest" < "落霞原"? 小写比较仅 ASCII 优先
        assert_eq!(hits[0].id, "c");
    }

    // ---- F8 章节 ----

    #[test]
    fn f8_chapter_chips_by_id_and_deleted() {
        let chapters = vec![
            ChapterMeta { id: "ch-02".into(), order: 2, title: "渡口夜雨".into() },
            ChapterMeta { id: "ch-01".into(), order: 1, title: "初入九州".into() },
            ChapterMeta { id: "ch-03".into(), order: 3, title: "".into() },
        ];
        let mut location = loc("a", "山神庙", Some("九州"), None, None);
        location.chapters = vec![
            Value::String("ch-02".into()),
            Value::String("ch-01".into()),
            Value::String("ch-01".into()),
            Value::String("gone".into()),
            Value::from(3), // 旧数字章序：不再兼容 → 已删除章节
            Value::String("ch-03".into()),
        ];
        let chips = location_chapter_chips(&location, &chapters);
        let labels: Vec<String> = chips.iter().map(|c| c.label()).collect();
        assert_eq!(
            labels,
            vec![
                "第 1 章 · 初入九州",
                "第 2 章 · 渡口夜雨",
                "第 3 章",
                "已删除章节",
                "已删除章节",
            ]
        );
        assert!(matches!(&chips[0], ChapterChip::Active { id, .. } if id == "ch-01"));
        assert!(matches!(&chips[3], ChapterChip::Deleted { raw } if raw == "gone"));
        // 空 chapters → 空
        let empty = loc("b", "乙", None, None, None);
        assert!(location_chapter_chips(&empty, &chapters).is_empty());
    }

    #[test]
    fn f8_current_matches_by_world_and_active_chapter() {
        let chapters = vec![
            ChapterMeta { id: "ch-01".into(), order: 1, title: "一".into() },
            ChapterMeta { id: "ch-02".into(), order: 2, title: "二".into() },
        ];
        let mut a = loc("a", "甲", Some("九州"), None, None);
        a.chapters = vec![Value::String("ch-02".into())];
        let mut b = loc("b", "乙", Some("北境"), None, None);
        b.chapters = vec![Value::String("ch-02".into())];
        let mut c = loc("c", "丙", Some("九州"), None, None);
        c.chapters = vec![Value::String("ch-02".into())];
        let d = loc("d", "丁", None, None, None);
        let locations = vec![a, b, c, d];

        let matches = current_matches_by_world(&locations, &chapters, Some("ch-02"));
        assert_eq!(matches.get("九州").unwrap(), &vec!["a".to_string(), "c".to_string()]);
        assert_eq!(matches.get("北境").unwrap(), &vec!["b".to_string()]);
        assert!(!matches.contains_key(WORLD_NONE));

        // 当前章不在活跃章节 → 空
        assert!(current_matches_by_world(&locations, &chapters, Some("ch-99")).is_empty());
        assert!(current_matches_by_world(&locations, &chapters, None).is_empty());
        assert_eq!(active_chapter_id(Some("ch-01"), &chapters).as_deref(), Some("ch-01"));
        assert_eq!(active_chapter_id(Some("ch-99"), &chapters), None);
        assert_eq!(active_chapter_id(Some("  "), &chapters), None);
    }

    // ---- F9 抽屉分区 + 颜色校验 ----

    #[test]
    fn f9_drawer_relations_split_and_hex_color() {
        let mut a = loc("a", "山神庙", Some("九州"), Some(10.0), Some(20.0));
        let mut to_char = rel("char1", "character", "located_in");
        to_char.description = Some("沈青常来".into());
        to_char.chapter_id = Some("ch-01".into());
        a.relations = vec![to_char, rel("b", "location", "routes_to")];
        let b = loc("b", "渡口", Some("九州"), Some(11.0), Some(21.0));
        let locations = vec![a, b];
        let characters = vec![char_("char1", "沈青")];
        let model = build_map(&locations, &characters, "九州");
        let split = drawer_relations("a", &model.full_nodes, &model.full_edges);
        assert_eq!(split.characters.len(), 1);
        assert_eq!(split.locations.len(), 1);
        let char_row = &split.characters[0];
        assert_eq!(char_row.other_key.kind, NodeKind::Character);
        assert_eq!(char_row.other_label, "沈青");
        assert_eq!(char_row.label, "位于");
        assert_eq!(char_row.arrow, "←", "地点 → 角色 翻转为 角色 → 地点");
        assert_eq!(char_row.description.as_deref(), Some("沈青常来"));
        let loc_row = &split.locations[0];
        assert_eq!(loc_row.other_key, NodeKey::location("b"));
        assert_eq!(loc_row.label, "通往");
        assert_eq!(loc_row.arrow, "→");
        // 找不到地点 → 空
        assert!(drawer_relations("missing", &model.full_nodes, &model.full_edges).locations.is_empty());
    }

    #[test]
    fn f9_valid_hex_color() {
        assert_eq!(valid_hex_color(Some("#abc")).as_deref(), Some("#abc"));
        assert_eq!(valid_hex_color(Some(" #A1b2C3 ")).as_deref(), Some("#A1b2C3"));
        assert_eq!(valid_hex_color(Some("#abcd")), None);
        assert_eq!(valid_hex_color(Some("red")), None);
        assert_eq!(valid_hex_color(Some("url(#x)")), None);
        assert_eq!(valid_hex_color(Some("#12345g")), None);
        assert_eq!(valid_hex_color(None), None);
    }

    // ---- F10 视图状态 ----

    #[test]
    fn f10_view_state_round_trip_and_validation() {
        let state = MapViewState::new("九州", 1.5, 12.0, -8.0, true);
        let json = state.to_json();
        assert!(json.contains("\"v\":1"));
        assert!(json.contains("\"panX\":12.0"));
        assert!(json.contains("\"userMoved\":true"));
        assert_eq!(parse_view_state(&json), Some(state));
        // v 不对 / 解析失败 / zoom 越界 / 非有限
        assert!(parse_view_state(&json.replace("\"v\":1", "\"v\":2")).is_none());
        assert!(parse_view_state("not json").is_none());
        assert!(parse_view_state(&json.replace("1.5", "8.0")).is_some());
        assert!(parse_view_state(&json.replace("1.5", "8.1")).is_none());
        assert!(parse_view_state(&json.replace("1.5", "9.0")).is_none());
        assert!(parse_view_state(&json.replace("1.5", "0.1")).is_none());
        assert!(parse_view_state(&json.replace("\"panX\":12.0", "\"panX\":null")).is_none());
    }

    #[test]
    fn f10_restore_view_rules() {
        let tabs = world_tabs(&[
            loc("a", "甲", Some("九州"), None, None),
            loc("b", "乙", Some("北境"), None, None),
        ]);
        // 无持久化 → 默认 Tab + fit
        let restored = restore_view(None, &tabs);
        assert_eq!(restored.world, "九州");
        assert_eq!(restored.view, None);
        assert!(!restored.user_moved);

        // world 不在 tabs → 默认 Tab + fit
        let saved = MapViewState::new("不存在", 1.5, 10.0, 10.0, true);
        let restored = restore_view(Some(&saved), &tabs);
        assert_eq!(restored.world, "九州");
        assert_eq!(restored.view, None);
        assert!(!restored.user_moved);

        // userMoved == false → fit（不采用 zoom/pan）
        let saved = MapViewState::new("北境", 1.5, 10.0, 10.0, false);
        let restored = restore_view(Some(&saved), &tabs);
        assert_eq!(restored.world, "北境");
        assert_eq!(restored.view, None);
        assert!(!restored.user_moved);

        // userMoved == true 且合法 → 采用并置 user_moved
        let saved = MapViewState::new("北境", 1.5, 10.0, 20.0, true);
        let restored = restore_view(Some(&saved), &tabs);
        assert_eq!(restored.world, "北境");
        assert_eq!(restored.view, Some((1.5, 10.0, 20.0)));
        assert!(restored.user_moved);
    }

    #[test]
    fn f10_storage_key() {
        assert_eq!(storage_key("proj-1"), "nm:web-rs:map:proj-1");
    }

    // ---- F11 边读法 / 边标签 / 几何 ----

    #[test]
    fn f11_edge_labels_direction_and_geometry() {
        let mut a = loc("a", "山神庙", Some("九州"), Some(10.0), Some(20.0));
        a.relations = vec![
            rel("b", "location", "located_in"),
            rel("b", "location", "routes_to"),
            rel("c", "location", "nearby"),
        ];
        let b = loc("b", "渡口", Some("九州"), Some(11.0), Some(21.0));
        let c = loc("c", "落霞原", Some("九州"), Some(9.0), Some(19.0));
        let model = build_map(&[a, b, c], &[], "九州");
        assert_eq!(model.edges.len(), 3);
        // 读法：有向用 →，无向用 —
        let ab = model.edges.iter().find(|e| e.label == "位于").unwrap();
        assert_eq!(map_edge_reading(ab, &model.places), "山神庙 → 渡口");
        let ac = model.edges.iter().find(|e| e.label == "邻近").unwrap();
        assert_eq!(map_edge_reading(ac, &model.places), "山神庙 — 落霞原");
        // 同对两条平行边：控制点/标签在直线两侧且不重合
        let pair: Vec<&MapEdge> = model
            .edges
            .iter()
            .filter(|e| e.parallel_count == 2)
            .collect();
        assert_eq!(pair.len(), 2);
        let g0 = map_edge_geometry(pair[0], &model.places, 1.0).unwrap();
        let g1 = map_edge_geometry(pair[1], &model.places, 1.0).unwrap();
        assert!(g0.curve.is_some() && g1.curve.is_some());
        assert!((g0.label.0 - g1.label.0).abs() + (g0.label.1 - g1.label.1).abs() > 1.0);
        let c0 = g0.curve.unwrap();
        let c1 = g1.curve.unwrap();
        assert!((c0.0 - c1.0).abs() + (c0.1 - c1.1).abs() > 1.0);
        // 端点按屏幕定尺寸半径裁剪：(r+4)/zoom 与 (r+11)/zoom（有向）
        let a_place = &model.places[ab.source];
        let b_place = &model.places[ab.target];
        let d_ab = map_edge_geometry(ab, &model.places, 2.0).unwrap();
        let dist_start = ((d_ab.start.0 - a_place.x).powi(2) + (d_ab.start.1 - a_place.y).powi(2)).sqrt();
        assert!((dist_start - (a_place.radius + 4.0) / 2.0).abs() < 1e-6);
        let dist_end = ((d_ab.end.0 - b_place.x).powi(2) + (d_ab.end.1 - b_place.y).powi(2)).sqrt();
        assert!((dist_end - (b_place.radius + 11.0) / 2.0).abs() < 1e-6);
        // 无向边末端裁剪 r+4
        let d_ac = map_edge_geometry(ac, &model.places, 2.0).unwrap();
        let c_place = &model.places[ac.target];
        let dist_end = ((d_ac.end.0 - c_place.x).powi(2) + (d_ac.end.1 - c_place.y).powi(2)).sqrt();
        assert!((dist_end - (c_place.radius + 4.0) / 2.0).abs() < 1e-6);
    }

    #[test]
    fn f11_edge_labels_visibility_rules() {
        let mut a = loc("a", "山神庙", Some("九州"), Some(0.0), Some(0.0));
        a.relations = vec![
            rel("b", "location", "located_in"),
            rel("c", "location", "nearby"),
        ];
        let b = loc("b", "渡口", Some("九州"), Some(100.0), Some(100.0));
        let c = loc("c", "落霞原", Some("九州"), Some(0.0), Some(100.0));
        let model = build_map(&[a, b, c], &[], "九州");
        let places = &model.places;
        let empty = HashSet::new();
        // zoom < 0.5 → 不显示边标签
        let nodes_low = layout_labels(places, 0.4, None, None, &empty, &empty, &empty);
        assert!(layout_edge_labels(places, &model.edges, 0.4, None, None, &nodes_low).is_empty());
        // 边数 ≤ 6 → 常显（放得下时）
        let nodes = layout_labels(places, 1.0, None, None, &empty, &empty, &empty);
        let labels = layout_edge_labels(places, &model.edges, 1.0, None, None, &nodes);
        assert_eq!(labels.len(), 2);
        // 边数 > 6 且无选中/悬停 → 不显示（追加 b↔c 的边，不与 a 相邻）
        let b_index = places.iter().position(|p| p.id == "b").unwrap();
        let c_index = places.iter().position(|p| p.id == "c").unwrap();
        let mut many = model.edges.clone();
        for i in 0..6 {
            let mut e = model.edges[0].clone();
            e.id = format!("extra:{i}");
            e.source = b_index;
            e.target = c_index;
            e.label = "关联".into();
            e.parallel_count = 1;
            e.parallel_index = 0;
            many.push(e);
        }
        let labels = layout_edge_labels(places, &many, 1.0, None, None, &nodes);
        assert!(labels.is_empty());
        // 选中 a 后只显示 a 的邻接边标签（2 条）
        let labels = layout_edge_labels(places, &many, 1.0, Some("a"), None, &nodes);
        assert_eq!(labels.len(), 2);
        assert!(labels.iter().all(|l| l.edge_index < 2));
    }

    #[test]
    fn f11_edge_chapter_text_projection() {
        let mut a = loc("a", "山神庙", Some("九州"), Some(10.0), Some(20.0));
        let mut r1 = rel("b", "location", "routes_to");
        r1.chapter_id = Some("ch-02".into());
        r1.chapter = Some(Value::Null);
        let mut r2 = rel("c", "location", "nearby");
        r2.chapter_id = Some("ch-02".into());
        r2.chapter = Some(Value::from(5));
        a.relations = vec![r1, r2];
        let b = loc("b", "渡口", Some("九州"), Some(11.0), Some(21.0));
        let c = loc("c", "落霞原", Some("九州"), Some(9.0), Some(19.0));
        let model = build_map(&[a, b, c], &[], "九州");
        let routes = model.edges.iter().find(|e| e.label == "通往").unwrap();
        assert_eq!(routes.chapter_text.as_deref(), Some("章节已删除"));
        let nearby = model.edges.iter().find(|e| e.label == "邻近").unwrap();
        assert_eq!(nearby.chapter_text.as_deref(), Some("第 5 章"));
    }

    // ---- 其它纯函数 ----

    #[test]
    fn format_coord_and_location_name() {
        assert_eq!(format_coord(37.6, 116.1), "北纬 37.6° · 东经 116.1°");
        assert_eq!(format_coord(-33.9, -70.6), "南纬 33.9° · 西经 70.6°");
        assert_eq!(location_name(&loc("a", "  ", None, None, None)), "未命名");
        assert_eq!(location_name(&loc("a", " 山神庙 ", None, None, None)), "山神庙");
    }
}
