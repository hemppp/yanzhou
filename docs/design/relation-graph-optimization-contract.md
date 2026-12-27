# 关系图谱优化契约（三视图：角色关系 / 物品流转 / 地点关联）

> **状态**：已实施（2026-12-26；web-rs 前端已落地，QA UI 验收 A1–A15 15/15、76/76 断言通过）
> **这份文档是什么**：`apps/web-rs/src/features/graph/` 关系图谱改造的**唯一执行口径**——三视图数据映射、边/方向/多关系规则、布局算法、视觉规范、交互与详情、空态、验收矩阵、已知限制。
> **这份文档不是什么**：不是实现代码；不是后端 API 契约（后端不改，沿用现有接口）。
>
> 关联：[优化简报](../../.tmp/graph-optimization-brief.md) · [视觉身份规范](yanzhou-visual-identity.md) · [章节删除影响契约](chapter-deletion-impact-contract.md)（§10 已知限制：伏笔/事件仍按章节 order；角色/物品/地点章节引用已 ID 化） · 旧 React 参考：`apps/plugins/manual/workbench/web/knowledge/{RelationGraph,ItemGraph,LocationGraph}.tsx`（只参考业务口径，不移植框架）
>
> 范围：`apps/web-rs/src/features/graph/`（`mod.rs` 拆分）、`apps/web-rs/styles/web-rs.css`（新增 `.yz-graph-*`）。**不改后端、不引新依赖（不引 d3 / xyflow / three）、不加写操作、不 commit / push / 打包。**

---

## 0. 结论摘要

1. **三视图共享一块画布**：`角色关系` / `物品流转` / `地点关联`（`role="tablist"`，Tab 带计数），三视图各自构图、各自布局状态、各自详情，互不串数据；`pub fn RelationGraphPanel(project_id: String)` 签名不变。
2. **数据只读、只用现有三个列表接口**：`GET /api/characters/projects/{id}`、`/api/items/projects/{id}`、`/api/locations/projects/{id}`。不新增接口、不请求章节列表。
3. **角色关系**：节点 = 全部角色；**每条关系一条边**（同一对多关系用并行弧线分开），保留方向、类型、说明、章节；镜像重复按「规范化方向」去重，未知 target 与自环忽略。
4. **物品流转**：节点 = 全部物品 + 出现在 `currentHolders` / `holders` 中的角色；边 = 当前持有（角色 → 物品，实线箭头，标「持有」）+ 物品间关系（配对/包含/部件/对立/变形/关联）；**不画旧版「同属」派生边**；`holders` 流转史在详情展示。
5. **地点关联**：节点 = 全部地点 + `relations` 里 `targetKind=character` 的角色；**只画显式 `relations`**，绝不做章节共现推断；`nearby` 无箭头；`located_in` 指向角色时边方向为「角色 → 地点」（读作「角色 位于 地点」）。
6. **布局**：确定性（无随机数）；斥力 + 弹簧 + 向心 + **碰撞分离**；初始/重置自动 fit（包围盒计入标签宽度）；刷新保留旧节点位置、新节点靠邻居落位；不再硬夹 40px 边界；缩放/平移/拖拽语义固定（见 §5.6）。
7. **视觉**：实体类型用**形状 + 语义 token** 区分——角色 = 圆（石青/墨阶按定位）、物品 = 圆角方形（赭石）、地点 = 菱形（石绿）；**全图无朱砂、无彩虹色、无字面色值**；节点名 13px、边标签 12px，**屏幕定字号（反向缩放，不随 zoom 缩小）**；边标签默认收起，悬停/选中/聚焦或视图边数 ≤ 6 时显示。
8. **工具栏**：标题 + 「N 个节点 · M 条关系」+ Tab；搜索（名字/别名/物品标签，命中环 + 结果列表 + 回车选中并居中）；`适配` / `重置布局` / `－ 100% ＋`；图例按当前视图切换。
9. **详情侧栏**：宽屏（≥ 900px）画布右侧 288px，窄屏画布下方；节点与边均可点选，边详情含「同一对节点的全部关系」；宽屏常驻占位「点选节点或关系查看详情」，点击空白 / `Esc` / 「清除选择」清除。
10. **刷新**：`nm:entities-changed` 按 `detail.kind`（characters / items / locations）刷新对应资源（无 kind 刷新全部），事件刷新走 `api_get_fresh`；内容签名不变则不动布局；选中/悬停/搜索态在数据刷新、Tab 切换、项目切换后按 §7.6 清理。
11. **已知限制不扩大**：伏笔/事件仍按章节 order 的遗留字段不解析标题、不修数据；物品/地点关系的章节锚点已按 `chapterId` 投影（未命中显示「章节已删除」）；不导出图片、不拖拽建边/删边（写操作仍在资料面板）。
12. **与简报的 13 处口径细化**见 §12，前端/QA 按本契约执行。

---

## 1. 现状与问题（基线 893b75b 后的工作区）

| # | 现状（`features/graph/mod.rs`，915 行单文件） | 问题 | 本契约处置 |
|---|---|---|---|
| 1 | 只读、只画角色（`/characters/projects/{id}`） | 物品、地点完全没上图 | §4 三视图 |
| 2 | 边按无序角色对聚合，多关系拼成「师徒 / 宿敌」 | 方向、说明、章节、单条关系身份全丢，无法点选单条 | §4.1 / §4.5 每条关系一条边 + 并行弧线 |
| 3 | 固定 `900×560` viewBox，初始圆环 + 220 次迭代，无碰撞 | 首屏常裁边或过小；标签重叠；拖拽被 `clamp(40, W-40)` 夹住 | §5 自适应视口 + 碰撞 + 去边界夹取 |
| 4 | 边标签常显；选中/悬停 1 跳高亮；详情是画布下一行纯文本 | 视觉噪声大；详情信息量不足 | §6.3 标签收起；§7.4 侧栏详情 |
| 5 | 无搜索、无筛选、无图例区分实体类型；按钮裸边框默认样式；无键盘遍历（仅节点 tabindex） | 找不到人、读不懂图、键盘不可用 | §6.5 / §7.2 / §7.3 |
| 6 | 监听 `nm:entities-changed` 只认 `characters`；`signature` 只看 id/name/role/relations | 物品/地点变更不刷新；改名/改定位会刷新但丢别名/简介 | §7.6 按 kind 刷新 + 全量签名 |
| 7 | 固定 `marker id="nm-graph-arrow"` | 同屏多实例会冲突 | §6.3 说明（当前单实例挂载，保留固定 id 即可） |
| 8 | 旧 React 版（参考）三 Tab，角色图并入持有物品、物品图有「同属」弱边、地点图只画显式关系 | 口径混合、节点类型用色相区分 | §4 明确取舍，见 §12 |

---

## 2. 总体结构与模块

### 2.1 面板结构

```text
RelationGraphPanel(project_id)
├─ 头部：h2「关系图谱」 + 「N 个节点 · M 条关系」（当前视图） + Tab 栏（带计数）
├─ 工具栏：搜索框（+ 结果列表） | 适配 · 重置布局 · － 100% ＋
├─ 图例（当前视图）
└─ 主体（宽屏两列 / 窄屏上下）
   ├─ 画布卡片（SVG，当前视图）
   └─ 详情侧栏（占位 / 节点详情 / 边详情）
```

- 三视图枚举：`GraphView { Characters, Items, Locations }`；默认 `Characters`。
- 每个视图维护自己的 `ViewState`（节点/边/位置/zoom/pan/是否已 fit/是否被用户手动移动过）；切换 Tab 保留该视图的布局与缩放，**清除选中、悬停、搜索词**。
- 详情侧栏与当前视图联动：选中态是**单一选择**（`None | Node(NodeKey) | Edge(edge_id)`），切 Tab 清空。

### 2.2 数据加载

| 资源 | 路径 | 说明 |
|---|---|---|
| 角色 | `GET /api/characters/projects/{id}` | 每次请求前 `set_current_project_id(Some(pid))` |
| 物品 | `GET /api/items/projects/{id}` | 同上 |
| 地点 | `GET /api/locations/projects/{id}` | 同上 |

- 首次加载：`api_get`（走 30s 缓存）；**`nm:entities-changed` 触发的刷新：`api_get_fresh`**（不读不写缓存，防止别处写入后拿到旧图）。
- 三个资源各自独立加载/错误/重试（一个失败不影响其它 Tab）；进入面板即并行拉取三个列表（Tab 计数需要）。
- 内容签名：对反序列化后的列表取规范化 JSON 字符串（字段顺序固定），与上次相同则跳过重建（保留位置、缩放、选中）。
- 加载完成后 `set_current_project_id` 已设置；请求失败时保留上一次成功数据还是显示错误？——**显示错误态（ErrorBanner + 「重试」按钮）**，不保留旧图，避免误以为数据是最新的。

### 2.3 模块拆分（建议，签名约束）

| 文件 | 职责 | 约束 |
|---|---|---|
| `graph/mod.rs` | `RelationGraphPanel`、Tab、资源、`nm:entities-changed`、工具栏、详情外壳、事件处理 | 保持 `pub fn RelationGraphPanel(project_id: String) -> impl IntoView` |
| `graph/model.rs` | DTO（`Character`/`Item`/`Location` 及关系结构）、`GraphView`、`NodeKey`、`GraphNode`、`GraphEdge`、`EdgeKind`、三个 `build_*_graph`、标签/读法/章节文案/搜索/`effective_current_holders`/签名 | **纯函数**，不碰 DOM，配 `#[cfg(test)]` 单测 |
| `graph/layout.rs` | 初始位置、`simulate`（斥力/弹簧/向心/碰撞）、增量落位、`fit_view`、包围盒 | **纯函数**、确定性，配单测 |
| `graph/view.rs`（或 `render.rs`） | SVG 渲染（节点/边/标签/图例）、详情侧栏渲染、拖拽 DOM 快更新 | 只用现有 leptos / web-sys / js-sys |
| `styles/web-rs.css` | `.yz-graph-*` 样式（可配合现有 tailwind 工具类） | 颜色/字号只走 token |

不新增 crate / npm 依赖；不改 `pages/project.rs`（`"relationGraph"` 挂载点与 `<div class="p-4">` 不动）。

---

## 3. 数据源与字段契约

后端已实现「章节引用 ID 化」（见 `chapter-deletion-impact-contract.md`），响应字段如下（camelCase）。**本章只列图谱用到的字段**；所有 `chapter` 字段都可能为：数字（活跃章节序）、`null`（有 `chapterId` 但章节不在活跃列表，如已删/回收站）、缺失（无锚点或旧数据只有数字）。

### 3.1 角色（`Character`）

| 字段 | 类型 | 用途 |
|---|---|---|
| `id` | string | 节点键 |
| `name` | string | 节点名（trim 后空 → 「未命名」） |
| `aliases` | string[] | 搜索、详情「别名」 |
| `role` | string? | `protagonist` / `femaleLead` / `supporting` / `minor` / 其它/空 → 未设定；决定节点墨阶与基础半径 |
| `backstory` / `personality` / `appearance` | string? | 详情「简介」：取第一个非空（顺序 backstory → personality → appearance），超 120 字截断加「…」 |
| `relations[]` | 对象数组 | **构图唯一来源**（`backRelations` 是后端只读镜像，**不参与构图**） |
| `relations[].targetId` | string | 目标角色 id |
| `relations[].type` | string | 关系类型（自由文本，trim；空 → 显示「关系」） |
| `relations[].direction` | `from` \| `to` \| `mutual` | `from`：owner → target；`to`：target → owner；`mutual`：互向（缺省/非法值按 `mutual`） |
| `relations[].description` | string? | 详情「说明」 |
| `relations[].chapterId` | string? | 章节锚点（规范化字段） |
| `relations[].chapter` | number \| null \| 缺失 | 活跃章节序（后端投影） |

### 3.2 物品（`Item`）

| 字段 | 类型 | 用途 |
|---|---|---|
| `id` / `name` | string | 节点键 / 节点名 |
| `type` | string? | 详情「类型」：`weapon 武器 / armor 防具 / clothing 衣物 / treasure 宝物 / token 信物 / artifact 法器 / medicine 药物 / potion 丹药 / book 书籍 / scroll 卷轴 / document 文书 / key 钥匙 / gem 宝石 / vehicle 载具 / tool 工具 / food 食物 / plant 植物 / animal 动物 / prop 道具 / other 其他`；未知 → 原文；空 → 「未分类」 |
| `description` | string? | 详情「描述」 |
| `tags` | string[] | 搜索 |
| `currentHolders` | string[]（角色 id） | 当前持有者（**非空时以此为准**） |
| `holders[]` | 对象数组 | 流转史：`{ characterId, action: gained\|lost\|transferred\|held, chapterId?, chapter? }` |
| `relations[]` | 对象数组 | 物品间关系：`{ targetItemId, type, description?, chapter? }` |
| `chapters[]` | string[]（章节 id，旧数据可能混数字） | 图谱不使用 |

- **有效当前持有者** `effective_current_holders(item)`：
  1. `currentHolders` 过滤出存在于角色列表的 id，非空 → 直接用；
  2. 为空 → 按 `holders` 重放：按章节序排序（有 `chapter` 数字用数字，否则 `i64::MAX`，同键保持数组顺序；有 `chapterId` 无 `chapter` 视为 `i64::MAX`），`gained`/`transferred` 加入（去重），`lost` 移除，其余（`held`/未知）不改变；结果再过滤有效角色。
  - 与旧 React 的 `deriveCurrentHolders` 口径一致；真正「失去后为空」的场景重放结果也是空。
- 物品 `relations[].chapter` 是旧数字序（无 `chapterId`），按原样显示「第 N 章」，不解析标题。

### 3.3 地点（`Location`）

| 字段 | 类型 | 用途 |
|---|---|---|
| `id` / `name` | string | 节点键 / 节点名 |
| `world` | string? | 详情「世界」 |
| `description` | string? | 详情「描述」 |
| `relations[]` | 对象数组 | **构图唯一来源**：`{ targetId, targetKind: location\|character, type: located_in\|nearby\|routes_to\|related_to, description?, chapter? }` |
| `chapters[]` | 混合数组 | 图谱不使用（**不做共现推断**） |

### 3.4 通用规约

- **节点键** `NodeKey { kind: Character|Item|Location, id }`，DOM 属性 `data-node-key` = `char:{id}` / `item:{id}` / `loc:{id}`。
- **忽略规则**（三个视图通用）：未知 target（不在本项目对应列表）、自环（target == owner）、缺 `targetId`/`targetItemId` 或类型字段缺失的条目、非法 `targetKind`（非 location/character）——一律静默忽略，不报错、不占计数。
- **确定性**：节点按 `data-node-key` 字符串升序排列后再编号；边按 §4.5 的 id 字符串升序；一切遍历/排序不依赖 `HashMap` 迭代顺序。
- **文本截断**：节点显示名截 12 字符 + 「…」；详情里的说明截 60 字符 + 「…」；简介截 120 字符 + 「…」。截断按 Unicode 字符（`chars()`）计。
- **XSS**：所有名称/别名/说明只经文本节点渲染，禁止 `inner_html`。
- **只读**：图谱不发起任何 POST/PUT/DELETE，不做拖拽建边/删边。

---

## 4. 三视图构图口径

### 4.1 角色关系（`Characters`）

- **节点**：角色列表全部角色。
- **边**：遍历 `character.relations[]`（按角色节点序 → 数组顺序）：
  - 过滤：`targetId` 必须是本项目角色；`targetId == owner` 忽略。
  - 方向：`from` → 箭头 owner → target；`to` → 箭头 target → owner；`mutual` → 无箭头。**统一约定：`edge.source` 是箭头起点、`edge.target` 是箭头终点；无箭头边的 source/target 只用于定位标签。**
  - 去重（镜像重复）：规范对 `(lo, hi)` = 两个 id 的字典序；`canon_dir` 以 lo → hi 为基准：owner==lo 时 `from→lo_hi`、`to→hi_lo`、`mutual→mutual`；owner==hi 时相反。**去重键 = `crel:{lo}:{hi}:{type}:{canon_dir}`**（type 为 trim 后原文）。同键保留先出现的一条。
  - 边 id = 去重键。
- **同一对多关系**：不同 `type` 或不同方向的边 id 不同，全部保留，渲染为并行弧线（§6.3）。
- **边标签**：类型原文（空 → 「关系」）。

### 4.2 物品流转（`Items`）

- **节点**：
  - 全部物品（`item:{id}`）；
  - 角色节点（`char:{id}`）仅收「出现在 `effective_current_holders` 或 `holders[].characterId` 中、且存在于角色列表」的角色（按角色 id 排序）。
- **边**：
  1. **持有边**：对每个物品、每个有效当前持有者：`source = 角色`、`target = 物品`，有箭头（指向物品），实线，label「持有」，id = `hold:{char_id}:{item_id}`。
  2. **物品间关系**：遍历 `item.relations[]`（物品节点序 → 数组顺序），过滤 `targetItemId` 有效且 `!= owner`；去重键 = `irel:{lo}:{hi}:{type}`（无序对 + trim 后 type），保留先出现的一条；方向：
     - 对称类型 `paired_with / opposite_of / related_to`：无箭头；
     - 有向类型 `contains / part_of / transforms_into` 及未知类型：箭头 `source=owner → target=targetItemId`；
     - label：`paired_with 配对 / contains 包含 / part_of 部件 / opposite_of 对立 / transforms_into 变形 / related_to 关联`；未知类型显示原文（空 → 「关联」）。
- **不画**：旧 React 的「同属」（同持有者的物品两两连边）派生边——本轮不画；不画 `chapters` 共现；不画角色之间的角色关系。
- **详情流转史**：`holders[]` 按原数组顺序展示（不排序）：`章节 · 角色名 — 动作`；动作 `gained 获得 / lost 失去 / transferred 转移 / held 持有`，未知 → 「持有」；未知角色条目跳过。

### 4.3 地点关联（`Locations`）

- **节点**：
  - 全部地点（`loc:{id}`）；
  - 角色节点（`char:{id}`）仅收 `relations[]` 中 `targetKind=character` 且存在的角色（按 id 排序）。
- **边**：遍历 `location.relations[]`（地点节点序 → 数组顺序），只认显式关系：
  - 过滤：`targetKind=location` → target 必须是有效地点；`targetKind=character` → target 必须是有效角色（且该角色会入图）；`target == owner` 忽略；`type` 为空 → 显示「关联」。
  - 去重键（同时是边 id）：`lrel:{lo}:{hi}:{kind}:{type}`，`lo/hi` 为两个 id 字典序，`kind` = 该关系指向的 `targetKind`（`location`/`character`），`type` 为 trim 原文；保留先出现的一条（地点↔地点的反向重复存储会合并）。
  - 方向与读法（`edge.source → edge.target` 恒为箭头方向；`nearby` 无箭头）：

    | 关系 | targetKind | source → target | 箭头 | 读法 |
    |---|---|---|---|---|
    | `located_in` | location | 地点 → 目标地点 | 有 | 甲 位于 乙 |
    | `located_in` | character | **角色 → 地点**（翻转） | 有 | 角色 位于 地点 |
    | `routes_to` | 任意 | 地点 → 目标 | 有 | 甲 通往 乙 |
    | `related_to` | 任意 | 地点 → 目标 | 有 | 甲 关联 乙 |
    | `nearby` | 任意 | 地点 → 目标 | 无 | 甲 邻近 乙 |
    | 未知 type | 任意 | 地点 → 目标 | 有 | 甲 {原文} 乙 |

  - label：`located_in 位于 / nearby 邻近 / routes_to 通往 / related_to 关联`；未知 → 原文（空 → 「关联」）。
- **不做**：章节共现推断（`location.chapters` 与角色/地点 `chapters` 有交集也不连边）；`states` 不上图。

### 4.4 节点半径与度数

`degree` = 当前视图中与该节点相连的边数（去重后）。

| 节点 | 基础半径 `base` | 最终半径 `r` |
|---|---|---|
| 角色 `protagonist` | 20 | `base + 0.5 * min(degree, 8)` |
| 角色 `femaleLead` | 18 | 同上 |
| 角色 `supporting` | 15 | 同上 |
| 角色 `minor` | 12 | 同上 |
| 角色 未设定/其它 | 14 | 同上 |
| 物品 | 15 | 同上 |
| 地点 | 17 | 同上 |

### 4.5 边 id / 排序 / 去重汇总

| 视图 | 边 id（同时是去重键） | 去重语义 |
|---|---|---|
| 角色 | `crel:{lo}:{hi}:{type}:{canon_dir}`，`canon_dir ∈ lo_hi \| hi_lo \| mutual` | 同一对、同类型、同规范化方向的镜像重复合并 |
| 物品持有 | `hold:{char_id}:{item_id}` | 每个当前持有者一条 |
| 物品关系 | `irel:{lo}:{hi}:{type}` | 同一对、同类型（含反向重复存储）合并 |
| 地点 | `lrel:{lo}:{hi}:{kind}:{type}` | 同一对、同目标类型、同类型合并 |

- 所有视图的边按 id 升序排列；`edge.source`/`edge.target` 是节点在排序后节点数组中的下标。
- 节点排序：`data-node-key` 升序（`char:` < `item:` < `loc:`）。
- **同一对节点**（无序 pair key = 排序后的两个 `data-node-key`）用于「并行弧线」与「同一对节点的全部关系」。

---

## 5. 布局算法

### 5.1 坐标系与视口

- **世界坐标**：无边界（不再有 `WIDTH/HEIGHT` 世界限制）；1 世界单位 = 1 CSS 像素（zoom = 1 时）。
- **视口**：SVG 尺寸跟随画布容器像素（`clientWidth × clientHeight`，挂载后测量 + 监听 `window resize`；未测量前默认 `960 × 560`）；`viewBox="0 0 W H"`，`preserveAspectRatio` 默认，**不拉伸不变形**。画布卡片高度 `clamp(380px, 60vh, 720px)`，`min-height: 380px`。
- **变换**：`screen = pan + zoom * world`；SVG 内 `<g transform="translate(pan_x pan_y) scale(zoom)">`。
- 指针 → 世界坐标：`svg_x = client_x - rect.left`，`svg_y = client_y - rect.top`（因 viewBox 与像素 1:1）；`world = ((svg_x - pan_x) / zoom, (svg_y - pan_y) / zoom)`。不再用 `getScreenCTM`。

### 5.2 初始位置（确定性）

- 节点数 `n = 0`：无。
- `n = 1`：`(0, 0)`。
- `n ≥ 2`：`R = max(160, 18 * n)`；第 i 个节点（按节点序）`x = R * cos(-π/2 + 2π * i / n)`，`y = R * sin(-π/2 + 2π * i / n)`；`vx = vy = 0`。
- 无随机数、无时间/哈希种子。

### 5.3 力导向与碰撞（参数为 f64 常量）

| 常量 | 值 | 说明 |
|---|---|---|
| `REPULSION` | `24000.0` | 每对节点斥力 `f = min(REPULSION / max(dist², 400), 24)`，沿连线方向 |
| `SPRING` | `0.015` | 每边弹簧 `f = (dist - REST) * SPRING`；`REST = 130 + r_a + r_b` |
| `CENTER` | `0.002` | 向原点 `(0,0)` 的向心力 |
| `DAMPING` | `0.85` | 速度阻尼 |
| `MAX_SPEED` | `25.0` | 单步速度上限 |
| `ITER_FULL` | `260` | 全量布局迭代上限；当整步最大位移 `< 0.3` 时提前结束 |
| `COLLISION_PAD` | `16.0` | 碰撞最小间距 = `r_a + r_b + PAD` |
| `COLLISION_PASSES` | `2` | 每轮迭代后的碰撞分离遍数；全量布局最后再补 2 遍 |

- 每次迭代顺序：斥力 → 弹簧 → 向心 → 阻尼/限速/积分 → 碰撞分离（2 遍）。节点位置**不夹边界**。
- 碰撞分离：对每对 `dist < r_a + r_b + PAD` 的节点，沿连线各推开 `(minDist - dist) / 2`；`dist < 0.01` 时按确定性方向（i < j 取 +x，否则 -x）推开。
- 碰撞按**圆形**近似（物品圆角方形、地点菱形也用外接圆半径 `r`），保证视觉不重叠。
- 弹簧/斥力用全部边（并行多边各算一次；同对多边自然被拉近，由斥力/碰撞平衡）。

### 5.4 刷新与增量落位

数据变化（签名变化）时：

1. **节点集合不变**（仅属性/边变化）→ 保留所有位置，只重算半径与边，不跑模拟。
2. **节点集合变化**：
   - 旧节点（id 仍在）→ 位置、速度保持不变，**增量阶段钉住**（不积分、不被碰撞推动）。
   - 新节点（按节点序）→ 落位：若有邻居在旧节点中，取旧邻居质心；否则取全部旧节点质心（无旧节点则原点）。同一质心的新节点按序在半径 `80`（无邻居者半径 `140`）的圆上均匀分布（角度 `2π * j / m`，`j` 为该组内序号，`m` 为该组数量）。
   - 增量模拟：`ITER_INCREMENTAL = 120` 轮，只对新节点积分（受力来自全部节点与全部边；向心；速度限幅；阻尼），碰撞只推动新节点（与旧节点重叠时只推新节点）。
   - 旧节点位置**一像素不动**；新节点落在邻居附近。
3. 增量后不自动 fit（保留当前缩放/平移；新节点在邻居附近，通常已在视口内）。
4. 首次加载、切换到一个尚未布局过的视图、`重置布局` → 全量布局 + 自动 fit（§5.5）。

### 5.5 fit（适配）

- 包围盒（世界坐标）逐节点计算：
  - 标签宽度 `label_w = 13.0 * label_chars + 8.0`（`label_chars` 为截断后显示字符数）；
  - `half_w = max(r, label_w / 2)`；上沿 `r + 4`（选中环余量）；下沿 `r + 8 + 16`（标签在节点下方 8px、行高 16px）；
  - `min_x = min(x - half_w)`，`max_x = max(x + half_w)`，`min_y = min(y - (r + 4))`，`max_y = max(y + r + 8 + 16)`。
- `PAD = 24`；`bw = max(max_x - min_x, 1)`，`bh = max(max_y - min_y, 1)`；
  `zoom = clamp(min((W - 2*PAD) / bw, (H - 2*PAD) / bh), 0.35, 2.0)`；`pan_x = W/2 - zoom * cx`，`pan_y = H/2 - zoom * cy`（`cx/cy` 为包围盒中心）。
- 单节点：`zoom = 1.0`，节点居中。空图：`zoom = 1.0`，`pan = (0, 0)`。
- 自动 fit 触发：视图首次布局成功、`重置布局`、以及**视口尺寸变化且用户自上次 fit 后没有手动缩放/平移过**（`user_moved == false`）。手动缩放/平移/拖拽节点后 `user_moved = true`；`适配` 按钮总是 fit 并置 `user_moved = false`。

### 5.6 缩放 / 平移 / 拖拽

| 操作 | 规则 |
|---|---|
| 滚轮缩放 | `factor = 1.1`（`deltaY < 0`）/ `0.9`；`new_zoom = clamp(old_zoom * factor, 0.35, 3.0)`；**以光标为锚点**：`world = (cursor - pan)/old_zoom`，`new_pan = cursor - new_zoom * world`；`preventDefault()` |
| `＋` / `－` 按钮 | `×1.2` / `÷1.2`，clamp `[0.35, 3.0]`，以视口中心为锚点（`cursor = (W/2, H/2)`）；百分比 `round(zoom * 100)` |
| `适配` | 执行 §5.5 fit；置 `user_moved = false` |
| 平移 | 在画布背景按下拖动：`pan = start_pan + (cur_svg - start_svg)`；背景点击（位移 < 3px）→ 清除选择 |
| 拖拽节点 | 按下节点 → 拖动：节点世界坐标 = 指针世界坐标（`(svg - pan)/zoom`，**无边界夹取**）；拖动中只更新该节点及相连边/标签的 DOM（不触发整图响应式重渲染）；松手提交位置、速度清零；拖拽中不触发 hover |
| 拖拽后 | `user_moved = true`；不重跑布局 |
| `重置布局` | 用当前数据重新做**全量布局**（同 §5.2/§5.3，确定性）+ 自动 fit；清除选中/悬停；保留搜索词；`user_moved = false` |

### 5.7 确定性要求（可单测）

- 同一输入（节点集合、边集合）两次全量布局 → 位置逐位相等（f64 完全一致）。
- 所有位置/速度/zoom/pan 必须是有限数（非 NaN / Inf）。
- 全量布局结束后（`n ≤ 30` 测试夹具），任意两节点 `dist ≥ r_a + r_b + PAD - 0.5`。

---

## 6. 渲染与视觉规范

遵循 `yanzhou-visual-identity.md`：**冷调绢底、墨、石青为结构色、朱砂唯一强调（本图不用朱砂）**。所有颜色写 `hsl(var(--yz-*))` 或 `hsl(var(--yz-*) / α)`，**禁止字面色值**；`--yz-ink-3` 不单独承载信息文字。

### 6.1 节点形状与填色

| 实体 | 形状 | 填色（token） | 说明 |
|---|---|---|---|
| 角色 | 圆 `<circle r>` | 按定位：`protagonist → --yz-azurite`、`femaleLead → --yz-azurite-hover`、`supporting → --yz-ink-2`、`minor → --yz-ink-3`、未设定 → `--yz-line-strong` | 与现有 `role_color` 一致；不随视图变化 |
| 物品 | 圆角方形（边长 `1.8r`，`rx=4`） | `--yz-ochre` | 不采用 `item.color` 用户任意色 |
| 地点 | 菱形（外接半径 `1.15r` 的正菱形） | `--yz-malachite` | — |

- 节点描边：默认 `hsl(var(--yz-line-strong))` 1.2；悬停 `hsl(var(--yz-azurite))` 1.8；选中 `hsl(var(--yz-azurite))` 2.5 + 外环（同形状放大 `r + 4`，描边 `hsl(var(--yz-azurite) / 0.45)` 1.5）；键盘聚焦同悬停。
- 搜索命中：命中节点加虚线环（`stroke-dasharray="3 3"`，`hsl(var(--yz-azurite))` 1.6，`r + 5`）；非命中节点 opacity 0.25（聚焦邻域优先，见 §6.4）。

### 6.2 节点标签

- 位置：节点中心正下方 `(x, y + r + 8 + 13)`（基线）；**屏幕定字号**：标签用反向缩放 `translate(x y) scale(1/zoom)` 的 `<g>` 包裹，字号恒为屏幕 13px（不随 zoom 缩小/放大）。
- 字体：`font-family: var(--yz-font-display)`（图鉴节点名用 display serif），`font-size: 13px`，`text-anchor: middle`，`fill: hsl(var(--yz-ink))`，`paint-order: stroke`，`stroke: hsl(var(--yz-surface))` 3px，`stroke-linejoin: round`。
- 内容：截断后的显示名（≤ 12 字符 + 「…」）；空名 → 「未命名」。不在画布上画定位/类型副标题（在详情与图例里）。
- 节点 `<g>` 的 `aria-label`：`角色 张三，主角，3 条关系` / `物品 玉佩，信物，1 条关系` / `地点 青云宗，2 条关系`；`<title>` 同名。
- 焦点/选中时 `aria-label` 不变；详情侧栏负责完整信息。

### 6.3 边、箭头与边标签

- 端点裁剪：边从 `source` 边界（`r_source + 2`）画到 `target` 边界（`r_target + 6`，为箭头留位）；无箭头边两端各留 `r + 2`。
- 单边：直线 `<line>`；**同一对节点多条边**：二次贝塞尔弧线，按边 id 升序编号 `j`（共 `k` 条），法向偏移 `offset = (j - (k-1)/2) * 28`，控制点 = 中点 + 法向 `* offset * 2`（曲线顶点偏离中点 `offset`）；两端点仍落在边界上。
- 边描边：

| 边 | 默认色 | 线宽 | 线型 | 箭头 |
|---|---|---|---|---|
| 角色关系 | `--yz-line-strong` | 1.2 | 实线 | 按方向 |
| 持有 | `--yz-ink-2` | 1.4 | 实线 | 角色 → 物品 |
| 物品关系 | `--yz-ochre` | 1.4 | 实线（`related_to` 虚线 `5 3`） | 按 §4.2 |
| 地点关系 | `--yz-malachite` | 1.4 | 实线 | 按 §4.3 |

- 聚焦邻域内边：`--yz-azurite`，线宽 2.0；选中的边：`--yz-azurite`，线宽 2.4；降透明边 opacity 0.15。
- 箭头：`<marker>` `viewBox="0 0 10 10"` `refX="9" refY="5"` `markerWidth="7" markerHeight="7"` `orient="auto-start-reverse"`，`fill="context-stroke"`（Chromium/Edge/WebKit 支持；若实现方发现某环境不支持，改用固定墨色 `hsl(var(--yz-line-strong))` 并在聚焦时换 `--yz-azurite` 的两个 marker，二选一，不引第三个）。当前面板单实例挂载，marker id 可沿用 `nm-graph-arrow`（若未来多实例并存，加实例序号后缀）。
- **点击热区**：每条边额外渲染一条透明加宽路径（`stroke="transparent"`，`stroke-width="14"`，`pointer-events="stroke"`，`data-edge-hit="{edge_id}"`），位于可见边之下；可见路径 `pointer-events="none"`。点击/悬停热区即选中/悬停该边。
- **边标签显示规则**（默认收起）：
  - 显示条件：边被悬停、边被选中、或任一端点被悬停/选中/键盘聚焦；**或当前视图边数 ≤ 6（常显全部）**。
  - 位置：直线取中点；弧线取曲线顶点（`t = 0.5`）；屏幕定字号（反向缩放 12px）。
  - 样式：`font-family: var(--yz-font-ui)`，12px，`fill: hsl(var(--yz-ink-2))`，聚焦/选中时 `hsl(var(--yz-azurite))`，`text-anchor: middle`，`paint-order: stroke`，`stroke: hsl(var(--yz-surface))` 3px。
  - 内容：`edge.label`（§4 定义）。
- 不画装饰性动画（不做流动边、不做脉冲）。

### 6.4 聚焦、邻域高亮

- `focus` = 悬停的节点/边；无悬停时 = 选中的节点/边；都无 → 无聚焦。
- 聚焦节点 `N`：高亮集合 = `{N} ∪ N 的全部邻居节点`；高亮边 = 与 `N` 相连的全部边。
- 聚焦边 `E`：高亮节点 = `E` 的两个端点；高亮边 = **同一对节点的全部边**（并行多关系保持可见）。
- 非高亮节点 opacity 0.18，非高亮边 opacity 0.15；高亮节点/边正常。
- 搜索降透明（§6.1）与聚焦同时存在时：**聚焦规则优先**；搜索命中环仍显示在命中节点上。
- 选中样式（描边/外环/加粗）独立于聚焦，始终可见。

### 6.5 面板外观

- 头部：沿用 `.nm-display-head` / `.nm-display-title`（标题「关系图谱」）、`.nm-panel-count`（`tabular-nums`，`{n} 个节点 · {m} 条关系`；数据未就绪时显示「加载中…」）。
- **Tab 栏**：`role="tablist"` `aria-label="关系图谱类型"`；三个 `role="tab"`：`角色关系`、`物品流转`、`地点关联`，每个 Tab 文本后跟计数（`tabular-nums`，12px，`--yz-ink-2`；未加载不显示计数）。样式：13px，`--yz-ink-2`；激活 `--yz-ink` + 底部 2px `hsl(var(--yz-azurite))`；hover `--yz-ink`；`focus-visible` 2px 石青轮廓。键盘：←/→ 切换相邻 Tab（循环），Home/End 首尾，roving `tabindex`（激活 0，其余 -1）。`role="tabpanel"` 带 `aria-labelledby`。
- **工具栏**：单行 `flex-wrap`，元素顺序：搜索框（宽 200px，高 32px，12px，placeholder「搜索名称或别名」）→ 结果列表（仅搜索非空时出现在搜索框下方浮层，最多 8 条，每行「名称」+ 类型小字）→ 右侧按钮组：`适配` `重置布局` `－` `100%` `＋`。按钮：高 28px，12px，`border: 1px solid hsl(var(--yz-line))`，圆角 `var(--r-md)`，hover 背景 `hsl(var(--yz-sunken))`，`focus-visible` 2px 石青轮廓；`aria-label` 分别为「适配画布」「重置布局与缩放」「缩小」「放大」；百分比 `tabular-nums`，宽 44px 居中。
- **图例**（工具栏下一行，12px，`--yz-ink-2`，`flex-wrap`）：
  - 角色关系：圆点（主角 / 女主 / 配角 / 路人甲 / 未设定，用对应填色）+「→ 有向关系；无箭头为互向/对称」+「同一对多条关系以并行弧线显示」。
  - 物品流转：圆点 角色（`--yz-azurite`）、圆角方形 物品（`--yz-ochre`）；线段 持有（`--yz-ink-2`）、配对 / 包含 / 部件 / 对立 / 变形 / 关联（`--yz-ochre`）。
  - 地点关联：菱形 地点（`--yz-malachite`）、圆点 角色（`--yz-azurite`）；线段 位于 / 邻近 / 通往 / 关联（`--yz-malachite`，注明「邻近无箭头」）。
- **画布卡片**：`rounded-xl border border-border bg-card`（沿用现有）；`overflow: hidden`；SVG `width:100%; height:100%; display:block`；背景 `<rect>` 透明，`data-graph-bg="true"`，点击清除选择。光标：背景 `grab` / 平移中 `grabbing`；节点/边热区 `pointer`。
- **动效**：仅颜色/透明度 `120ms ease-out` 过渡（hover/focus）；`@media (prefers-reduced-motion: reduce)` 下取消过渡。无循环动画。
- **暗色档**：全部走 token，不写死亮色值。

### 6.6 无朱砂约束

图谱内任何元素（节点、边、标签、按钮、图例、详情）**不得使用 `--yz-cinnabar`**（本图无危险操作）；告警/错误沿用 `ErrorBanner` 现有样式。

---

## 7. 交互与详情

### 7.1 选择模型

- `Selection = None | Node(NodeKey) | Edge(edge_id)`（每个视图独立一份；切 Tab 清空）。
- 点击节点：已选中该节点 → 取消；否则选中该节点（并清除边选中）。
- 点击边热区：已选中该边 → 取消；否则选中该边（并清除节点选中）。
- 点击画布空白（位移 < 3px）：`None`。
- `Esc`（焦点在面板内任意位置）：搜索词非空 → 清空搜索词；否则 → `None`（同时清 hover）。
- 详情内点击「对方节点 / 当前持有者 / 关联节点」→ 选中该节点；点击关系行 → 选中该边。

### 7.2 键盘与可访问性

- 节点 `<g>`：`role="button"` `tabindex="0"`，`Enter`/`Space` 选中该节点（`preventDefault`）；`focus` 等同 hover（设置 hover 态），`blur` 清除。
- 边热区：`role="button"` `tabindex="0"`，`aria-label` = 边读法（§7.4），`Enter`/`Space` 选中该边；`focus`/`blur` 同悬停。
- Tab 栏按 §6.5 键盘规则；`role="tabpanel"` 不抢焦点。
- 计数行加 `aria-live="polite"`（数据/选择变化时读屏可感知节点/边数）。
- 所有按钮/输入框有 `focus-visible` 可见轮廓（2px `--yz-azurite`，offset 2）。
- 不新增浏览器原生 `confirm` / `alert` / `prompt`。

### 7.3 搜索

- 输入：trim 后为空 = 不筛选；大小写不敏感（`to_lowercase`）子串匹配。
- 匹配字段：角色 `name` + `aliases`；物品 `name` + `tags`；地点 `name`。
- 行为：
  - 搜索非空时：命中节点加命中环（§6.1），非命中节点 opacity 0.25、全部边 opacity 0.15（聚焦时按 §6.4 优先）；不改布局。
  - 结果列表（浮层，最多 8 条，按「名称小写升序、节点键升序」排序）：每行「名称」+ 小字类型（角色/物品/地点）；点击 → 选中该节点并居中（保持当前 zoom，`pan = 视口中心 - zoom * node_pos`），清空结果浮层（搜索词保留，命中环保留）。
  - 输入框内 `Enter`：选中并居中第一个结果（无结果则无操作）；`Esc`：清空搜索词（见 §7.1）。
  - 无结果：结果浮层显示「没有匹配的节点」。
  - 切 Tab / 项目切换：清空搜索词与结果列表。

### 7.4 详情侧栏

宽屏（视口 ≥ 900px）：画布右侧固定 288px 列；窄屏（< 900px）：画布下方整行。侧栏常驻：
- 无选择：占位「点选节点或关系查看详情」。
- 有选择：标题 + 「清除选择」文字按钮（点击 → `None`）。

**边读法** `edge_reading`：`{source名} {箭头} {target名}`，有向 `→`、无向 `—`；随后「类型：{label}」。

| 选择 | 详情内容（按顺序） |
|---|---|
| **角色节点** | 标题「{名称}」+ 定位标签（主角/女主/配角/路人甲/未设定）；「别名」`别名1、别名2`（无则省略）；「简介」按 §3.1（无则省略）；「关系」= 当前视图里与该节点相连的全部边（按对端名称、边 id 升序），每行：方向相对该节点（该节点是 source → `→`，是 target → `←`，无向 → `—`）+ `{label}` + 对端名称（点击选对端节点）+ 章节徽标 + 说明（第二行，截 60 字）；点击行其余区域选该边。无则「暂无关系」。 |
| **物品节点** | 标题「{名称}」+ 类型（§3.2，未分类→「未分类」）；「描述」（无则省略）；「当前持有者」：有效当前持有者角色名列表（点击选角色节点；无则「暂无持有者」）；「关系」= 当前视图里与该物品相连的全部边（持有边 + 物品关系），行格式同角色「关系」；「流转史」= `holders[]` 原序，每行 `{章节} · {角色名} — {动作}`（未知角色跳过；无则「暂无流转记录」）。 |
| **地点节点** | 标题「{名称}」+ 「地点」标签；「世界」（无则省略）；「描述」（无则省略）；「关系」= 当前视图里与该地点相连的全部边，行格式同角色「关系」；无则「暂无地点关系」。 |
| **边** | 标题「关系详情」；「关系」：`{source名} {→\|—} {target名}`；「类型」：`{label}`；「说明」（无则省略）；「章节」徽标（若有）；「同一对节点的全部关系」= 当前视图里无序节点对相同的全部边（含当前边，按边 id 升序），每行 `{读法} · {类型}`，点击选中该边（只有 1 条时仍显示该行）；若选中的是持有边，额外显示该物品的「流转史」（同物品详情）。 |

- **章节徽标** `chapter_text(chapter, chapter_id)`：
  - `chapter` 为数字 → `第 N 章`；
  - `chapter` 为 null 且 `chapterId` 非空 → `章节已删除`；
  - 其它（缺失）→ 不显示。
  - 物品关系 / 地点关系的 `chapter` 是旧数字序（无 chapterId）：数字 → `第 N 章`，缺失 → 不显示。
- 详情文本可换行（`overflow-wrap: anywhere`），字号：标题 14px（`--yz-ink`），小节标题 12px（`--yz-ink-2`），正文 13px（`--yz-ink`），辅助 12px（`--yz-ink-2`）。行高 ≥ 1.5。
- 关系行是 `<button type="button">`（或 `role="button"` + 键盘），有 `focus-visible` 轮廓；对端名称是其中的独立可点区域（停止冒泡）。

### 7.5 响应式布局

- 主体：`display: grid; grid-template-columns: minmax(0, 1fr) 288px; gap: 12px; align-items: start;`（视口 ≥ 900px）；`@media (max-width: 899px)` → `grid-template-columns: minmax(0, 1fr)`，详情列排到画布下方。
- 网格子项 `min-width: 0`；页面不出现横向滚动条；工具栏/图例 `flex-wrap`。
- 画布高度 `clamp(380px, 60vh, 720px)`；窄屏可略低但 ≥ 360px（`clamp(360px, 55vh, 720px)`）。
- 视口尺寸变化 → 更新 `W/H`；若 `user_moved == false` 则自动重新 fit（§5.5）。

### 7.6 状态清理与刷新

| 事件 | 行为 |
|---|---|
| `nm:entities-changed`（`detail.kind`） | `characters` → 刷新角色；`items` → 刷新物品；`locations` → 刷新地点；`detail.kind` 缺失或其它值 → 三个全刷新。刷新用 `api_get_fresh`。 |
| 刷新后签名不变 | 不重建、不重算布局；选中/悬停保持。 |
| 刷新后节点集合变化 | 按 §5.4 保留旧位置/增量落位；清除半径/边后重建；若选中节点键已不存在 → `None`；若选中边 id 已不存在 → `None`；hover 同理；搜索命中环按新数据重算。 |
| 切换 Tab | 清 `Selection`、hover、搜索词与结果列表；目标视图若从未布局 → 全量布局 + fit；否则保留其位置/zoom/pan。 |
| 切换项目（`project_id` 变化） | 清空三个视图的全部状态（数据、位置、zoom/pan、选中、搜索、Tab 回到「角色关系」），重新加载；`set_current_project_id` 同步更新。 |
| 拖拽中收到刷新 | 先结束拖拽（提交当前坐标）再应用刷新。 |
| 重置布局 | 全量布局 + fit；清选中/hover；保留搜索词；`user_moved = false`。 |

---

## 8. 空态 / 加载 / 错误

| 状态 | 表现 |
|---|---|
| 加载中（当前 Tab 资源未就绪） | `<Spinner/>`（「加载中…」）；工具栏计数显示「加载中…」；Tab 计数不显示 |
| 加载失败（当前 Tab 资源 `Err`） | `<ErrorBanner error/>` + 其下方「重试」按钮（重新拉取该资源，`api_get_fresh`）；其它 Tab 不受影响、仍可用 |
| 空数据（该视图主实体 0 个） | `<EmptyState/>`：角色「还没有角色」/「先在「角色」页签创建角色与关系」；物品「还没有物品」/「先在「物品」页签创建物品与持有者」；地点「还没有地点」/「先在「地点」页签创建地点与关系」 |
| 有实体但无边（孤立节点） | 正常显示画布（节点在圆环上 + fit），工具栏下方一行提示（12px，`--yz-ink-2`）：角色「暂无角色关系」；物品「暂无持有或物品关系」；地点「暂无地点关系」 |
| 搜索无结果 | 结果浮层「没有匹配的节点」 |

---

## 9. 文案表（全部中文）

| 位置 | 文案 |
|---|---|
| 面板标题 | 关系图谱 |
| Tab | 角色关系 / 物品流转 / 地点关联 |
| 计数 | `{n} 个节点 · {m} 条关系`；加载中「加载中…」 |
| 搜索 | placeholder「搜索名称或别名」；无结果「没有匹配的节点」 |
| 按钮 | 适配（aria-label 适配画布）、重置布局（重置布局与缩放）、－（缩小）、＋（放大） |
| 图例·角色 | 主角 / 女主 / 配角 / 路人甲 / 未设定；「→ 有向关系；无箭头为互向/对称」；「同一对多条关系以并行弧线显示」 |
| 图例·物品 | 角色 / 物品 / 持有 / 配对 / 包含 / 部件 / 对立 / 变形 / 关联 |
| 图例·地点 | 地点 / 角色 / 位于 / 邻近 / 通往 / 关联；「邻近无箭头」 |
| 空态 | 见 §8 |
| 孤立提示 | 暂无角色关系 / 暂无持有或物品关系 / 暂无地点关系 |
| 详情占位 | 点选节点或关系查看详情 |
| 详情按钮 | 清除选择 |
| 详情小节 | 定位 / 别名 / 简介 / 关系 / 当前持有者 / 流转史 / 描述 / 类型 / 世界 / 关系详情 / 同一对节点的全部关系 |
| 详情空项 | 暂无关系 / 暂无持有者 / 暂无流转记录 / 暂无地点关系 |
| 定位标签 | 主角 / 女主 / 配角 / 路人甲 / 未设定 |
| 流转动作 | 获得 / 失去 / 转移 / 持有 |
| 章节 | 第 N 章 / 章节已删除 |
| 未命名 | 未命名 |
| 重试 | 重试 |
| 节点 aria-label | `{类型} {名称}，{定位或类型或世界?}，{n} 条关系`（角色带定位；物品带类型；地点不带第二项） |

---

## 10. 测试与验收矩阵

### 10.1 web-rs 单测（`cargo test --lib`，纯函数）

| # | 断言 |
|---|---|
| M1 | 角色视图：节点数 = 角色数；每条有效关系一条边；同对两条不同关系 → 2 条边且 id 不同 |
| M2 | 角色方向：`from` → owner→target；`to` → target→owner；`mutual` → 无箭头（`directed == false`） |
| M3 | 镜像重复（A.relations[B] 与 B.relations[A] 为同一关系）→ 只留 1 条；不同方向的两条（A→B 与 B→A 同类型）→ 保留 2 条 |
| M4 | 未知 target、自环、缺字段条目被忽略且不报错；边数正确 |
| M5 | 物品视图：节点 = 全部物品 + `currentHolders`/`holders` 中的有效角色；`currentHolders` 为空时按 `holders` 重放（gained/transferred/lost）；不生成「同属」边；持有边方向 角色→物品 |
| M6 | 物品关系：对称类型无箭头、有向类型箭头 owner→target、未知类型显示原文；反向重复去重 |
| M7 | 地点视图：只由显式 `relations` 生成边；仅 `chapters` 有交集不产生边；`nearby` 无箭头；`located_in`+character 边为 角色→地点；未知 target/非法 targetKind 忽略 |
| M8 | 边 id 唯一、稳定、按 id 升序；节点按 `data-node-key` 升序 |
| M9 | `chapter_text`：数字 → 第 N 章；chapterId+null → 章节已删除；缺失 → 无；物品/地点关系仅数字 |
| M10 | 搜索：名称/别名/标签大小写不敏感命中；结果排序与 ≤ 8 截断；空查询不筛选 |
| M11 | 布局确定性：同一输入两次全量布局位置完全相等；所有值有限 |
| M12 | 碰撞：`n ≤ 30` 夹具布局后任意两节点距离 ≥ `r_a + r_b + PAD - 0.5` |
| M13 | 增量：旧节点位置不变；新节点在邻居质心半径 80（无邻居 140）附近落位；新节点与旧节点不重叠 |
| M14 | fit：`n ≤ 15` 夹具 fit 后所有节点包围盒（含标签宽度）落在 `[PAD, W-PAD] × [PAD, H-PAD]` 内；单节点 zoom = 1；空图默认值 |
| M15 | 缩放锚点：滚轮前后光标下世界坐标不变；± 按钮以视口中心为锚点；clamp `[0.35, 3.0]` |
| M16 | 边读法：`from`「甲 → 乙」、`to`「乙 → 甲」、`mutual`「甲 — 乙」；`located_in`+character 读作「角色 位于 地点」 |

### 10.2 构建检查

- `cargo test --lib`（web-rs）通过；`cargo check --target wasm32-unknown-unknown` 通过（无新增 warning 为佳）；`node apps/web-rs/build.mjs` 通过。
- 不新增依赖（`Cargo.toml` 不变）。

### 10.3 QA UI 验收（临时端口 3799/3800 + 临时数据目录，复用 `.tmp/qa-pw`，不碰 38401 /「平和苍穹」）

**夹具**（丰富项目，全部经现有 API 写入）：
- 角色 ≥ 6：主角（含 2 个别名）、女主、配角、路人甲、未设定；同一对角色 2 条关系（如 师徒 `from` + 宿敌 `mutual`）；覆盖 `from` / `to` / `mutual`；一条带 `description` + 章节；一条指向已删除章节（先建章、建关系、删章后观察「章节已删除」）。
- 物品 ≥ 3：一件 `currentHolders` 2 个角色；一件有 `holders` 流转史（gained → transferred → lost，跨章节）；物品关系覆盖 6 种类型（配对/包含/部件/对立/变形/关联）及反向重复存储一条。
- 地点 ≥ 4：覆盖 located_in（地点→地点、地点→角色）、nearby、routes_to、related_to；一个「chapters 与角色有交集但无 relations」的地点；一个完全无关系的地点。
- 另备空项目（测空态）与 60 节点/120 边大夹具（测性能与不崩）。

| # | 断言 |
|---|---|
| A1 | 三 Tab 存在、`role=tablist/tab/tabpanel`、计数正确（角色数/物品数/地点数）、←/→/Home/End 键盘切换、激活下划线石青 |
| A2 | 角色视图：节点数 = 角色数；边数 = 去重后有效关系数；同对 2 关系为 2 条弧线；箭头方向正确；未知/自环不出现 |
| A3 | 物品视图：节点 = 全部物品 + 持有/流转史中的角色；持有边（角色→物品）与物品关系边标签正确；无「同属」边；流转史 4 行顺序与动作文案正确；物品类型标签正确 |
| A4 | 地点视图：节点 = 全部地点 + 显式关系中的角色；共现地点无额外边（孤立显示）；「邻近」无箭头；`located_in` 角色边读作「角色 位于 地点」；未知类型显示原文 |
| A5 | 布局：首屏自动 fit，全部节点（含标签）在画布内；无节点重叠（截图 + 坐标断言）；`重置布局` 后两次结果一致；刷新（改角色名/加关系）旧节点位置不变、新角色落在邻居附近 |
| A6 | 交互：拖拽节点跟手（zoom=1 与 zoom≈1.6 各一次）；平移；滚轮以光标为锚点（缩放前后光标下节点世界坐标不变）；± 与百分比；拖拽无 40px 硬边界 |
| A7 | 点选边：点击热区（弧线/直线均可）选中，详情显示该边 + 同一对全部关系；点空白清除；`Esc` 清除；`Enter`/`Space` 选节点 |
| A8 | 搜索：输入别名命中高亮 + 结果列表；`Enter` 选中首个并居中；无结果提示；清空恢复；`Esc` 先清搜索 |
| A9 | 详情：角色（定位/别名/简介/关系列表，点对端跳转、点行选边）；物品（类型/描述/当前持有者/关系/流转史）；地点（世界/描述/关系）；「章节已删除」徽标出现且不报错 |
| A10 | 刷新与边界：编辑角色后 `nm:entities-changed` 触发刷新（网络请求可见）；删除选中角色后选中态清除、详情回占位；三视图数据不串；项目切换重置；只读（无 POST/PUT/DELETE 请求） |
| A11 | 空态/加载/错误：空项目三视图空态文案正确；拦截接口延迟显示 Spinner；拦截某接口 500 显示 ErrorBanner + 重试且其它 Tab 可用；重试后恢复 |
| A12 | 响应式：1440px 宽屏两列（画布 + 288px 侧栏）；800px 窄屏上下堆叠；画布不拉伸变形（节点圆不变椭圆）；页面无横向滚动条；工具栏/图例换行不溢出 |
| A13 | 视觉：全图无朱砂、无彩虹色（节点填色仅石青/赭石/石绿/墨阶）；节点名 13px、边标签 12px 且不随 zoom 变小；无 < 12px 文字；计数 `tabular-nums`；亮/暗档可读；无新字面颜色（grep 源码 `#[0-9a-f]{6}` / `rgb(` 在 graph 目录为 0） |
| A14 | 稳定性：大夹具（60 节点/120 边）布局 < 500ms（wasm）、交互流畅；全程 console error / pageerror / WASM panic = 0；无无限重渲染（请求次数稳定） |
| A15 | 文本安全：名称含 `<img src=x onerror=alert(1)>` 的角色按纯文本显示，无脚本执行、无 HTML 注入 |

---

## 11. 已知限制

1. **只读展示**：不做拖拽建边/删边/改关系（写操作仍走「角色 / 物品 / 地点」面板）；不做导出图片/JSON。
2. **不解析章节标题**：章节徽标只用后端投影的 `chapter` 数字（`第 N 章`）或「章节已删除」；不额外请求章节接口。
3. **旧数字序字段**：物品 `relations[]` 无章节引用约定；地点 `relations[].chapter` 与 `locations.chapters[]` 已 ID 化（`chapterId` / 章节 id 数组，删章清锚点并保留关系，见 `chapter-deletion-impact-contract.md` §10）；仅伏笔/事件仍按章节 order，重排后可能漂移，图谱不修正数据。
4. **角色 `states`、物品 `states`、`chapters[]`、`creditPrice`、`item.color`、`location.color` 不上图**；`backRelations` 不参与构图（只用 `relations`）。
5. **关系类型自由文本**：未知类型原样显示，不做映射/合并。
6. **规模**：面向几十节点/几十条边；> 150 节点时布局为 O(n²) 每轮迭代，未做虚拟化/聚类，可读性不保证。
7. **物品视图不画「同属」派生边**（旧 React 有）；不画章节共现。
8. **地点视图不做章节共现**、不使用地图坐标（地图另页）。
9. **搜索范围**：仅名称 / 别名 / 物品标签 / 地点名；不搜描述、关系说明、关系类型。
10. **无多选/框选/小地图（minimap）**；无触摸手势（pinch zoom）；键盘可在节点/边/Tab/按钮间遍历，但不做方向键在节点间跳转。
11. **布局缓存只在内存**（切走面板再回来重新布局）；不持久化用户拖拽后的坐标。
12. **单实例假设**：面板当前在 `pages/project.rs` 按 `key` 条件渲染（同一时刻只有一个实例），marker id 可固定；若未来多实例并存需加后缀。

---

## 12. 与简报的差异 / 补充（13 处，请前端与 QA 按本契约执行）

| # | 简报/旧 React | 本契约 | 理由 |
|---|---|---|---|
| 1 | 旧 React 角色图把持有物品也画进角色视图 | **角色视图只画角色**；持有关系只在物品流转视图 | 三视图各司其职，避免同一条持有关系两处重复 |
| 2 | 旧 React 按「无序对 + 类型」聚合边、丢方向 | **每条关系一条边 + 并行弧线**；镜像重复按 `canon_dir` 去重 | 保留方向/说明/章节与单条关系身份 |
| 3 | 旧 React 物品图角色节点 = 全部角色 | **只收 currentHolders ∪ holders 中的有效角色** | 避免无关角色当孤立噪音 |
| 4 | 旧 React 物品图有「同属」派生边 | **不画** | 派生弱关系易误导，非用户录入数据 |
| 5 | 旧 React 物品持有边 `物品 → 角色`（带箭头）；角色图持有边无箭头虚线 | **角色 → 物品，实线箭头，标「持有」** | 读作「角色 持有 物品」；三视图方向语义统一为 source→target |
| 6 | 旧 React `currentHolders` 为空才重放 holders | **同左**，并明确排序与 `lost` 语义 | 兼容旧数据；重放为空的真正失去场景仍为空 |
| 7 | 旧 React 地点 `located_in` 指向角色也画 地点→角色 | **`located_in` + character 翻转为 角色→地点**，其余保持 地点→目标 | 读作「角色 位于 地点」 |
| 8 | 现状固定 900×560 viewBox、拖拽 clamp 40px | **viewBox 跟随容器像素（默认 960×560）、画布高度 clamp、无边界夹取** | 自适应、适配后仍可拖 |
| 9 | 简报「节点名清晰可读，字号不随缩放糊掉」 | **节点名 13px、边标签 12px，屏幕定字号（反向缩放）** | 任意 zoom 下保持可读 |
| 10 | 简报「章节若可得」 | **不请求章节接口**，只用 `chapter` 数字；已删章节显示「章节已删除」 | 保持数据源只有三个列表接口 |
| 11 | 简报「搜索命中高亮并可定位/选中」 | 增加**结果列表（≤ 8）+ Enter 选首个 + 居中**；`Esc` 先清搜索再清选择 | 多命中时可选择 |
| 12 | 简报「重置布局」 | 重置布局**清选中/悬停、保留搜索词**；视口 resize 在 `user_moved == false` 时自动重新 fit | 行为可预期 |
| 13 | 现状边标签常显 | **默认收起**，悬停/选中/聚焦显示；**边数 ≤ 6 时常显** | 降噪，小图仍一目了然 |

> 未变更项：三视图名称、只读、无新依赖、无后端改动、`RelationGraphPanel(project_id: String)` 签名、`nm:entities-changed` 刷新机制、视觉身份规范。

---

## 13. 分工与顺序

| 角色 | 交付 | 约束 |
|---|---|---|
| 架构师 | 本契约 + `docs/design/README.md` 索引一行 | 不写实现；不改代码 |
| 前端设计师 | `apps/web-rs/src/features/graph/{mod,model,layout,view}.rs` + `styles/web-rs.css`（`.yz-graph-*`）+ `model/layout` 单测 | 按本契约；`cargo test --lib`、wasm32 check、`node apps/web-rs/build.mjs` 通过后回群报文件与结果；不碰后端与无关面板；不加依赖 |
| 测试工程师 | `.tmp/qa-graph/`：先抓现状基线截图，再按 §10.3 跑新验收（含夹具、故障注入、大夹具、只读断言），出报告与截图 | 临时端口 3799/3800 + 临时数据目录；不碰 38401 /「平和苍穹」 |
| 代码审查员 | 复核 `graph/` 与 CSS 的 P0/P1（方向/去重/布局有限值/只读/无字面色/无 cinnabar/键盘与 aria） | 只读 |
| 文档工程师 | 实现后把本契约状态改「已实施」、`docs/design/README.md` 同步、CHANGELOG `[Unreleased]` 追加条目 | 不 commit / push / 打包 |

全部按约定：**不 commit、不 push、不打包、不动用户正在运行的应用与数据。**
