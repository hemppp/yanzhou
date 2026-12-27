# 砚舟 · 章节管理重新设计（卷 / 节）

> 版本：v1（2026-12-21）
> 范围：`apps/web-rs`（章节栏 `features/writing/chapters.rs`）、`apps/server-rs/crates/domain`（`chapters.rs` / `volumes.rs`）、`packages/db`（项目库 schema）
> 状态：已实施（后端 + 前端 + 旧库兼容；TS 参考实现未同步，见 §6）

---

## 0. 结论摘要

把原来「一条扁平的章节列表」升级成 **卷 → 章** 两级结构：

| 层 | 说明 |
|---|---|
| **卷（Volume）** | 新表 `volumes`：`id / project_id / title / order / created_at / updated_at`。一本书可以有 0..N 卷；卷头可折叠，显示「N 章 · X 万字」 |
| **章（Chapter）** | 现有 `chapters` 表新增可空列 `volume_id`。`NULL` = 未分卷；有值时归入对应卷 |

关键约定：

1. **`chapters.order` 是全书全局序号，且等于展示顺序**：先按卷的 `order` 排卷，卷内按章的 `order` 排章，未分卷的章排在最后。移动、卷排序、删卷、回收站还原、章节重排会把活跃章节压紧为 1..N；软删除与新建章节可能暂时保留空洞（见 §3.1、§3.3）。
2. 卷只负责「分组 + 排序」；章节正文、快照、批注、实体关联、字数统计等一切既有逻辑不变。
3. 旧项目库自动兼容升级；旧客户端**只读兼容**（不传 `volumeId` 时行为与原来一致、全部未分卷、扁平列表；`GET` 接口多返回一个 `volumeId` 字段），旧客户端的重排接口在存在卷时会按卷分组归一化（见 §6）。
4. 首次新建卷时，自动把现有未分卷章节归入该卷（相当于「第一卷 = 现有章节」），避免出现「空卷在上、所有章节散落在未分卷」的尴尬。

---

## 1. 现状盘点（问题）

- 章节栏（`features/writing/chapters.rs`）只有扁平列表：序号 + 标题 + 字数 + 状态，没有分组，长篇写到几十上百章时很难定位。
- 数据层 `chapters` 只有全局 `order`，没有「卷」概念；`docs/design` 与旧版 React 实现里也没有卷的数据结构（旧版只在书架封面/大纲里出现过「卷一」字样）。
- 新建章节总是追加到全书末尾（`MAX(order)+1`），无法「在某一卷里新建」。
- 移动只有上移 / 下移一格，跨章节组调整要一格一格挪。

## 2. 目标与原则

1. **一眼看清结构**：卷头 + 卷内章节缩进，卷/章各自带数量与字数；卷可折叠。
2. **操作就近**：卷头上有「在本卷新建章节」；章行上有「移到其他卷」。
3. **顺序永远一致**：`chapters.order` 始终等于界面上的展示顺序（卷序 → 卷内章序 → 未分卷）。**移动章节、卷排序、删除卷、回收站还原、章节重排**会把活跃章节的 `order` 压紧为 1..N；软删除（移入回收站）不触发重排，新建章节只顺延插入点之后的章节，二者都会让活跃章节的 `order` 暂时保留空洞（如 1、3），直到下一次上述结构操作才压紧。默认章节名（`第X章`）按新序号重新生成只发生在「新建」时（与既有行为一致）。
4. **不破坏既有语义**：`chapters.order` 被伏笔 / 物品 / 角色等关联数据引用，重排语义与现有 `reorder` 接口保持一致（整表重新编号）。
5. **向后兼容**：旧项目库、旧请求体、旧前端调用全部照常工作。

## 3. 数据模型

### 3.1 新表 `volumes`（项目库）

```sql
CREATE TABLE IF NOT EXISTS `volumes` (
  `id` text PRIMARY KEY NOT NULL,
  `project_id` text NOT NULL,
  `title` text NOT NULL,
  `order` integer NOT NULL,
  `created_at` integer NOT NULL,
  `updated_at` integer NOT NULL
);
CREATE INDEX IF NOT EXISTS `idx_volumes_project_order` ON `volumes` (`project_id`, `order`);
```

### 3.2 `chapters` 新增列

```sql
ALTER TABLE chapters ADD COLUMN volume_id text;   -- NULL = 未分卷
CREATE INDEX IF NOT EXISTS idx_chapters_volume ON chapters (volume_id);
```

- 新项目库由 `packages/db/drizzle/project_tables.sql` 建好；旧项目库由 `apply_project_compat_patches`（Rust）与 `runProjectMigrations`（TS）自动补列 / 补表；`idx_chapters_volume` 索引由这两处兼容补丁在补列之后创建（不写进 `project_tables.sql`，否则旧库会在补列前因 `no such column: volume_id` 失败）。
- 不建外键：项目库内 `chapters` 的删除、软删、回收站逻辑都自己维护，保持与现有表一致的口径。

### 3.3 排序语义

展示顺序 = 扁平化顺序：

```
卷 1（按 volume.order）→ 该卷的章（按 chapter.order）
卷 2 → …
未分卷（volume_id IS NULL 或指向不存在的卷）→ 按 chapter.order
```

不变量：**移动章节、卷排序、删除卷、回收站还原、章节重排这五类结构操作完成后，按扁平化顺序把活跃章节的 `chapters.order` 压紧为 1..N**。软删除（移入回收站）与新建章节不触发整表重排，活跃章节的 `order` 允许保留空洞，直到下一次上述结构操作才统一压紧。各操作的行为：

| 操作 | 行为 |
|---|---|
| 新建卷 | `order = MAX(volume.order)+1`；若这是第一个卷，把现有未分卷章节全部归入（不改 `chapters.order`） |
| 新建章节（指定卷） | 插到该卷末尾（空卷则插到「前一个卷的最后一章」之后；前面没有章节则插到最前），其后章节 `order + 1`；未指定卷 → 追加到全书末尾（与原行为一致）。计算插入点、顺延、写入在同一事务内完成；不压紧既有空洞 |
| 移动章节到某卷 / 未分卷 | 该章移到目标分组末尾，整表按新扁平顺序重排 1..N（同一事务） |
| 卷排序（上移 / 下移） | `orderedIds` 必须是本项目全部卷的完整排列（缺项 / 重复 → 400）；卷 `order` 重排 1..N，章节按新卷序重排 1..N（同一事务） |
| 删除卷 | 卷内章节（含回收站里的）`volume_id` 置空（移到「未分卷」，排在最后）；剩余卷的 `order` 压成 1..N；整表重排章节 1..N（同一事务） |
| 还原章节（回收站） | 章节回到原卷的**末尾**，整表重排 1..N（避免软删除期间其它重排让旧 `order` 与活跃章节撞车） |
| 章节重排（既有接口） | `orderedIds` 必须是全部未删除章节的完整排列（缺项 / 重复 → 400）；按 `orderedIds` 下标重写 `order`，再按卷分组归一化（卷内相对顺序按传入顺序生效，但展示顺序始终 = 卷序 → 卷内章序 → 未分卷） |
| 软删除（移入回收站） | 只写 `deleted_at`，不重排；活跃章节 `order` 保留空洞，直到下一次移动 / 卷排序 / 删卷 / 还原 / 章节重排 |

默认标题规则（与章节既有规则同款）：

- 新建章节标题为空或形如 `第X章` → 按新 `order` 生成 `第一章 … 第十章` / `第 N 章`；
- 新建卷标题为空或形如 `第X卷` → 按卷 `order` 生成 `第一卷 … 第十卷` / `第 N 卷`。

## 4. API 设计（Rust 后端）

所有接口沿用现有约定：项目作用域优先读 `X-Project-Id` 头（创建 / 更新卷与章节的接口可回退到 body 的 `projectId`；删除、排序、移动、还原只读请求头），成功返回 `{ "data": ... }`，时间戳为毫秒。

### 4.1 卷

| 方法 | 路径 | 请求体 | 响应 |
|---|---|---|---|
| GET | `/api/volumes/projects/{project_id}` | — | `{ data: Volume[] }`（按 `order` 升序） |
| POST | `/api/volumes` | `{ projectId, title? }` | 201 `{ data: Volume }` |
| PUT | `/api/volumes/{id}` | `{ projectId?, title }` | `{ data: Volume }`（空串 → 400「卷名不能为空」） |
| DELETE | `/api/volumes/{id}` | — | `{ data: { success: true, movedChapters } }`（卷内章节移到未分卷；`movedChapters` 只统计活跃章节，回收站里的同卷章节也一并置空 `volume_id`） |
| PUT | `/api/volumes/{id}/reorder` | `{ orderedIds: string[] }` | `{ data: { success: true } }`（`orderedIds` 必须是全部卷的完整排列，否则 400） |

`Volume` JSON（camelCase）：

```json
{ "id": "…", "projectId": "…", "title": "第一卷", "order": 1, "createdAt": 1766…, "updatedAt": 1766… }
```

### 4.2 章节（增量）

- `Chapter` JSON 新增 `volumeId: string | null`；`CreateChapter` 接受可选 `volumeId`。
- `PUT /api/chapters/{id}/move`，请求体 `{ "volumeId": string | null }`：把章节移到目标卷末尾（`null` = 未分卷末尾），整表重排后返回 `{ data: Chapter }`。
- `POST /api/chapters/{id}/restore`：还原后把章节放到原卷末尾并重排全书 `order`（1..N）。
- `PUT /api/chapters/{id}/reorder`：`orderedIds` 必须是全部未删除章节的完整排列（缺项 / 重复 → 400），结果按卷分组归一化。
- 其余章节接口（列表 / 详情 / 更新 / 删除 / 回收站）路径与语义不变。

错误口径：缺少项目作用域 → 400；项目 / 卷 / 章节不存在或不属于当前项目 → 404（「项目不存在」/「卷不存在」/「章节不存在」）。

### 4.3 输入校验与一致性约定

- **卷名（`POST /api/volumes`）**：`title` 未提供或为空串 `""` → 按卷 `order` 自动命名（「第一卷」…）；非空时先 trim，再校验——trim 后为空（纯空白）→ 400「卷名不能为空」；包含控制字符 → 400「卷名不能包含控制字符」；超过 100 个 Unicode 字符 → 400「卷名不能超过 100 个字符」。形如「第X卷」的标题按默认名重新生成。
- **卷名（`PUT /api/volumes/{id}`）**：`title` 未提供 → 保持原名；提供时走同一套 trim + 校验（空串 / 纯空白 → 400「卷名不能为空」，控制字符、超长同上），不再自动命名。
- **章节更新不写 `order`**：`PUT /api/chapters/{id}` 的请求体仍可携带 `order`（兼容旧调用方），但会被忽略；章节顺序只能通过 `PUT /api/chapters/{id}/reorder` 或 `PUT /api/chapters/{id}/move` 修改，避免绕过「`orderedIds` 必须是完整排列」校验而破坏 1..N 不变量。
- **重排校验在事务内**：`PUT /api/volumes/{id}/reorder` 与 `PUT /api/chapters/{id}/reorder` 的「id 归属当前项目（404）」与「`orderedIds` 是完整排列（缺项 / 重复 → 400）」校验和写入在同一事务内完成。
- **项目绑定**：卷与章节的单条读取、更新、删除、移动、重排都按 `id + project_id` 查询，不属于当前项目一律 404。
- **`volumeId` 字段**：`Chapter` JSON 始终包含 `volumeId`，未分卷时为 `null`（`POST /api/chapters` 响应也返回 `volumeId: null`，不会省略该键）。

## 5. 交互设计（`apps/web-rs` 章节栏）

```
┌ 章节                            12 章 ┐
│ ┌────────────────────────────────────┐ │
│ │ ▾ 第一卷 · 山雨欲来   3 章 · 1.2 万字 │ │  ← 卷头（整行可点折叠）
│ │     1  第一章 山雨欲来   3200 字 草稿  │ │
│ │     2  第二章 夜雨       …          │ │
│ │     ＋ 在本卷新建章节                │ │
│ ├────────────────────────────────────┤ │
│ │ ▾ 第二卷              2 章 · 0.8 万字 │ │
│ │     …                              │ │
│ ├────────────────────────────────────┤ │
│ │ ▾ 未分卷              2 章 · 0.3 万字 │ │  ← 仅当存在卷且存在未分卷章节时显示
│ └────────────────────────────────────┘ │
│ ────────────────────────────────────── │
│ [＋ 新建章节]  [＋ 新建卷]         [🗑]  │
└────────────────────────────────────────┘
```

- **没有卷时**：保持原来的扁平列表（不显示「未分卷」头），老项目打开零变化。
- **卷头**：折叠箭头、卷名、`N 章 · X 万字`；悬停出现 `↑ ↓`（卷排序）、`＋`（在本卷新建章节）、`✎`（重命名）、`✕`（删除卷，卷内章节移到未分卷）。
- **章行**：沿用现有样式（序号、标题、字数、状态、标签）；悬停出现 `↑ ↓`（在所在分组内移动）、`⇄`（展开卷下拉：未分卷 + 各卷，选中即移动；没有任何卷时不显示）、`✎`（重命名）、`✕`（移入回收站）。
- **新建章节**：底部「＋ 新建章节」展开表单（标题输入 + 所属卷下拉，默认选中当前章节所在卷——当前章节未分卷就是未分卷——没有选中章节时取最后一个卷，否则未分卷）；卷头上的 `＋` 直接以该卷为默认值打开表单。
- **新建卷**：底部「＋ 新建卷」展开卷名输入（留空自动命名「第 N 卷」）。
- **回收站**：沿用原弹窗；从回收站还原的章节回到原来的卷（`volume_id` 保留）。

## 6. 兼容与迁移

- 旧项目库：`project_pool` 每次打开都会执行 `project_tables.sql`（`CREATE TABLE IF NOT EXISTS volumes` 生效）+ `apply_project_compat_patches`（补 `chapters.volume_id` 列与索引）；TS 侧 `runProjectMigrations` 同样补列。
  - **注意**：`idx_chapters_volume` 索引不能写在 `project_tables.sql` 里——旧库的 `chapters` 还没有 `volume_id` 列，而该脚本在兼容补列之前整段执行（TS 侧包在事务里，一条失败整体回滚）。索引统一由两侧的兼容补丁在补列之后创建。
- 旧数据：所有既有章节 `volume_id = NULL`，展示为扁平列表；新建第一个卷时自动归入该卷。
- 旧客户端（React 版前端 / 旧脚本）：**只读兼容**。
  - 不传 `volumeId` 时创建章节的落库行为与原来一致；多出来的 `volumeId` 字段会被忽略。
  - 旧 React 前端只认扁平列表，跨卷边界的上移 / 下移仍会调 `/api/chapters/{id}/reorder`：后端会按卷分组归一化（卷内相对顺序生效、分组顺序不变），不会写出与卷分组矛盾的 `order`；但它看不到卷，**不能**用来做跨卷移动，跨卷请用新前端或 `PUT /api/chapters/{id}/move`。
- TS 参考实现（`apps/server` 的章节路由）本次未加卷接口，仅共享 schema；**卷管理仅在 Rust 后端（`apps/server-rs`）+ `web-rs` 前端可用**。以 TS 后端（`pnpm dev:all` / `pnpm start:server`）或旧 React 前端启动时，`/api/volumes/*` 与 `PUT /api/chapters/{id}/move` 均不存在（404），章节栏只显示扁平列表。

### 6.1 已知风险：按章节序号引用的关联数据（存量设计，本次未改）

`foreshadows.seed_chapter / payoff_chapter`、`timeline_events.chapter`、`story_events.chapter`、`items / characters / locations.chapters`（JSON 数组）、`credit_transactions.chapter` 存的是**章节序号（order）**而不是章节 id。既有系统里上移 / 下移（`reorder`）就会触发整表重新编号；本次新增的跨卷移动、卷排序、删卷、卷内插队新建、回收站还原同样会批量重排 `order`，因此这些引用会跟着指到别的章。

> **2026-12-24 更新**：`characters.chapters` 已改为存**章节 id**（旧序号数据在原项目库打开时幂等迁移，见 `docs/design/character-module-p0-contract.md` §3.6 / §5.1）。
>
> **2026-12-27 更新**：`characters.relations/states`、`items.chapters/holders/states`、`locations.chapters/relations`、`credit_transactions.chapter_id` 均已改为按**章节 id** 存储并幂等迁移（见 `docs/design/chapter-deletion-impact-contract.md`）；仍按 `order` 的只剩 `foreshadows.seed_chapter/payoff_chapter`、`timeline_events.chapter`、`story_events.chapter`，本节风险仅对其适用。

- 短期：保持与既有 `reorder` 一致的语义（整表重编号），不做静默改写；本风险已在设计稿中登记。
- 后续建议：重排时用「旧 order → 新 order」映射同步迁移上述引用，或长期把引用改为章节 id（需要一次数据迁移 + 各模块读写改造，另行排期）。

## 7. 测试与验收

**Rust 集成测试**（`apps/server-rs/crates/domain/tests/volumes.rs`）

- 卷 CRUD：默认命名（第一卷 / 第二卷…）、空标题、重命名空串 400、缺失项目 400 / 404；
- 首个卷自动收纳未分卷章节；后续卷不收纳；
- 在卷内新建章节：插到该卷末尾、后续章节顺延、默认标题按新序号生成；空卷 / 中间空卷 / 前序卷全空时的插入点；
- 移动章节：卷 → 卷、卷 → 未分卷、未分卷 → 卷，整表重排为 1..N；非法卷 404；
- 卷排序：上移 / 下移后卷 `order` 与章节 `order` 同步重排；部分 / 重复 `orderedIds` → 400；
- 删除卷：章节回到未分卷并排在最后，整表重排；删除中间卷后剩余卷 `order` 压成 1..N，新建卷默认名正确；
- 回收站还原：软删除 → 其它章节重排 → 还原，章节回到原卷末尾且 `order` 唯一连续；
- 章节重排与卷并存：完整排列校验、卷内相对顺序生效、跨卷重排归一化；
- 旧项目库迁移：`apps/server-rs/crates/db/src/lib.rs` 的 `project_pool_upgrades_legacy_db_for_volumes`（旧 schema 建库 → 自动补 `volume_id` / `volumes` / 索引，数据保留，重复打开幂等）。

**前端**

- `cargo check --target wasm32-unknown-unknown` 通过；`node apps/web-rs/build.mjs` 构建通过。
- 手工验收：新建卷 → 自动收纳 → 折叠 / 展开 → 卷内新建 → 跨卷移动 → 卷排序 → 删除卷 → 回收站还原。
