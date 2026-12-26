//! 图谱布局：确定性初始位置、力导向 + 碰撞分离、增量落位、适配与缩放。
//!
//! 口径见 `docs/design/relation-graph-optimization-contract.md` §5。
//! 全部是纯函数、无随机数；同一输入两次全量布局结果逐位相等。

use std::collections::{BTreeMap, HashSet};

use super::model::{display_label, GraphEdge, GraphNode, NodeKey};

pub const REPULSION: f64 = 24000.0;
pub const SPRING: f64 = 0.015;
pub const CENTER: f64 = 0.002;
pub const DAMPING: f64 = 0.85;
pub const MAX_SPEED: f64 = 25.0;
pub const ITER_FULL: usize = 260;
pub const ITER_INCREMENTAL: usize = 120;
pub const COLLISION_PAD: f64 = 16.0;
pub const COLLISION_PASSES: usize = 2;
pub const REST_BASE: f64 = 130.0;

pub const MIN_ZOOM: f64 = 0.35;
pub const MAX_ZOOM: f64 = 3.0;
pub const FIT_PAD: f64 = 24.0;
pub const FIT_MIN_ZOOM: f64 = 0.35;
pub const FIT_MAX_ZOOM: f64 = 2.0;

pub const DEFAULT_WIDTH: f64 = 960.0;
pub const DEFAULT_HEIGHT: f64 = 560.0;

const EARLY_STOP_DISPLACEMENT: f64 = 0.3;
const INCREMENTAL_NEIGHBOR_RADIUS: f64 = 80.0;
const INCREMENTAL_ORPHAN_RADIUS: f64 = 140.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub zoom: f64,
    pub pan_x: f64,
    pub pan_y: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BBox {
    pub min_x: f64,
    pub max_x: f64,
    pub min_y: f64,
    pub max_y: f64,
}

/// 包围盒（世界坐标）：计入节点半径与下方标签宽度。
pub fn bounding_box(nodes: &[GraphNode]) -> Option<BBox> {
    if nodes.is_empty() {
        return None;
    }
    let mut bbox = BBox {
        min_x: f64::MAX,
        max_x: f64::MIN,
        min_y: f64::MAX,
        max_y: f64::MIN,
    };
    for node in nodes {
        let label_chars = display_label(node).chars().count() as f64;
        let label_w = 13.0 * label_chars + 8.0;
        let half_w = node.radius.max(label_w / 2.0);
        bbox.min_x = bbox.min_x.min(node.x - half_w);
        bbox.max_x = bbox.max_x.max(node.x + half_w);
        bbox.min_y = bbox.min_y.min(node.y - (node.radius + 4.0));
        bbox.max_y = bbox.max_y.max(node.y + node.radius + 8.0 + 16.0);
    }
    Some(bbox)
}

/// 适配视口：返回 zoom / pan，使包围盒（含标签）落在 `[PAD, W-PAD] × [PAD, H-PAD]` 内。
pub fn fit_view(nodes: &[GraphNode], viewport_w: f64, viewport_h: f64) -> Fit {
    if nodes.is_empty() {
        return Fit { zoom: 1.0, pan_x: 0.0, pan_y: 0.0 };
    }
    if nodes.len() == 1 {
        let node = &nodes[0];
        return Fit {
            zoom: 1.0,
            pan_x: viewport_w / 2.0 - node.x,
            pan_y: viewport_h / 2.0 - node.y,
        };
    }
    let Some(bbox) = bounding_box(nodes) else {
        return Fit { zoom: 1.0, pan_x: 0.0, pan_y: 0.0 };
    };
    let bw = (bbox.max_x - bbox.min_x).max(1.0);
    let bh = (bbox.max_y - bbox.min_y).max(1.0);
    let avail_w = (viewport_w - 2.0 * FIT_PAD).max(1.0);
    let avail_h = (viewport_h - 2.0 * FIT_PAD).max(1.0);
    let zoom = (avail_w / bw).min(avail_h / bh).clamp(FIT_MIN_ZOOM, FIT_MAX_ZOOM);
    let cx = (bbox.min_x + bbox.max_x) / 2.0;
    let cy = (bbox.min_y + bbox.max_y) / 2.0;
    Fit {
        zoom,
        pan_x: viewport_w / 2.0 - zoom * cx,
        pan_y: viewport_h / 2.0 - zoom * cy,
    }
}

/// 确定性初始位置：圆环（`n = 1` 在原点；`R = max(160, 18n)`，从正上方起）。
pub fn init_positions(nodes: &mut [GraphNode]) {
    let n = nodes.len();
    for node in nodes.iter_mut() {
        node.vx = 0.0;
        node.vy = 0.0;
    }
    if n == 0 {
        return;
    }
    if n == 1 {
        nodes[0].x = 0.0;
        nodes[0].y = 0.0;
        return;
    }
    let radius = (18.0 * n as f64).max(160.0);
    for (index, node) in nodes.iter_mut().enumerate() {
        let angle = -std::f64::consts::FRAC_PI_2
            + std::f64::consts::TAU * (index as f64) / (n as f64);
        node.x = radius * angle.cos();
        node.y = radius * angle.sin();
    }
}

fn collision_pass(nodes: &mut [GraphNode], pinned: &[bool]) {
    let n = nodes.len();
    for i in 0..n {
        for j in (i + 1)..n {
            if pinned[i] && pinned[j] {
                continue;
            }
            let dx = nodes[j].x - nodes[i].x;
            let dy = nodes[j].y - nodes[i].y;
            let min_dist = nodes[i].radius + nodes[j].radius + COLLISION_PAD;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist >= min_dist {
                continue;
            }
            let (ux, uy) = if dist < 0.01 {
                if i < j {
                    (1.0, 0.0)
                } else {
                    (-1.0, 0.0)
                }
            } else {
                (dx / dist, dy / dist)
            };
            let overlap = min_dist - dist;
            match (pinned[i], pinned[j]) {
                (false, false) => {
                    let half = overlap / 2.0;
                    nodes[i].x -= ux * half;
                    nodes[i].y -= uy * half;
                    nodes[j].x += ux * half;
                    nodes[j].y += uy * half;
                }
                (false, true) => {
                    nodes[i].x -= ux * overlap;
                    nodes[i].y -= uy * overlap;
                }
                (true, false) => {
                    nodes[j].x += ux * overlap;
                    nodes[j].y += uy * overlap;
                }
                _ => {}
            }
        }
    }
}

/// 单步迭代：斥力 → 弹簧 → 向心 → 阻尼/限速/积分 → 碰撞分离（2 遍）。
/// `pinned` 节点不积分、不被碰撞推动（增量阶段钉住旧节点）。返回整步最大位移。
fn simulate_step(nodes: &mut [GraphNode], edges: &[GraphEdge], pinned: &[bool]) -> f64 {
    let n = nodes.len();

    // 斥力
    for i in 0..n {
        for j in (i + 1)..n {
            if pinned[i] && pinned[j] {
                continue;
            }
            let mut dx = nodes[j].x - nodes[i].x;
            let mut dy = nodes[j].y - nodes[i].y;
            let dist2_raw = dx * dx + dy * dy;
            let dist = dist2_raw.sqrt();
            if dist < 0.01 {
                if i < j {
                    dx = 1.0;
                    dy = 0.0;
                } else {
                    dx = -1.0;
                    dy = 0.0;
                }
            } else {
                dx /= dist;
                dy /= dist;
            }
            let force = (REPULSION / dist2_raw.max(400.0)).min(24.0);
            let fx = dx * force;
            let fy = dy * force;
            if !pinned[i] {
                nodes[i].vx -= fx;
                nodes[i].vy -= fy;
            }
            if !pinned[j] {
                nodes[j].vx += fx;
                nodes[j].vy += fy;
            }
        }
    }

    // 弹簧
    for edge in edges {
        let (si, ti) = (edge.source, edge.target);
        if si == ti || si >= n || ti >= n {
            continue;
        }
        if pinned[si] && pinned[ti] {
            continue;
        }
        let dx = nodes[ti].x - nodes[si].x;
        let dy = nodes[ti].y - nodes[si].y;
        let dist = (dx * dx + dy * dy).sqrt();
        let (ux, uy) = if dist < 0.01 {
            (1.0, 0.0)
        } else {
            (dx / dist, dy / dist)
        };
        let rest = REST_BASE + nodes[si].radius + nodes[ti].radius;
        let force = (dist - rest) * SPRING;
        let fx = ux * force;
        let fy = uy * force;
        if !pinned[si] {
            nodes[si].vx += fx;
            nodes[si].vy += fy;
        }
        if !pinned[ti] {
            nodes[ti].vx -= fx;
            nodes[ti].vy -= fy;
        }
    }

    // 向心、阻尼、限速、积分
    let mut max_disp = 0.0f64;
    for i in 0..n {
        if pinned[i] {
            continue;
        }
        let x = nodes[i].x;
        let y = nodes[i].y;
        let mut vx = nodes[i].vx - x * CENTER;
        let mut vy = nodes[i].vy - y * CENTER;
        vx *= DAMPING;
        vy *= DAMPING;
        let speed = (vx * vx + vy * vy).sqrt();
        if speed > MAX_SPEED {
            let scale = MAX_SPEED / speed;
            vx *= scale;
            vy *= scale;
        }
        nodes[i].vx = vx;
        nodes[i].vy = vy;
        nodes[i].x = x + vx;
        nodes[i].y = y + vy;
        let disp = (vx * vx + vy * vy).sqrt();
        if disp > max_disp {
            max_disp = disp;
        }
    }

    for _ in 0..COLLISION_PASSES {
        collision_pass(nodes, pinned);
    }
    max_disp
}

/// 全量布局：确定性圆环初始位置 + 最多 `ITER_FULL` 轮迭代（整步最大位移 < 0.3 提前结束）
/// + 最后补 2 遍碰撞分离。会覆盖节点位置与速度。
pub fn simulate_full(nodes: &mut [GraphNode], edges: &[GraphEdge]) {
    init_positions(nodes);
    let pinned = vec![false; nodes.len()];
    for _ in 0..ITER_FULL {
        let max_disp = simulate_step(nodes, edges, &pinned);
        if max_disp < EARLY_STOP_DISPLACEMENT {
            break;
        }
    }
    for _ in 0..COLLISION_PASSES {
        collision_pass(nodes, &pinned);
    }
}

/// 增量落位（不含模拟）：旧节点位置不动；新节点放在旧邻居质心（无旧邻居则全部旧节点质心）
/// 周围半径 80（无邻居 140）的圆上，按组内顺序均匀分布。
fn place_new_nodes(nodes: &mut [GraphNode], edges: &[GraphEdge], pinned: &[bool]) {
    let old_indices: Vec<usize> = pinned
        .iter()
        .enumerate()
        .filter_map(|(index, is_pinned)| is_pinned.then_some(index))
        .collect();
    if old_indices.is_empty() {
        return;
    }
    let old_centroid = {
        let mut sx = 0.0;
        let mut sy = 0.0;
        for &index in &old_indices {
            sx += nodes[index].x;
            sy += nodes[index].y;
        }
        let count = old_indices.len() as f64;
        (sx / count, sy / count)
    };

    // 组键：Some(旧邻居下标列表) 或 None（无旧邻居）；BTreeMap 保证确定性。
    let mut groups: BTreeMap<Option<Vec<usize>>, Vec<usize>> = BTreeMap::new();
    for index in 0..nodes.len() {
        if pinned[index] {
            continue;
        }
        let mut neighbors: Vec<usize> = Vec::new();
        for edge in edges {
            if edge.source == index && edge.target < pinned.len() && pinned[edge.target] {
                neighbors.push(edge.target);
            } else if edge.target == index && edge.source < pinned.len() && pinned[edge.source] {
                neighbors.push(edge.source);
            }
        }
        neighbors.sort_unstable();
        neighbors.dedup();
        let key = if neighbors.is_empty() { None } else { Some(neighbors) };
        groups.entry(key).or_default().push(index);
    }

    for (key, members) in groups {
        let (centroid, radius) = match &key {
            Some(neighbors) => {
                let mut sx = 0.0;
                let mut sy = 0.0;
                for &neighbor in neighbors {
                    sx += nodes[neighbor].x;
                    sy += nodes[neighbor].y;
                }
                let count = neighbors.len() as f64;
                ((sx / count, sy / count), INCREMENTAL_NEIGHBOR_RADIUS)
            }
            None => (old_centroid, INCREMENTAL_ORPHAN_RADIUS),
        };
        let m = members.len() as f64;
        for (j, &index) in members.iter().enumerate() {
            let angle = std::f64::consts::TAU * (j as f64) / m;
            nodes[index].x = centroid.0 + radius * angle.cos();
            nodes[index].y = centroid.1 + radius * angle.sin();
            nodes[index].vx = 0.0;
            nodes[index].vy = 0.0;
        }
    }
}

/// 增量模拟：`pinned` 节点（旧节点）位置/速度保持不动；只对新节点积分与碰撞推动。
pub fn simulate_incremental(nodes: &mut [GraphNode], edges: &[GraphEdge], pinned: &[bool]) {
    for _ in 0..ITER_INCREMENTAL {
        simulate_step(nodes, edges, pinned);
    }
    for _ in 0..COLLISION_PASSES {
        collision_pass(nodes, pinned);
    }
}

/// 数据刷新后的增量布局：旧节点（`old_keys` 中的键）位置一像素不动，新节点靠邻居落位。
/// 旧节点位置需已由调用方保留在 `nodes` 中。
pub fn layout_incremental(nodes: &mut [GraphNode], edges: &[GraphEdge], old_keys: &HashSet<NodeKey>) {
    if old_keys.is_empty() || nodes.is_empty() {
        simulate_full(nodes, edges);
        return;
    }
    let pinned: Vec<bool> = nodes.iter().map(|node| old_keys.contains(&node.key)).collect();
    if !pinned.iter().any(|is_pinned| *is_pinned) {
        simulate_full(nodes, edges);
        return;
    }
    place_new_nodes(nodes, edges, &pinned);
    simulate_incremental(nodes, edges, &pinned);
}

/// 屏幕（SVG 像素）→ 世界坐标：`world = (screen - pan) / zoom`。
pub fn screen_to_world(screen_x: f64, screen_y: f64, pan_x: f64, pan_y: f64, zoom: f64) -> (f64, f64) {
    ((screen_x - pan_x) / zoom, (screen_y - pan_y) / zoom)
}

/// 以任意光标为锚点设置 zoom：光标下的世界坐标保持不变；zoom 夹在 `[MIN_ZOOM, MAX_ZOOM]`。
pub fn zoom_at(
    zoom: f64,
    pan_x: f64,
    pan_y: f64,
    cursor_x: f64,
    cursor_y: f64,
    new_zoom: f64,
) -> (f64, f64, f64) {
    let target = new_zoom.clamp(MIN_ZOOM, MAX_ZOOM);
    if (target - zoom).abs() < f64::EPSILON {
        return (zoom, pan_x, pan_y);
    }
    let (world_x, world_y) = screen_to_world(cursor_x, cursor_y, pan_x, pan_y, zoom);
    (target, cursor_x - target * world_x, cursor_y - target * world_y)
}

/// 按倍率缩放（滚轮 1.1 / 0.9；按钮 ×1.2 / ÷1.2），以光标为锚点。
pub fn zoom_by_factor(
    zoom: f64,
    pan_x: f64,
    pan_y: f64,
    cursor_x: f64,
    cursor_y: f64,
    factor: f64,
) -> (f64, f64, f64) {
    zoom_at(zoom, pan_x, pan_y, cursor_x, cursor_y, zoom * factor)
}

/// 按钮缩放：以视口中心为锚点。
pub fn zoom_button(
    zoom: f64,
    pan_x: f64,
    pan_y: f64,
    viewport_w: f64,
    viewport_h: f64,
    factor: f64,
) -> (f64, f64, f64) {
    zoom_by_factor(zoom, pan_x, pan_y, viewport_w / 2.0, viewport_h / 2.0, factor)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::graph::model::{EdgeKind, NodeKey};

    fn node(id: &str, radius: f64, x: f64, y: f64) -> GraphNode {
        GraphNode {
            key: NodeKey::character(id),
            label: format!("角色{id}"),
            role: None,
            item_type: None,
            world: None,
            aliases: Vec::new(),
            bio: None,
            description: None,
            tags: Vec::new(),
            current_holders: Vec::new(),
            holder_history: Vec::new(),
            radius,
            degree: 0,
            x,
            y,
            vx: 0.0,
            vy: 0.0,
        }
    }

    fn edge(id: &str, source: usize, target: usize) -> GraphEdge {
        GraphEdge {
            id: id.to_string(),
            source,
            target,
            kind: EdgeKind::CharacterRelation,
            label: "关系".to_string(),
            rel_type: "关系".to_string(),
            directed: true,
            description: None,
            chapter_id: None,
            chapter: None,
            dashed: false,
            parallel_index: 0,
            parallel_count: 1,
        }
    }

    fn fixture(n: usize) -> (Vec<GraphNode>, Vec<GraphEdge>) {
        let nodes: Vec<GraphNode> = (0..n)
            .map(|i| node(&format!("n{i:02}"), 12.0 + (i % 5) as f64, 0.0, 0.0))
            .collect();
        let mut edges = Vec::new();
        for i in 0..n {
            if i + 1 < n {
                edges.push(edge(&format!("e{i:02}a"), i, i + 1));
            }
            if n >= 4 && i + 2 < n && i % 2 == 0 {
                edges.push(edge(&format!("e{i:02}b"), i, i + 2));
            }
        }
        (nodes, edges)
    }

    fn assert_all_finite(nodes: &[GraphNode]) {
        for node in nodes {
            assert!(node.x.is_finite(), "x not finite: {}", node.x);
            assert!(node.y.is_finite(), "y not finite: {}", node.y);
            assert!(node.vx.is_finite(), "vx not finite: {}", node.vx);
            assert!(node.vy.is_finite(), "vy not finite: {}", node.vy);
        }
    }

    fn assert_no_overlap(nodes: &[GraphNode]) {
        for i in 0..nodes.len() {
            for j in (i + 1)..nodes.len() {
                let dx = nodes[j].x - nodes[i].x;
                let dy = nodes[j].y - nodes[i].y;
                let dist = (dx * dx + dy * dy).sqrt();
                let min_dist = nodes[i].radius + nodes[j].radius + COLLISION_PAD - 0.5;
                assert!(
                    dist >= min_dist,
                    "nodes {i} and {j} overlap: dist={dist}, min={min_dist}"
                );
            }
        }
    }

    // M11：布局确定性 + 有限值。
    #[test]
    fn full_layout_is_deterministic_and_finite() {
        let (mut nodes_a, edges_a) = fixture(18);
        let (mut nodes_b, edges_b) = fixture(18);
        simulate_full(&mut nodes_a, &edges_a);
        simulate_full(&mut nodes_b, &edges_b);
        assert_eq!(nodes_a, nodes_b);
        assert_all_finite(&nodes_a);

        // 空图 / 单节点。
        let mut empty: Vec<GraphNode> = Vec::new();
        simulate_full(&mut empty, &[]);
        assert!(empty.is_empty());
        let mut single = vec![node("solo", 14.0, 99.0, -50.0)];
        simulate_full(&mut single, &[]);
        assert_eq!((single[0].x, single[0].y), (0.0, 0.0));
        assert_all_finite(&single);
    }

    // M12：n ≤ 30 夹具布局后无重叠。
    #[test]
    fn full_layout_separates_collisions() {
        for n in [2usize, 5, 12, 30] {
            let (mut nodes, edges) = fixture(n);
            simulate_full(&mut nodes, &edges);
            assert_all_finite(&nodes);
            assert_no_overlap(&nodes);
        }
    }

    // 初始位置：圆环、确定性。
    #[test]
    fn init_positions_on_ring() {
        let mut nodes = vec![node("a", 10.0, 0.0, 0.0), node("b", 10.0, 0.0, 0.0), node("c", 10.0, 0.0, 0.0)];
        init_positions(&mut nodes);
        let r = 160.0;
        assert!((nodes[0].x - 0.0).abs() < 1e-9);
        assert!((nodes[0].y + r).abs() < 1e-9);
        for node in &nodes {
            let dist = (node.x * node.x + node.y * node.y).sqrt();
            assert!((dist - r).abs() < 1e-6);
        }
    }

    // M13：增量：旧节点位置不变；新节点靠邻居落位且不与旧节点重叠。
    #[test]
    fn incremental_keeps_old_positions_and_places_new() {
        let mut nodes = vec![
            node("old1", 14.0, 0.0, 0.0),
            node("old2", 14.0, 300.0, 0.0),
            node("new1", 14.0, 0.0, 0.0),
            node("new2", 14.0, 0.0, 0.0),
        ];
        let edges = vec![edge("e1", 0, 2), edge("e2", 2, 3)];
        let old_keys: HashSet<NodeKey> = [NodeKey::character("old1"), NodeKey::character("old2")]
            .into_iter()
            .collect();
        let before = ((nodes[0].x, nodes[0].y), (nodes[1].x, nodes[1].y));
        layout_incremental(&mut nodes, &edges, &old_keys);
        assert_eq!(((nodes[0].x, nodes[0].y), (nodes[1].x, nodes[1].y)), before);
        assert_all_finite(&nodes);
        // 旧节点未被推动：新节点与旧节点不重叠。
        for new_index in [2usize, 3] {
            for old_index in [0usize, 1] {
                let dx = nodes[new_index].x - nodes[old_index].x;
                let dy = nodes[new_index].y - nodes[old_index].y;
                let dist = (dx * dx + dy * dy).sqrt();
                assert!(
                    dist >= nodes[new_index].radius + nodes[old_index].radius + COLLISION_PAD - 0.5,
                    "new {new_index} overlaps old {old_index}: {dist}"
                );
            }
        }
        // new1 挂在 old1 上：落在 old1 附近（不跑到另一侧 old2）。
        let d1 = ((nodes[2].x - 0.0).powi(2) + (nodes[2].y - 0.0).powi(2)).sqrt();
        assert!(d1 < 240.0, "new1 too far from its neighbor: {d1}");
    }

    // 增量落位初始半径：有旧邻居 80、无旧邻居 140。
    #[test]
    fn new_node_initial_placement_radii() {
        let mut nodes = vec![
            node("old", 14.0, 0.0, 0.0),
            node("near", 14.0, 0.0, 0.0),
            node("orphan", 14.0, 0.0, 0.0),
        ];
        let edges = vec![edge("e", 0, 1)];
        let pinned = vec![true, false, false];
        place_new_nodes(&mut nodes, &edges, &pinned);
        let near_dist = (nodes[1].x * nodes[1].x + nodes[1].y * nodes[1].y).sqrt();
        let orphan_dist = (nodes[2].x * nodes[2].x + nodes[2].y * nodes[2].y).sqrt();
        assert!((near_dist - 80.0).abs() < 1e-6, "near_dist={near_dist}");
        assert!((orphan_dist - 140.0).abs() < 1e-6, "orphan_dist={orphan_dist}");
    }

    // M14：fit 后包围盒（含标签）落在 padding 内；单节点 zoom=1；空图默认。
    #[test]
    fn fit_view_keeps_bbox_inside_padding() {
        let (mut nodes, edges) = fixture(15);
        simulate_full(&mut nodes, &edges);
        let (w, h) = (960.0, 560.0);
        let fit = fit_view(&nodes, w, h);
        assert!(fit.zoom >= FIT_MIN_ZOOM && fit.zoom <= FIT_MAX_ZOOM);
        let bbox = bounding_box(&nodes).unwrap();
        let min_x = fit.pan_x + fit.zoom * bbox.min_x;
        let max_x = fit.pan_x + fit.zoom * bbox.max_x;
        let min_y = fit.pan_y + fit.zoom * bbox.min_y;
        let max_y = fit.pan_y + fit.zoom * bbox.max_y;
        assert!(min_x >= FIT_PAD - 0.01, "min_x={min_x}");
        assert!(max_x <= w - FIT_PAD + 0.01, "max_x={max_x}");
        assert!(min_y >= FIT_PAD - 0.01, "min_y={min_y}");
        assert!(max_y <= h - FIT_PAD + 0.01, "max_y={max_y}");

        let single = vec![node("solo", 14.0, 123.0, -45.0)];
        let fit = fit_view(&single, w, h);
        assert_eq!(fit.zoom, 1.0);
        assert!((fit.pan_x + 123.0 - w / 2.0).abs() < 1e-9);
        assert!((fit.pan_y - 45.0 - h / 2.0).abs() < 1e-9);

        let fit = fit_view(&[], w, h);
        assert_eq!(fit, Fit { zoom: 1.0, pan_x: 0.0, pan_y: 0.0 });
    }

    // M15：缩放锚点、按钮中心锚点、clamp。
    #[test]
    fn zoom_anchor_and_clamp() {
        let (zoom, pan_x, pan_y) = (1.2, 40.0, -25.0);
        let (cursor_x, cursor_y) = (300.0, 200.0);
        let (before_wx, before_wy) = screen_to_world(cursor_x, cursor_y, pan_x, pan_y, zoom);
        let (next_zoom, next_pan_x, next_pan_y) =
            zoom_by_factor(zoom, pan_x, pan_y, cursor_x, cursor_y, 1.1);
        assert!((next_zoom - 1.32).abs() < 1e-9);
        let (after_wx, after_wy) = screen_to_world(cursor_x, cursor_y, next_pan_x, next_pan_y, next_zoom);
        assert!((before_wx - after_wx).abs() < 1e-9);
        assert!((before_wy - after_wy).abs() < 1e-9);

        // 按钮：视口中心锚点。
        let (w, h) = (960.0, 560.0);
        let (before_cx, before_cy) = screen_to_world(w / 2.0, h / 2.0, pan_x, pan_y, zoom);
        let (z2, px2, py2) = zoom_button(zoom, pan_x, pan_y, w, h, 1.2);
        let (after_cx, after_cy) = screen_to_world(w / 2.0, h / 2.0, px2, py2, z2);
        assert!((before_cx - after_cx).abs() < 1e-9);
        assert!((before_cy - after_cy).abs() < 1e-9);

        // clamp。
        let (z, _, _) = zoom_by_factor(3.0, 0.0, 0.0, 100.0, 100.0, 1.1);
        assert_eq!(z, MAX_ZOOM);
        let (z, _, _) = zoom_by_factor(0.35, 0.0, 0.0, 100.0, 100.0, 0.9);
        assert_eq!(z, MIN_ZOOM);
        let (z, px, py) = zoom_by_factor(MAX_ZOOM, 10.0, 20.0, 100.0, 100.0, 1.1);
        assert_eq!((z, px, py), (MAX_ZOOM, 10.0, 20.0));
    }
}
