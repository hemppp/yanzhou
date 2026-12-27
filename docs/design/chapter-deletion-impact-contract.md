# 章节删除影响与章节引用 ID 化契约

> 版本：v1（2026-12-25）
> 范围：`apps/server-rs/crates/domain/src/{chapters,chapter_impact,characters,items,credits,locations,foreshadows}.rs`、`apps/server-rs/crates/db/src/lib.rs`、`packages/db/drizzle/project_tables.sql`、`apps/web-rs/src/features/{writing,entities,credits,detection}`
> 状态：已实施（2026-12-27 与工作区代码对齐）；前后端共同依据
> 关联：`docs/design/character-module-p0-contract.md`（P0 关系语义 / 出场章节 ID 化）、`docs/design/chapter-volume-management-design.md` §6.1（按章序号引用的存量风险）、`.tmp/chapter-deletion-brief.md`（工作简报）

---

## 0. 结论摘要

1. **一个 planner，两种范围**：新增 `domain/src/chapter_impact.rs` 的 `plan_chapter_cleanup(conn, project_id, chapter, scope)`（只读、确定性）产出统一的 `Impact` + 待执行的变更集。`scope = Delete` 用于 `GET delete-impact` 与 `DELETE`（软删）；`scope = ContentCleared` 用于 `update_chapter` 清空正文联动，**只清理现有级联本来就会清理的类别**（§5.5），不删积分流水 / 角色状态 / 关系锚点 / 物品状态。预览与实删的数字、顺序、文案完全一致。
2. **删章即级联**：保持现有语义——「移入回收站」即清理全部章节关联；还原只恢复章节本身，不恢复已清理的关联（响应 `cascadeRestored: false`，UI 明示）。
3. **策略**（逐条核对过代码）：

   | 类别 | 策略 | 说明 |
   |---|---|---|
   | 时间线事件 / 故事事件 | 删除 | 按 `chapter = order` 命中（已知限制，见 §10） |
   | 系统积分流水 | **删除** | 按 `chapter_id` 命中，旧行 `chapter_id IS NULL` 按 `chapter = order` 兜底；报告每个持有者「删除笔数 + 结余前→后」 |
   | 伏笔 | 播种删除 / 回收置空 | 现状不变，报告描述摘要 |
   | 角色实体 | **保留** | 移除 `chapters` 出场引用、删除本章 `states` 条目、清空本章 `relations` 锚点 |
   | 物品实体 | **保留（不再静默删除）** | 清空本章 `chapters` / `holders` / `states`，重算 `current_holders` |
   | 地点实体 | 保留 | 移除本章 `chapters` 引用；`Delete` 模式清空本章 `relations` 锚点（关系保留） |
   | 批注 / 划线 / 快照 / 笔记 / 大纲关联 / 写作统计 / AI 会话 | 软删阶段保留 | 便于还原；硬删 / 清空回收站时随章节删除（详见 §3、§5） |

4. **章节引用 ID 化（本批）**：角色 `relations[].chapter` / `states[].chapter` → `chapterId`；物品 `chapters[]` → 章节 id 字符串、`holders[].chapter` / `states[].chapter` → `chapterId`；地点 `chapters[]` → 章节 id 字符串、`relations[].chapter` → `chapterId`；`credit_transactions` 新增 `chapter_id` 并回填。旧数据在项目库打开时幂等迁移；无法映射的旧引用按 §7.3 清理并记 warn 日志。
5. **可解释**：`chapter_delete_logs` 保存每次删除（及清空正文联动清理）的 `Impact`；回收站可回看，硬删 / 清空回收站后日志仍可读（按项目保留最近 500 条）。
6. **已知限制**：`foreshadows.seed_chapter/payoff_chapter`、`timeline_events.chapter`、`story_events.chapter` 仍按 `order` 存储，本次只按 order 命中并报告，不迁移（§10.1）。

---

## 1. 现状盘点（代码依据）

> 行号会漂移，以符号名为准。以下均已对照 `apps/server-rs` 当前代码核实。
> 本节是**设计时的现状基线（2026-12-25）**；实施后的行为以 §2–§7 为准（地点章节引用与关系锚点现已 ID 化，见 §3 / §7.2）。

| 现状 | 位置 |
|---|---|
| 级联入口 `cascade_clean_chapter_relations(pool, project_id, chapter_id, chapter_order)`：自带事务；处理事件（order）、items（order，**空则删物品**）、characters.chapters（id）、locations.chapters（order）、foreshadows（order） | `domain/src/chapters.rs` |
| `credit_transactions.chapter` **完全未处理**（`domain/src/credits.rs` 没有删除联动） | `domain/src/chapters.rs`、`credits.rs` |
| 角色 `states[]`、`relations[].chapter` 存数字章序号，未参与级联、未参与迁移；`backRelations` 原样复制 `chapter` | `domain/src/characters.rs` `sanitize_relation`、`back_relations_by_character`、`migrate_character_json_references` |
| 物品 `chapters` / `holders` 按数字 order 匹配；`states` 未处理；`current_holders` 由 `recompute_current_holders` 按 `holder.chapter` 排序推导 | `domain/src/chapters.rs`、`characters.rs` `derive_current_holders` |
| `chapters.order` 会被重排：`create_chapter` 插入点之后 `order + 1`；`reorder_chapters`、`move_chapter`、`restore_chapter`、卷排序 / 删卷走 `renumber_chapters_by_volumes` 压紧为 1..N；软删不重排（留空洞） | `domain/src/chapters.rs`、`volumes.rs` |
| 清空正文联动：`update_chapter` 在 `word_count > 20 → <= 20` 时调用 `cascade_clean_chapter_relations`（章节不删、不重排） | `domain/src/chapters.rs` `update_chapter` |
| 软删幂等：已软删章节再次 `DELETE` 直接成功；`DELETE ?hard=true` 要求先软删；`empty_trash` 与 30 天过期清理只 `DELETE FROM chapters`，不重复级联 | `domain/src/chapters.rs` `soft_delete_chapter_row`、`hard_delete_chapter_row`、`empty_trash`、`cleanup_expired_chapters` |
| 项目库连接 `foreign_keys(true)`：硬删章节时 `annotations` / `earmarks` / `snapshots` / `text_markers` 由 FK `ON DELETE CASCADE` 删除，`notes.linked_chapter_id` 由 FK `ON DELETE SET NULL` 置空 | `db/src/lib.rs` `open_pool`、`packages/db/drizzle/project_tables.sql` |
| 迁移钩子：`apply_project_compat_patches` 每次 `project_pool` 打开项目库执行；`migrate_character_json_references` 目前只迁移 `characters.chapters` 与清洗 `characters.relations`（保留数字 `chapter`），不改 `updated_at` | `db/src/lib.rs` |
| 前端删除章节：点删除直接 `DELETE`，无预览、无确认弹窗；回收站只有「还原 / 彻底删除」 | `web-rs/src/features/writing/chapters.rs` |
| 前端关系表单按数字章序号提交 `chapter`；积分表单硬编码 `chapter: 1`；积分表按 `c.chapter` 排序并显示「第 N 章」 | `web-rs/src/features/entities/panel.rs`、`characters.rs`、`credits/mod.rs` |
| detection 前端原写物品 `chapters: [chapter_order]`（数字）；写地点 / 事件用 order（实施后：角色 / 物品 / 地点 `chapters` 均写章节 id，事件仍用 order，见 §7.6） | `web-rs/src/features/detection/api.rs` |
| 现有测试断言「孤儿物品删除」：`item-orphan` 期望被删 | `domain/tests/chapters.rs` `chapter_soft_delete_cascades_relations` |

---

## 2. 口径与策略矩阵

### 2.1 匹配规则（planner 唯一口径）

`chapter` 指被删章节当前行（`id`、`order`、`title`、`word_count`、`volume_id`）。

| 数据 | 命中条件 |
|---|---|
| `characters.chapters[]` | 条目为字符串且 `== chapter.id`；旧数据数字 `== chapter.order`（防御，迁移后不应存在） |
| `characters.relations[]` | `chapterId == chapter.id`；或（无 `chapterId` 时）旧数字 `chapter == chapter.order` |
| `characters.states[]` | 同上 |
| `items.chapters[]` | 字符串 `== chapter.id`；或数字 `== chapter.order` |
| `items.holders[]` / `items.states[]` | `chapterId == chapter.id`；或（无 `chapterId` 时）旧数字 `chapter == chapter.order` |
| `locations.chapters[]` | 字符串 `== chapter.id`；或旧数字 `== chapter.order`（防御，迁移后不应存在） |
| `locations.relations[]` | `chapterId == chapter.id`；或（无 `chapterId` 时）旧数字 `chapter == chapter.order` |
| `timeline_events.chapter` / `story_events.chapter` | `chapter == chapter.order` |
| `foreshadows.seed_chapter` / `payoff_chapter` | `== chapter.order`（`seed` 优先：同一条两者都命中时按 seed 处理） |
| `credit_transactions` | `chapter_id == chapter.id`；或 `chapter_id IS NULL AND chapter == chapter.order`。**`chapter_id` 非空时绝不按数字兜底** |

> 旧数字匹配统一经 `integral_i64`：JSON 整数或**整值浮点**（如 `3.0`）都按 `3` 匹配；非整值 / 超出 `i64` 不命中。锚点类字段只要存在 `chapterId` 键（即使为空串或非字符串）就只按 id 命中，不回退到数字 `chapter`。

### 2.2 各数据的具体变更

| 数据 | 变更 | 实体 |
|---|---|---|
| `timeline_events` / `story_events` | 删除命中的行 | 删除 |
| `credit_transactions` | 删除命中的行 | 删除（余额实时派生） |
| `foreshadows` | `seed_chapter` 命中 → 删除整条；`payoff_chapter` 命中 → `payoff_chapter = NULL`，其余字段保留 | 部分删除 / 保留 |
| `characters` | `chapters[]` 移除命中项；`states[]` 删除命中条目；`relations[]` 命中条目只删除 `chapter` / `chapterId` 键（关系保留）；`updated_at = now` | **保留** |
| `items` | `chapters[]` 移除命中项；`holders[]` 删除命中条目；`states[]` 删除命中条目；按剩余 holders 重算 `current_holders`；`updated_at = now`。**即使三者为空也不删除物品** | **保留** |
| `locations` | `chapters[]` 移除命中项；`relations[]` 命中条目只删除 `chapter` / `chapterId` 键（关系保留）；`updated_at = now` | **保留** |
| `annotations` / `earmarks` / `snapshots` / `text_markers` | 软删不动；硬删删除（FK + 显式兜底） | 软删保留 / 硬删删除 |
| `notes.linked_chapter_id` | 软删不动；硬删置 NULL（FK + 显式兜底） | 同上 |
| `outline_nodes.linked_chapter_ids`、`writing_stats.chapter_id`、`ai_conversations.chapter_id` | 始终保留（id 引用；还原后重新关联；统计 / 会话属历史） | 保留 |

> 上表为 `scope = Delete`（删章）口径。`scope = ContentCleared`（清空正文联动，§5.5）只执行其中 `timeline_events` / `story_events`、`foreshadows`、`characters.chapters[]`、`locations.chapters[]`、`items.chapters[]` + `items.holders[]` 五项；**不删 `credit_transactions`、不删 `characters.states[]`、不清 `characters.relations[]` 锚点、不清 `locations.relations[]` 锚点、不删 `items.states[]`**，且物品同样保留。

### 2.3 积分方向与结余

- 结余定义与前端一致：`Σ gain − Σ spend`（`gift` 不影响余额），按持有者（`character_id`）分别计算。
- 删除 `gain` → 余额减少 `amount`；删除 `spend` → 余额增加 `amount`；删除 `gift` → 余额不变。
- 报告给「删除前结余（该角色全部流水）→ 删除后结余」，其中 `delta = 删除后 − 删除前`。
- 金额格式：整数不带小数点，非整数最多 2 位小数（与积分页现有展示一致）。

### 2.4 执行时机

- **移入回收站（软删）即执行级联**；还原不恢复（`cascadeRestored: false`）。UI 确认弹窗必须明示。
- 硬删 / 清空回收站 / 30 天过期清理：**不再重复级联**，只删除章节行及章节自有子表（§5）。
- `update_chapter` 清空正文联动：使用 planner 的 **`ContentCleared` 安全范围**（只清现有级联类别，不删积分 / 状态 / 关系锚点，§5.5）。

---

## 3. 全量章节引用清单

> 「软删」= 移入回收站；「硬删」= `?hard=true` / 清空回收站 / 过期清理。`order` 表示存章序号，`id` 表示存章节 id，`json` 表示 JSON 列内字段。

| # | 位置 | 引用方式 | 现状软删 | 本次策略 | Impact section | 本次迁移 |
|---|---|---|---|---|---|---|
| 1 | `chapters`（本体） | — | 标记 `deleted_at` | 不变 | `chapter` | — |
| 2 | `timeline_events.chapter` | INTEGER `order`，可空 | 按 order 删除 | 不变（按 order 命中并报告） | `events` | 不迁移（限制 §10.1） |
| 3 | `story_events.chapter` | INTEGER `order` | 按 order 删除 | 同上 | `events` | 不迁移 |
| 4 | `characters.chapters` | JSON `id[]` | 按 id 移除，保留角色 | 不变 | `characters` | 已完成（P0） |
| 5 | `characters.relations[].chapter` | JSON 数字 `order` | 未处理 | 清空锚点（保留关系）；存储改 `chapterId` | `characters` | **本次：→ `chapterId`** |
| 6 | `characters.states[].chapter` | JSON 数字 `order` | 未处理 | 删除本章条目；存储改 `chapterId` | `characters` | **本次：→ `chapterId`** |
| 7 | `characters.backRelations[].chapter` | 派生只读 | 随 `relations` | 不落库；投影补 `chapter`（见 §7.4） | — | — |
| 8 | `items.chapters[]` | JSON 数字 `order` | 按 order 移除；空则**删物品** | 移除本章引用，**保留物品** | `items` | **本次：→ id 字符串** |
| 9 | `items.holders[].chapter` | JSON 数字 `order` | 按 order 移除 | 删除本章流转记录；重算 `current_holders` | `items` | **本次：→ `chapterId`** |
| 10 | `items.states[].chapter` | JSON 数字 `order` | 未处理 | 删除本章条目 | `items` | **本次：→ `chapterId`** |
| 11 | `items.current_holders` | JSON 角色 id 数组（派生） | 重算 | 按剩余 holders 重算（§7.5） | `items` | 派生 |
| 12 | `locations.chapters[]` | JSON 章节 `id` 字符串（旧数据数字 `order` 兼容） | 按 order 移除，保留地点 | 按 `id` 移除，保留地点（防御性兼容旧数字 order） | `locations` | **本次：数字 → id 字符串** |
| 13 | `locations.relations[].chapter` | JSON 数字 `order` | 未处理 | 清空锚点（保留关系）；存储改 `chapterId` | `locations` | **本次：→ `chapterId`** |
| 14 | `locations.states` | JSON，无章节引用约定 | 不处理 | 不处理 | — | — |
| 15 | `credit_transactions.chapter` | INTEGER `order` | **未处理** | **删除本章流水**；报告结余 | `credits` | **本次：加 `chapter_id` 并回填** |
| 16 | `foreshadows.seed_chapter` | INTEGER `order` | 命中删除 | 不变 | `foreshadows` | 不迁移（限制 §10.1） |
| 17 | `foreshadows.payoff_chapter` | INTEGER `order`，可空 | 命中置空 | 不变 | `foreshadows` | 不迁移 |
| 18 | `foreshadows.seed_annotation_id` / `payoff_annotation_id` | 批注 id | 不处理 | 不处理（软删批注仍在） | — | — |
| 19 | `annotations.chapter_id` | TEXT `id`，FK CASCADE | 保留 | 软删保留；硬删删除 | `notes` | — |
| 20 | `earmarks.chapter_id` | TEXT `id`，FK CASCADE | 保留 | 同上 | `notes` | — |
| 21 | `snapshots.chapter_id` | TEXT `id`，FK CASCADE | 保留 | 同上 | `notes` | — |
| 22 | `text_markers.chapter_id` | TEXT `id`，FK CASCADE | 保留 | 同上 | `notes` | — |
| 23 | `notes.linked_chapter_id` | TEXT `id`，FK SET NULL | 保留 | 软删保留；硬删置 NULL | `notes` | — |
| 24 | `outline_nodes.linked_chapter_ids` | JSON `id[]` | 保留 | 始终保留（还原后可重新关联） | `notes` | — |
| 25 | `writing_stats.chapter_id` | TEXT `id` | 保留 | 始终保留（历史统计） | `notes` | — |
| 26 | `ai_conversations.chapter_id` | TEXT `id` | 保留 | 始终保留（历史会话） | `notes` | — |
| 27 | `chapters.volume_id` | 卷 id | — | 不涉及（卷删除走 `volumes.rs`） | — | — |
| 28 | `reference_books.chapters` / `current_chapter` | 参考书自身章节 | — | 不涉及（不是项目章节） | — | — |
| 29 | `plugin_kv` / `agent_memory` / `memory_audit` / `fact_conflicts` | 无章节字段 | — | 不涉及 | — | — |

> `items.relations`（物品间关系）与 `characters.relations` 不同，当前没有 `chapter` / `chapterId` 约定，不在本次范围。
>
> 「Impact section」列中的 `notes` 表示规划/保留分组，不是 §4.5 的 Impact section：Impact 不输出 `notes` 类别；这些表要么软删保留、要么硬删清理，均不计入 `sections`。

---

## 4. 后端 API 契约

沿用既有约定：项目作用域走 `X-Project-Id`；成功 `{ "data": ... }`；错误 `{ "error": { "code", "message" } }`；时间戳毫秒；字段 camelCase。

### 4.1 `GET /api/chapters/{id}/delete-impact`

只读计算，不落库、不写日志。需 `X-Project-Id`。

- 活跃章节：按当前数据运行 planner，返回 `alreadyDeleted: false`、`logId: null`、`reportSource: "computed"`。
- 回收站章节（`deleted_at IS NOT NULL`）：若有最近一条删除日志 → 返回保存的 `impact`（`logId` 为该日志 id，`reportSource: "saved"`）；否则按当前数据计算（`reportSource: "computed"`）。两种情况 `alreadyDeleted: true`。
- 章节行不存在（含已硬删）→ 404「章节不存在」。要回看已硬删章节用 §4.2。

响应：

```json
{
  "data": {
    "impact": { /* §4.4 Impact */ },
    "alreadyDeleted": false,
    "logId": null,
    "reportSource": "computed"
  }
}
```

### 4.2 `GET /api/chapters/{id}/delete-log`

返回该章节**最近一次**清理报告（按 `created_at DESC, rowid DESC`）。不要求章节行仍存在（硬删 / 清空回收站后仍可读）。

- 无日志 → 404「暂无删除记录」。
- 缺 `X-Project-Id` → 400「缺少 projectId（应在 X-Project-Id 头部中提供）」；项目不存在 → 404「项目不存在」。

响应：

```json
{
  "data": {
    "logId": "…",
    "chapterId": "ch-5",
    "chapterTitle": "第五章 夜雨",
    "chapterOrder": 5,
    "wordCount": 3200,
    "reason": "delete",
    "createdAt": 1766630400000,
    "alreadyDeleted": true,
    "reportSource": "saved",
    "impact": { /* §4.4 */ }
  }
}
```

- `reason`：`"delete"`（软删 / 硬删）| `"content_cleared"`（清空正文联动，§5.5）。
- `alreadyDeleted`：章节行不存在或 `deleted_at IS NOT NULL` 时为 `true`。

### 4.3 `DELETE /api/chapters/{id}`

现有接口扩展响应；请求 / 错误口径不变（缺 header 400、章节不存在 404、`?hard=true` 且活跃 → 400「请先移入回收站」）。

**软删（无 `hard=true`）**：

- 首次：同一事务内 `BEGIN → 重读章节行 → plan → apply → UPDATE deleted_at → INSERT chapter_delete_logs → COMMIT`。响应：

```json
{
  "data": {
    "success": true,
    "hard": false,
    "alreadyDeleted": false,
    "logId": "log-uuid",
    "reportSource": "computed",
    "impact": { /* 与事务内 planner 结果逐字段一致，并原样写入日志 */ }
  }
}
```

- 幂等（已软删）：不重复级联、不新增日志；返回最近一条日志（`logId`、`impact`、`reportSource: "saved"`）；若该旧章节没有日志（功能上线前已软删的存量）→ 按当前数据计算（`reportSource: "computed"`、`logId: null`）。`alreadyDeleted: true`。

**硬删（`?hard=true`）**：

- 不重复级联；返回最近一条日志的 `impact`（无日志则按删除前的当前数据计算，`logId: null`、`reportSource: "computed"`），`alreadyDeleted: true`、`hard: true`。
- 章节行删除后日志保留。

响应形状与软删相同，`hard: true`。

### 4.4 Impact 结构

```json
{
  "chapter": {
    "id": "ch-5",
    "title": "第五章 夜雨",
    "order": 5,
    "wordCount": 3200,
    "volumeId": "vol-1"
  },
  "wordCountDelta": -3200,
  "sections": [ /* §4.5 */ ],
  "summary": {
    "sections": 6,
    "records": 11,
    "entitiesAffected": 8,
    "creditsDeleted": 3,
    "itemsKept": 2
  },
  "notes": [
    "角色、物品、地点实体保留，只清理本章关联；还原章节不会恢复这些关联。",
    "批注、划线、快照、文本标记随章节保留，硬删或清空回收站时删除；笔记解除章节关联；大纲关联、写作统计与 AI 会话保留。",
    "伏笔的播种章节命中会删除整条伏笔；回收章节命中只置空回收章节。",
    "系统积分按流水实时派生，删除本章流水后结余相应变化。"
  ]
}
```

- `chapter` / `wordCountDelta`：删除时的快照；`wordCountDelta = -chapter.wordCount`。
- **Impact 不含时间戳**：预览与实删必须逐字段相等（QA 直接做 JSON 深比较）；时间在日志行 `createdAt`。
- `notes`：固定中文说明（顺序固定），UI 在弹窗 / 报告底部渲染；后续改文案只改后端常量。
  - `scope = Delete`：4 条（见上方示例）。
  - `scope = ContentCleared`：3 条，且不出现积分相关说明：
    1. `清空正文只清理事件、伏笔、角色出场引用、地点引用与物品章节/流转引用；不删除积分流水、角色状态、关系锚点与物品状态。`
    2. `角色、物品、地点实体保留，只清理本章关联。`
    3. `伏笔的播种章节命中会删除整条伏笔；回收章节命中只置空回收章节。`
- `summary`：
  - `sections`：非空 section 数；
  - `records`：所有 section 的 `count` 之和；
  - `entitiesAffected`：受影响实体去重数 = 各 section 全部受影响条目的 `id` 去重（credits 用持有者角色 id；空字符串 `id` 不计入实体；`entitiesAffected` 按**完整数据**计算，不受 `entries` 截断影响）；
  - `creditsDeleted`：删除的积分流水笔数；
  - `itemsKept`：受影响的物品数（= items section 的 `count`）。

### 4.5 Sections

固定顺序：`credits` → `events` → `foreshadows` → `characters` → `items` → `locations`。**空 section 省略**（`sections` 只含有内容的类别；若全为空则 `sections: []`，`summary` 全 0）。

- `scope = Delete`（删章 / 回收站报告）：可出现全部 6 类。
- `scope = ContentCleared`（清空正文联动）：只可能出现 `events` / `foreshadows` / `characters` / `items` / `locations`，**绝不出现 `credits`**；`characters` 的 `detail` 只有「出场引用 -N（保留角色）」（无状态、无关系锚点）；`items` 的 `detail` 只有「章节引用 / 流转记录（保留物品）」（无「状态」）。

每个 section：

```json
{
  "key": "credits",
  "label": "系统积分",
  "policy": "delete",
  "count": 3,
  "entries": [ /* 每条 { id?, name, detail, ...扩展字段 } */ ]
}
```

- `policy`：`"delete"`（删除）| `"keep"`（保留实体）| `"mixed"`（部分删除）。
- `count`：该类别被删除 / 清理的记录数；`credits` 为删除的流水笔数，其余为受影响实体数（`entries` 截断时 `count` 仍为真实总数）。
- `entries` 每类最多 100 条（`MAX_IMPACT_ENTRIES_PER_SECTION = 100`）；超过时 section 增加 `"truncated": true`，`count` 仍为真实总数。截断规则前后端 / 预览 / 日志完全一致。
- 排序（保证预览 == 实删的字节级确定性）：
  - `credits`：按持有者 `name` 升序，再按 `id` 升序；
  - `events`：时间线事件在前、故事事件在后，各自按 `id` 升序；
  - `foreshadows`：按 `id` 升序；
  - `characters` / `items` / `locations`：按 `name` 升序，再按 `id` 升序。

各类别字段：

**`credits`** — label「系统积分」，policy `delete`：

```json
{
  "id": "char-shen",
  "name": "沈砚",
  "detail": "删除 3 笔（获得 1 笔 +50 / 消耗 1 笔 -20 / 赠予 1 笔），结余 120 → 90",
  "deletedCount": 3,
  "gainAmount": 50,
  "spendAmount": 20,
  "giftCount": 1,
  "balanceBefore": 120,
  "balanceAfter": 90,
  "delta": -30
}
```

- 每个持有者一条；`id` = `character_id`（空 / NULL 时为 `""`）。
- `name`：角色存在 → 角色名；`character_id` 为空 / NULL →「未指定角色」；角色不存在 →「未知角色」。
- `detail` 组成：`删除 {deletedCount} 笔（{获得 a 笔 +X / 消耗 b 笔 -Y / 赠予 c 笔}），结余 {before} → {after}`；只列非零项，用 ` / ` 连接；`gift` 不写金额。
- 数值字段均为 JSON number（整数不带 `.0`）。

**`events`** — label「事件」，policy `delete`：

```json
{ "id": "tl-1", "name": "夜雨遇袭", "detail": "时间线事件" }
{ "id": "se-1", "name": "玉佩易主", "detail": "故事事件" }
```

- `name` = 标题（trim；空标题用「未命名事件」）。

**`foreshadows`** — label「伏笔」，policy `mixed`：

```json
{ "id": "fs-1", "name": "玉佩上的裂纹……", "detail": "播种章节命中：整条伏笔删除" }
{ "id": "fs-2", "name": "老人留下的半张地图……", "detail": "回收章节命中：回收章节置空，伏笔保留" }
```

- `name` = `description` trim 后取前 24 个字符（超出加 `…`；空描述用「（无描述）」）。

**`characters`** — label「角色」，policy `keep`：

```json
{
  "id": "char-shen",
  "name": "沈砚",
  "detail": "出场引用 -1；状态 -1（年龄）；关系锚点 -1（师徒 → 李四）（保留角色）"
}
```

- `detail` 只列非零项，用 `；` 连接，末尾固定 `（保留角色）`：
  - `出场引用 -N`（从 `chapters[]` 移除的条数）；
  - `状态 -N（字段1、字段2…）`（`field` / `attribute`，缺省「状态」；最多列 2 个，其余用「等 N 条」）；
  - `关系锚点 -N（类型 → 对方名）`（最多列 2 条，其余用「等 N 条」；对方名取角色名，找不到用 `targetId`）。

**`items`** — label「物品」，policy `keep`：

```json
{
  "id": "item-yu",
  "name": "玉佩",
  "detail": "章节引用 -1；流转记录 -1（沈砚）；状态 -1（保留物品）"
}
```

- `detail` 只列非零项，用 `；` 连接，末尾固定 `（保留物品）`：
  - `章节引用 -N`；
  - `流转记录 -N（角色名1、角色名2…）`（最多列 2 个，其余「等 N 条」）；
  - `状态 -N`。

**`locations`** — label「地点」，policy `keep`：

```json
{ "id": "loc-temple", "name": "破庙", "detail": "章节引用 -1；关系锚点 -1（nearby → 渡口）（保留地点）" }
{ "id": "loc-ferry", "name": "渡口", "detail": "章节引用 -1（保留地点）" }
```

- `detail` 只列非零项，用 `；` 连接，末尾固定 `（保留地点）`：
  - `章节引用 -N`（从 `chapters[]` 移除的条数）；
  - `关系锚点 -N（类型 → 对方名）`（仅 `Delete` 模式；最多列 2 条，其余用「等 N 条」；对方名按 `targetKind` 取角色名或地点名，找不到用 `targetId`）。
- `ContentCleared` 只清 `chapters[]`，不输出「关系锚点」，也不改动 `relations[]`。

### 4.6 `POST /api/chapters/{id}/restore`

响应在现有 `Chapter` 字段之外新增：

```json
{
  "data": {
    "id": "ch-5",
    "…": "Chapter 原有字段不变",
    "cascadeRestored": false,
    "deleteLogId": "log-uuid"
  }
}
```

- `cascadeRestored` 恒为 `false`（还原不恢复关联）。
- `deleteLogId`：最近一条日志 id；无日志为 `null`。
- 行为不变：`UPDATE deleted_at = NULL` + `renumber_chapters_by_volumes`（原卷末尾 + 全书压紧 1..N），同一事务。

### 4.7 `PUT /api/chapters/{id}`（清空正文联动，补充）

见 §5.5。联动清理使用 planner 的 `ContentCleared` 安全范围：**只清理现有级联本来就会清理的类别**（时间线 / 故事事件、伏笔、角色出场引用、地点章节引用、物品 `chapters` / `holders` 引用；物品保留），**不删积分流水、不删角色 `states`、不清角色关系锚点、不清地点关系锚点、不删物品 `states`**。发生联动清理时，响应为：

```json
{ "data": { /* Chapter */ }, "impact": { /* §4.4，ContentCleared 范围 */ } }
```

- `impact` 只包含本次真正清理的类别（不出现 `credits`；`characters` 只有出场引用；`items` 只有章节引用 / 流转记录；`locations` 只有章节引用，不出现关系锚点）；`summary.creditsDeleted` 恒为 `0`。
- 未发生联动时响应与现在完全一致（不出现顶层 `impact` 键）。

### 4.8 `DELETE /api/chapters/projects/{project_id}/trash`（清空回收站）

行为不变：`DELETE FROM chapters WHERE deleted_at IS NOT NULL`，不重复级联；日志保留。响应不变 `{ "data": { "success": true, "removed": N } }`。

### 4.9 错误码

| 场景 | 状态码 | 文案 |
|---|---|---|
| 缺 `X-Project-Id` | 400 | 缺少 projectId（应在 X-Project-Id 头部中提供） |
| 项目不存在 | 404 | 项目不存在 |
| 章节行不存在（`delete-impact`） | 404 | 章节不存在 |
| 无删除日志（`delete-log`） | 404 | 暂无删除记录 |
| `?hard=true` 且章节活跃 | 400 | 请先移入回收站 |
| 写入积分 `chapterId` 指向不存在 / 回收站章节 | 400 | 章节不存在 |
| 写入积分 `chapterId` 为空串 | 400 | chapterId 不能为空 |

---

## 5. 边界：软删 / 硬删 / 还原 / 清空回收站 / 清空正文

### 5.1 软删（移入回收站）

- 单一事务：重读章节行（不存在 → 404）→ 若 `deleted_at IS NOT NULL` 走幂等分支（§5.1.1）→ `plan_chapter_cleanup` → `apply_chapter_cleanup` → `UPDATE chapters SET deleted_at = ?, updated_at = ?` → `INSERT chapter_delete_logs` → `COMMIT`。
- 不重排 `order`（保持现有空洞语义）；`sync_project_word_count` 在事务提交后执行（现有逻辑）。
- 任一环节失败整体回滚，章节与关联数据均保持原样，不产生日志。
- 返回的 `impact` 必须就是本次事务中 planner 的产物（禁止事务外重算）。

#### 5.1.1 幂等重复软删

- 不执行级联、不更新 `deleted_at`、不新增日志；返回最近一条日志（`reportSource: "saved"`，`alreadyDeleted: true`）。无日志（存量）→ 计算当前数据（`reportSource: "computed"`，`logId: null`）。

### 5.2 硬删（`?hard=true`）

- 仅允许对回收站章节执行（活跃章节 400）。
- **不重复级联**；读取最近一条日志作为 `impact`（无日志 → 删除前按当前数据计算）。
- 删除顺序（同一事务）：显式清理章节自有子表（对旧库无 FK 的兜底，幂等）→ 删除 `chapters` 行 → 提交。日志表不动。
  ```sql
  DELETE FROM annotations   WHERE chapter_id = ?;
  DELETE FROM earmarks      WHERE chapter_id = ?;
  DELETE FROM snapshots     WHERE chapter_id = ?;
  DELETE FROM text_markers  WHERE chapter_id = ?;
  UPDATE notes SET linked_chapter_id = NULL WHERE linked_chapter_id = ?;
  DELETE FROM chapters WHERE id = ? AND project_id = ?;
  ```
  （FK 开启时前 5 条可能已是 0 行，无副作用。）

### 5.3 还原（`restore`）

- 仅恢复章节行 + 重排；不恢复任何已清理关联、不删除日志。
- 响应 `cascadeRestored: false`、`deleteLogId`。
- 还原后 `GET delete-impact` 按活跃章节实时计算（`alreadyDeleted: false`、`logId: null`、`reportSource: "computed"`）；`GET delete-log` 仍返回历史日志。
- 还原后再次软删 → **新增一条日志**（不覆盖旧日志），`GET delete-log` 取最新。

### 5.4 清空回收站 / 30 天过期清理

- 只删章节行（+ 显式清理子表兜底，同 §5.2 的 SQL），**不重复级联**；日志保留（仍可按 `chapter_id` 读）。
- `cleanup_expired_chapters` 的 30 天保留期不变（`SOFT_DELETE_RETENTION_SECS`）。

### 5.5 清空正文联动（边界补充）

现状：`PUT /api/chapters/{id}` 把正文从 >20 字改为 ≤20 字时调用 `cascade_clean_chapter_relations`。**清空正文不是删章**——章节仍在、数据仍属于它，因此本次该路径**不扩大破坏面**，使用 planner 的 `scope = ContentCleared`：

- **只清理现有级联本来就会清理的类别**（与现状 `cascade_clean_chapter_relations` 对齐）：
  - `timeline_events` / `story_events`：删除本章事件；
  - `foreshadows`：`seed_chapter` 命中删除整条；`payoff_chapter` 命中置空回收章节；
  - `characters.chapters[]`：只移除本章出场引用（角色保留）；
  - `locations.chapters[]`：只移除本章引用（地点保留）；
  - `items.chapters[]` / `items.holders[]`：移除本章引用并重算 `current_holders`（**物品保留，不再因清空而删物品**）。
- **明确不处理**（章节还在，这些数据仍属于它）：
  - `credit_transactions`：不删积分流水；
  - `characters.states[]`：不删本章状态；
  - `characters.relations[]`：不清关系章节锚点；
  - `locations.relations[]`：不清关系章节锚点；
  - `items.states[]`：不删物品状态。
- 对**活跃章节**执行 planner(`ContentCleared`) → apply → 写日志（`reason = "content_cleared"`），章节保持活跃、不写 `deleted_at`；
- 与章节更新合并为**同一事务**（先清理后更新正文，失败一起回滚）；
- 响应顶层附带 `impact`（§4.7），`impact` 只包含本次真正清理的类别；
- 对**回收站章节**跳过（已级联过；`update_chapter` 目前允许编辑回收站章节，保持可编辑但不重复清理、不写日志）；
- 联动清理不重排、不改变 `deleted_at`；`wordCountDelta` 统一为 `-chapter.word_count`（清理发生时章节的字数：删除时即移出总字数，清空正文时即正文被清空减少的字数），`chapter` 快照为清理前的章节状态。

### 5.6 并发与一致性

- 项目库单库 SQLite（WAL，`busy_timeout=5s`）；planner + apply 在同一事务内，事务内重读章节行，避免预览后数据变化导致实删与计划不一致。
- `GET delete-impact` 不持事务，预览可能滞后于用户确认前的并发修改；**以 `DELETE` 响应 / 日志为准**。
- 日志保留：`chapter_delete_logs` 按项目最多保留 500 条；插入新日志时同事务清理更早的（`id NOT IN (SELECT id … ORDER BY created_at DESC, rowid DESC LIMIT 500)`），不删除刚插入的。

---

## 6. 数据库变更

### 6.1 `chapter_delete_logs`（项目库新表）

追加到 `packages/db/drizzle/project_tables.sql`；旧库由 `apply_project_compat_patches` 的 `safe_exec(CREATE TABLE IF NOT EXISTS …)` 自动补。

```sql
CREATE TABLE IF NOT EXISTS chapter_delete_logs (
  id text PRIMARY KEY NOT NULL,
  project_id text NOT NULL,
  chapter_id text NOT NULL,
  chapter_title text NOT NULL,
  chapter_order integer NOT NULL,
  word_count integer DEFAULT 0 NOT NULL,
  reason text DEFAULT 'delete' NOT NULL,   -- 'delete' | 'content_cleared'
  impact text NOT NULL,                    -- §4.4 Impact 的 JSON 原文
  created_at integer NOT NULL              -- 秒（now_sec），响应转毫秒
);
CREATE INDEX IF NOT EXISTS idx_chapter_delete_logs_chapter
  ON chapter_delete_logs (project_id, chapter_id, created_at DESC);
```

- `id`：UUID；`created_at` 用 `now_sec()`（与其他表一致），响应 `createdAt` 用 `db_ts_to_ms` 转毫秒。
- `impact` 存 planner 的原始 Impact JSON（`alreadyDeleted` / `reportSource` / `logId` 不写入 impact，只在响应包装层出现）。
- 日志与章节行无 FK：硬删 / 清空回收站后保留。

### 6.2 `credit_transactions.chapter_id`

- `project_tables.sql`：建表语句增加 `chapter_id text`，并加索引 `idx_credit_transactions_chapter_id (project_id, chapter_id)`。
- 旧库：`apply_project_compat_patches` 中 `ensure_column(pool, "credit_transactions", "chapter_id", "chapter_id TEXT")` + `safe_exec` 建索引；随后执行 §7 回填。

### 6.3 不需要改 schema 的列

`characters.relations` / `characters.states` / `items.chapters` / `items.holders` / `items.states` 仍是 JSON 文本，只改内容约定（`chapterId`）。

---

## 7. 章节引用 ID 化与迁移规则

### 7.1 章节映射表（与 P0 一致）

```
SELECT id, "order", deleted_at, created_at FROM chapters WHERE project_id = ?
ORDER BY "order" ASC,
         CASE WHEN deleted_at IS NULL THEN 0 ELSE 1 END ASC,  -- 重复 order 时未删除优先
         created_at ASC, id ASC
```

- `order_to_id`：每个 `order` 取第一条命中的章节 id；**包含回收站章节**。
- `valid_ids`：本项目全部章节 id（含回收站）。
- 映射只用于迁移与旧客户端兼容输入；新写入一律存 `chapterId`。

### 7.2 各字段的迁移

迁移入口：`apply_project_compat_patches` 中现有 `migrate_character_json_references` 扩展（或拆为 `migrate_chapter_references`，但仍在**同一事务**内完成）。迁移**不改 `updated_at`**，结果与原值相同则不写库（严格幂等）。

| 字段 | 迁移规则 |
|---|---|
| `characters.chapters` | 现状不变（P0 已完成：数字 → id、去重、无效丢弃） |
| `characters.relations[]` | 已有合法 `chapterId` → 保留 `chapterId`、删除数字 `chapter`；否则数字 `chapter` → 映射为 `chapterId`、删除数字 `chapter`；映射不到 → **只删除锚点**（`chapter` / `chapterId`），关系保留；无锚点 → 原样 |
| `characters.states[]` | 已有合法 `chapterId` → 规范化并删除数字 `chapter`；数字 `chapter` → 映射为 `chapterId`；有锚点但映射不到 → **删除整条 state**（章绑定条目）；无锚点 / 非对象（如历史 `["young"]`）→ 原样保留 |
| `items.chapters[]` | 字符串且 `valid_ids` → 保留（去重保序）；数字 → 映射为 id；字符串无效 / 数字映射不到 / 其他类型 → 丢弃（同 P0 `chapters` 口径） |
| `items.holders[]` | `chapterId` / 数字 `chapter` 按上面规则规范化为 `chapterId` 并删除数字 `chapter`；有锚点但映射不到 → **删除该 holder 条目**；无锚点 → 原样 |
| `items.states[]` | 同 `characters.states[]` |
| `items.current_holders` | 若该物品的 `holders` 发生变化 → 按 §7.5 重算并写回 |
| `locations.chapters[]` | 字符串且 `valid_ids` → 保留（去重保序）；数字 → 映射为 id；字符串无效 / 数字映射不到 / 其他类型 → 丢弃并计数 |
| `locations.relations[]` | 已有合法 `chapterId` → 保留 `chapterId`、删除数字 `chapter`；否则数字 `chapter` → 映射为 `chapterId`、删除数字 `chapter`；映射不到 → **只删除锚点**（`chapter` / `chapterId`），关系保留；无锚点 → 原样 |
| `credit_transactions.chapter_id` | `chapter_id IS NULL` 的行：按 `chapter`（order）查映射，命中 → 写 `chapter_id`；未命中 → 保持 NULL（旧行保留，不丢数据）；`chapter_id` 已有值但章节不存在的行 → 保留并 warn |

### 7.3 无法映射的旧值（清理口径）

| 位置 | 处理 | 日志 |
|---|---|---|
| `characters.chapters[]` / `items.chapters[]` / `locations.chapters[]` | 丢弃该引用 | warn：`project_id`、表、丢弃条数 |
| `characters.relations[]` / `items.holders[]` / `states[]` / `locations.relations[]` | 关系只删锚点；states / holders 删除该条目 | warn 同上 |
| `credit_transactions.chapter_id` | 保留旧行（`chapter_id` 留 NULL，`chapter` 数字保留） | warn 计数 |

- 日志用 `tracing::warn!`（`project_id`、`table`、`dropped`），不写入 `chapter_delete_logs`。
- 迁移失败：事务回滚、原数据保留，调用处 `warn!`（现有行为）。

### 7.4 读取投影（响应里的 `chapter` 数字）

存储只保留 `chapterId`；所有返回实体的接口在序列化前做统一投影：

- 取当前项目**活跃**章节（`deleted_at IS NULL`）的 `id → order` 映射。
- 角色 `relations[]` / `backRelations[]` / `states[]`、物品 `holders[]` / `states[]`、地点 `relations[]`（`project_location_relations`）：
  - 有 `chapterId` 且能解析到活跃章节 → 输出 `"chapter": order`（数字）；
  - 有 `chapterId` 但解析不到（已删 / 回收站 / 不存在）→ 输出 `"chapter": null`；
  - 没有 `chapterId`（旧数字行）→ 原样保留存储里的数字 `chapter`（若有）。
- `credit_transactions` 响应：新增 `"chapterId": string | null`；
  - `chapter_id` 非空 → `"chapter"` = 活跃章节当前 order，否则 `null`；
  - `chapter_id` 为空 → `"chapter"` = 数据库中的 `chapter` 数字（旧行兼容）。
- 覆盖接口：角色列表 / 详情 / 创建 / 更新 / 合并 / 加删关系；物品列表 / 详情 / 创建 / 更新；积分列表 / 详情 / 创建 / 更新；以及 `backRelations`。
- `chapters`（角色出场）、`items.chapters`、`locations.chapters` 仍是 id 字符串数组，不做数字投影。

### 7.5 `current_holders` 重算

- 输入：剩余 `holders[]`（每条含 `chapterId`，旧数据可能只有 `chapter` 数字）。
- 排序键：`chapterId` → 章节 `order`（查 `chapters`，含回收站；查不到用 `i64::MAX`）；旧数字 `chapter` → 该数字；都没有 → `i64::MAX`；同键保持数组原顺序（稳定排序）。
- 按排序后重放：`gained` / `transferred` 加入（去重、保持首次出现顺序），`lost` 移除；输出角色 id 字符串数组。
- 角色合并 `update_item_holders_for_merge` 的去重键 `holder_key` 改为优先取 `chapterId`，否则取 `chapter`。

### 7.6 写入规范化

**角色**（`POST/PUT /api/characters`、`POST /api/characters/{id}/relations`）：

- `relations[]` 与 `states[]` 接受 `chapterId`（字符串）或兼容的 `chapter`（数字）：
  - `chapterId` 合法（存在于本项目章节，含回收站）→ 存 `chapterId`（同时给 `chapter` 时以 `chapterId` 为准）；
  - 仅数字 `chapter` → 按 §7.1 映射（含回收站、未删除优先）→ 存 `chapterId`；
  - 有锚点但无效 / 映射不到 → 关系只删锚点；state 条目丢弃；
  - 无锚点 → 原样。
- 落库只写 `chapterId`，不写数字 `chapter`；响应经 §7.4 投影补回 `chapter`。
- `sanitize_relation` 的白名单字段变为：`targetId / type / direction / description / chapterId`（兼容输入 `chapter` 在规范化后丢弃）。
- 合并（`merge_two_characters`）：`states` 去重键仍是 `field`；关系按 `(targetId, type)`；`chapterId` 随条目原样复制，无需特殊处理。

**物品**（`POST/PUT /api/items`）：

- `chapters[]`：字符串且是有效章节 id → 保留（去重保序）；数字 → 按 §7.1 映射为 id；无效 → 丢弃。
- `holders[]` / `states[]`：同角色规则（`chapterId` 优先，数字 `chapter` 兼容映射；无效锚点的 holder / state 条目丢弃）。
- `currentHolders`：请求显式提供则按原样保存（兼容现有调用方）；`holders` 提供而 `currentHolders` 未提供时，按 §7.5 由 sanitize 后的 holders 重算；两者都未提供 → 保留原值。
- 响应经 §7.4 投影。

**地点**（`POST/PUT /api/locations`）：

- `chapters[]`：字符串且是有效章节 id → 保留（去重保序）；数字 → 按 §7.1 映射为 id；无效 → 丢弃。
- `relations[]`：`chapterId` 优先；仅数字 `chapter` → 按 §7.1 映射；无效锚点 → 只删锚点（`chapter` / `chapterId`），关系保留；落库只写 `chapterId`，响应经 §7.4 投影补回 `chapter`。
- 响应经 §7.4 投影。

**积分**（`POST /api/credits`、`PUT /api/credits/{id}`）：

- 输入新增 `chapterId: Option<String>`。
- 创建：
  - 给 `chapterId`：非空校验（400「chapterId 不能为空」）；必须是活跃章节（400「章节不存在」）；存 `chapter_id = id`、`chapter = 该章当前 order`。
  - 只给 `chapter`：沿用 `>= 1` 校验；能映射到活跃章节则同时写 `chapter_id`；映射不到则 `chapter_id = NULL`、`chapter` 按原值（兼容无章节的旧调用 / 测试）。
  - 都不给：400「chapter 不能为空」。
- 更新：
  - 给 `chapterId`：同上校验并同时更新 `chapter = 当前 order`；
  - 给 `chapter`（无 `chapterId`）：按 order 映射活跃章节，命中则写 `chapter_id`，未命中则 `chapter_id = NULL`、`chapter` 按原值；
  - 都不给：若已有 `chapter_id` → `chapter` 重解析为该章当前 order（不丢锚点）；否则保持原 `chapter`。
- 响应字段：`chapterId: string | null`、`chapter: number | null`（§7.4）。

**前端写入方**：`detection/api.rs` 的 `character_body` / `item_body` / `location_body` 接收 `chapter_id` 并写 `"chapters": [chapter_id]`；`event_body` 仍写 order（§10.1）。

---

## 8. 前端契约（web-rs）

视觉遵守 `docs/design/yanzhou-visual-identity.md`：应用内弹窗、石青作结构色、朱砂仅作删除确认按钮强调、五档字号、全中文；**不新增浏览器原生 `confirm` / `alert`**。

### 8.1 API 封装（`features/writing/api.rs`）

新增 / 调整：

```rust
pub struct DeleteImpact { chapter: ImpactChapter, word_count_delta: i64, sections: Vec<ImpactSection>, summary: ImpactSummary, notes: Vec<String> }
pub struct ImpactSection { key: String, label: String, policy: String, count: i64, entries: Vec<ImpactEntry>, truncated: Option<bool> }
pub struct ImpactEntry { id: Option<String>, name: String, detail: String, /* credits 扩展字段可选 */ … }
pub struct DeleteImpactResponse { impact: DeleteImpact, already_deleted: bool, log_id: Option<String>, report_source: String }
pub struct DeleteChapterResult { success: bool, hard: bool, impact: Option<DeleteImpact>, log_id: Option<String>, already_deleted: bool, report_source: Option<String> }
pub struct DeleteLogResponse { log_id: String, chapter_id: String, chapter_title: String, chapter_order: i64, word_count: i64, reason: String, created_at: i64, already_deleted: bool, report_source: String, impact: DeleteImpact }
pub struct RestoreChapterResult { /* flatten Chapter */ cascade_restored: bool, delete_log_id: Option<String> }
```

- `delete_impact(project_id, id) -> DeleteImpactResponse`（`GET /chapters/{id}/delete-impact`）。
- `delete_log(project_id, id) -> DeleteLogResponse`（`GET /chapters/{id}/delete-log`）。
- `delete_chapter` 返回 `DeleteChapterResult`（原 `DeleteResult` 保留给硬删 / 清空回收站 / 重排；硬删也返回 `DeleteChapterResult`）。
- `restore_chapter` 返回 `RestoreChapterResult`（`Chapter` 字段用 `#[serde(flatten)]`）。
- 注意：`api_get` 有 30s GET 缓存（见 `services/api.rs`），`delete-impact` 依赖实时数据，封装必须绕过缓存（直接请求或禁用缓存），不得复用 `api_get`。

### 8.2 删除章节流程（`features/writing/chapters.rs`）

1. 章节行删除按钮 → 打开应用内确认弹窗（复用 `DeleteVolumeModal` 的焦点陷阱 / `inert` / Escape 关闭 / 默认焦点在「取消」模式），弹窗先显示「正在计算删除影响…」。
2. 并行请求 `GET delete-impact`：
   - 成功：按 §8.3 渲染影响摘要 + 确认按钮「移入回收站」（朱砂）。
   - 失败：退回简单确认：标题「删除章节「{title}」？」，正文「暂时无法读取删除影响。移入回收站仍会清理本章关联的角色状态、物品流转与积分流水，且还原章节不会恢复。」，确认按钮仍为「移入回收站」。**不得静默删除、不得跳过确认**。
3. 确认 → `DELETE /chapters/{id}`（按钮 busy 态「移入回收站中…」）：
   - 成功：关闭弹窗、刷新章节 / 回收站 / 字数；轻提示「已移入回收站」+ 操作「查看影响」→ 打开报告弹窗（数据用本次响应里的 `impact`；若响应无 impact 则调 `GET delete-log`）。
   - 失败：保留弹窗，错误显示在弹窗内（`role="alert"`）。
4. 报告弹窗（预览 / 删除后 / 回收站回看共用）：标题「删除影响 · {chapterTitle}」；副标题「删除于 {时间} · 当时第 {order} 章 · {wordCount} 字」（预览时显示「当前第 {order} 章 · {wordCount} 字」）；正文同 §8.3；底部为 `notes`。

### 8.3 影响弹窗内容与文案

- 标题：`删除章节「{title}」？`
- 副标题：`这一章有 {wordCount} 字。移入回收站会立即清理下列关联数据：`（`wordCount == 0` 时省略前半句）
- 分区渲染（按后端顺序，只渲染存在的 section）：
  - 分区头：`{label}` + 策略徽标：`delete` →「删除」（朱砂 / destructive 弱底），`keep` →「保留」（中性），`mixed` →「部分删除」；右侧 `{count} 项`。
  - 条目：最多 3 条，每条形如 `{name} · {detail}`；`entries.len() > 3` 时追加 `共 {count} 项`（`truncated` 时 `共 {count} 项（仅列出前 100 项）`）。
  - `credits` 条目额外以数字样式展示 `结余 {before} → {after}`（`delta` 带符号），`detail` 仍可显示。
  - `characters` / `items` / `locations` 分区末尾由 `detail` 的「（保留…）」体现不删实体，分区头策略徽标为「保留」。
- 无任何 section：`这一章没有关联的角色、物品、积分等数据，可以放心移入回收站。`
- 固定警示（弹窗底部，朱砂细边框或警示色，不可省略）：
  `移入回收站会立即清理这些关联，还原章节不会恢复。`
- `notes` 4 条说明以小字号列出（可折叠，默认展开 1 行 +「更多」）。
- 按钮：`取消`（默认焦点）/ `移入回收站`（朱砂）。
- 报告弹窗（已删除 / 回收站回看）底部按钮为 `关闭`；不再显示「移入回收站」。

### 8.4 回收站

- 每行操作新增「删除影响」按钮（在「还原 / 彻底删除」左侧）：点击调 `GET delete-log` → 打开报告弹窗；404 → 轻提示「这一章没有保存的删除记录」。
- 「还原」成功后：若 `cascadeRestored == false`，轻提示 `已还原「{title}」（删除时清理的关联数据不会恢复）`；否则沿用「已还原「{title}」」。
- 「彻底删除」「清空回收站」维持现有交互与文案；不新增弹窗。

### 8.5 关系 / 状态 / 物品 / 积分展示与表单

- **章节映射**：实体面板（`features/entities/panel.rs`）加载 `list_chapters(project_id)` 构建 `id → (order, title)`（活跃章节）；关系 / 状态 / 物品流转 / 积分表统一使用。
- **关系徽标**（`characters::CharacterRelation` 新增 `chapter_id`）：
  - 有 `chapterId` 且命中活跃章节 → 显示章节标题（如「第五章 夜雨」；标题为空用「第 {order} 章」）；
  - 有 `chapterId` 但未命中（已删 / 回收站）→ **不显示徽标**（不显示错章）；
  - 无 `chapterId`、只有旧数字 `chapter` → 保持「第 {order} 章」。
  - `backRelations` 同样处理。
- **角色状态**（`CharacterState` 新增 `chapter_id`）：同上；排序键改为「命中章节的当前 order → 旧数字 → 最后」。
- **物品**：`detail_rows` 目前只显示流转记录 / 当前持有者数量，不展示章节；无需改文案。若后续展示 holders / states 列表，按同上规则解析 `chapterId`，未命中不显示徽标。
- **关系表单**：`rel_chapter` 数字输入框改为 `<select>`：选项「不关联章节」+ 活跃章节（`{title}（第 {order} 章）`）；提交 `chapterId`（`characters::relation_body` 新增 `chapter_id: Option<&str>` 参数；不再发送数字 `chapter`）。
- **积分页（`features/credits/mod.rs`）**：
  - `Credit` 增加 `chapter_id: Option<String>`，`chapter: Option<i64>`；
  - 记一笔表单增加「章节」下拉（活跃章节，默认当前章节或第一项，必选）；提交 `chapterId`；项目没有章节时保留旧行为 `chapter: 1` 并在表单下提示「尚未创建章节，暂记为第 1 章」；
  - 表格「章节」列：`chapterId` 命中 → 标题（空标题用「第 N 章」）；未命中 → `—`；旧数字 → 「第 N 章」；
  - 结余重放排序：按解析后的当前章节 order（未命中 / 旧数字用其数字，都没有用 `i64::MAX`），再按 `created_at`；结余公式不变（`spend` 减、`gift` 0、其余加）。
- **detection**：`character_body` / `item_body` / `location_body` 改为接收 `chapter_id`（调用方 `detector.rs` 已有 `chapter_id`），`"chapters": [chapter_id]`；`event_body` 不改（order 口径，§10.1）。
- **导出**：`features/export` 原样序列化 JSON，不改。

### 8.6 文案汇总

| 场景 | 文案 |
|---|---|
| 弹窗标题 | 删除章节「{title}」？ |
| 加载中 | 正在计算删除影响… |
| 加载失败退回 | 暂时无法读取删除影响。移入回收站仍会清理本章关联的角色状态、物品流转与积分流水，且还原章节不会恢复。 |
| 固定警示 | 移入回收站会立即清理这些关联，还原章节不会恢复。 |
| 空影响 | 这一章没有关联的角色、物品、积分等数据，可以放心移入回收站。 |
| 确认按钮 | 移入回收站 / 移入回收站中… |
| 取消按钮 | 取消 |
| 删除成功提示 | 已移入回收站（操作：查看影响） |
| 回收站按钮 | 删除影响 |
| 无日志提示 | 这一章没有保存的删除记录 |
| 还原提示（有清理） | 已还原「{title}」（删除时清理的关联数据不会恢复） |
| 报告标题 | 删除影响 · {chapterTitle} |
| 报告副标题（保存的报告） | 删除于 {时间} · 当时第 {order} 章 · {wordCount} 字 |
| 报告副标题（预览） | 当前第 {order} 章 · {wordCount} 字 |

---

## 9. 测试与验收

### 9.1 后端（Rust 集成测试；建议新文件 `domain/tests/chapter_delete_impact.rs`，迁移测试放 `db/src/lib.rs` 或 `db/tests/`）

1. **全量造数**：2 个角色（出场 / 状态 / 关系锚点，其中 1 个是积分持有者）、2 个物品（1 个仅本章出现：chapters+holders+states 全命中；1 个 chapters 命中）、3 条积分（gain/spend/gift）+ 另一角色 1 条、2 条事件（timeline + story）、1 条伏笔 seed、1 条伏笔 payoff、1 个地点。软删后核对：
   - 物品仍在（`item-orphan` 不再删除）、引用清空、`current_holders` 重算正确；角色仍在；关系仍在且 `chapter` / `chapterId` 已移除；本章 state 删除；
   - 积分 3 条删除，其余保留；报告 `balanceBefore` / `balanceAfter` / `delta` 正确（含 spend 删除后余额回升、gift 不影响余额）；
   - 事件、伏笔、地点按 §2 处理；
   - 返回 `impact` 与 `GET delete-impact`（删除前）深比较相等；日志落库，`GET delete-log` 可读回同一 impact。
2. **幂等软删**：再次 `DELETE` → `alreadyDeleted: true`、不新增日志、不重复清理；`GET delete-log` 仍是最新一条。
3. **软删 → 还原**：`cascadeRestored: false`、`deleteLogId` 非空；关联不恢复；还原后 `delete-impact` 为实时计算；再次软删生成第二条日志（`delete-log` 取新）。
4. **硬删 / 清空回收站**：不重复级联（关联数据无二次变化）；硬删响应带保存的 `impact`；硬删后 `GET delete-log` 仍可读；`empty_trash` 后日志仍可读；`delete-impact` 对不存在章节 404。
5. **存量回收站章节（无日志）**：`delete-impact` / 幂等软删 / 硬删返回 `alreadyDeleted: true`、`logId: null`、`reportSource: "computed"`。
6. **错误口径**：缺 `X-Project-Id` 400；项目不存在 404；`delete-log` 无日志 404「暂无删除记录」。
7. **ID 迁移**（`project_pool` 打开旧库）：
   - 角色 `relations[].chapter` / `states[].chapter` → `chapterId`；数字 `chapter` 移除；
   - 物品 `chapters` 数字 → id；`holders` / `states` → `chapterId`；`current_holders` 重算；
   - 地点 `chapters` 数字 → id、字符串合法 id 保留并去重；`relations[].chapter` → `chapterId`，数字 `chapter` 移除；
   - `credit_transactions.chapter_id` 回填；重复 order 未删除优先；回收站章节可映射；
   - 无法映射：关系只删锚点（含地点关系）、states / holders 删条目、`chapters` 丢引用、积分留 NULL；不炸；
   - 幂等：第二次打开零写入（字符串完全一致）、`updated_at` 不变；`characters.chapters` 既有 P0 断言不回归。
8. **重排后仍指向原章**：创建章节插队（后续 `order + 1`）、`move_chapter`、`reorder`、还原触发 `renumber_chapters_by_volumes` 后，关系锚点 / 状态 / 物品引用 / 积分仍解析到原章节的新 order；`GET /api/characters`、`/api/items`、`/api/credits` 返回的 `chapter` 是新 order。
9. **写入规范化**：关系 / 状态 / 物品传 `chapterId` 与旧数字 `chapter` 两种输入；非法锚点按 §7.6 处理；积分 `chapterId` 活跃校验（回收站 / 不存在 → 400）；只给 `chapter` 且无对应章节 → 旧行 `chapter_id = NULL` 仍可创建（现有 `credits_crud_validation_and_scope` 不回归）。
10. **清空正文联动（ContentCleared 安全范围）**：`PUT` 把正文改空 → planner(`ContentCleared`) 只清理事件 / 伏笔 / 角色出场引用 / 地点引用 / 物品 `chapters`+`holders` 引用（物品保留），**积分流水、角色 `states`、角色关系锚点、地点关系锚点、物品 `states` 数量保持不变**；写 `reason: "content_cleared"` 日志 + 顶层 `impact`（不含 `credits`，`summary.creditsDeleted == 0`）；章节仍活跃；回收站章节编辑不触发。
11. **回归**：`domain/tests/chapters.rs` 的 `chapter_soft_delete_cascades_relations` 按新策略更新（`item-orphan` 保留、数字引用迁移/兼容）；`characters_p0.rs`、`merges.rs`、`volumes.rs`、`misc.rs` 全绿；`cargo test --workspace` 通过。
12. **旧库补表**：旧项目库（无 `chapter_delete_logs`、无 `credit_transactions.chapter_id`）经 `project_pool` 打开后自动补齐，重复打开幂等。
13. **地点章节引用 / 关系锚点**（`domain/tests/map_locations.rs`）：写入规范化（章节 id 字符串、关系锚点 `chapterId` 优先、数字兼容、无效只删锚点）；读投影（回收站章节 `chapter: null`、`chapterId` 保留）；删章清 `locations.relations[].chapterId` 保留关系、报告含「章节引用 -1；关系锚点 -1（类型 → 对方名）（保留地点）」；清空正文只清 `chapters[]`、不动关系锚点；整值浮点章序（如 `3.0`）兜底命中。

### 9.2 前端

- `cargo check --target wasm32-unknown-unknown`、`node apps/web-rs/build.mjs` 通过。
- 手工 / 自动化验收：
  - 删除按钮 → 加载态 → 影响弹窗（分区、前 3 条 + 共 N 项、积分结余、保留标注、固定警示）→ 确认 → 提示 + 查看影响 → 回收站回看；
  - 加载失败退回简单确认（有警示、有确认，不静默删）；
  - 还原提示「关联数据不会恢复」；
  - 关系表单 / 积分表单用章节下拉提交 `chapterId`；
  - 删章后关系 / 状态 / 积分徽标不指向错章（已删章节不显示徽标）；
  - 无原生 `confirm` / `alert`、无硬编码 hex、无 10px 以下文字。

### 9.3 验收矩阵（对应简报 §5）

| 简报项 | 覆盖 |
|---|---|
| 1 全量造数 + 预览 == 实删 + 报告落库 | 9.1-1、9.1-2 |
| 2 软删 → 还原 → 再删 | 9.1-3 |
| 3 硬删 / 清空回收站 | 9.1-4 |
| 4 旧库迁移幂等 / 脏数据 | 9.1-7、9.1-12 |
| 5 重排后仍指向原章 | 9.1-8 |
| 6 `cargo test --workspace` / wasm check | 9.1-11、9.2 |
| 7 P0 测试不回归 + 孤儿物品断言更新 | 9.1-11 |

---

## 10. 已知限制与非目标

### 10.1 仍按章序号引用的字段（本次不迁移）

- `foreshadows.seed_chapter` / `payoff_chapter`、`timeline_events.chapter`、`story_events.chapter`。
- 删除时按**当前 order** 命中并报告；但 `create_chapter` 插队会让后续章节 `order + 1`，`reorder` / `move` / `restore` / 卷排序 / 删卷会压紧重排，这些引用仍会漂移。**这是存量风险（`chapter-volume-management-design.md` §6.1），本批不修**，建议下一批加 `chapter_id` 列并迁移（`timeline_events` / `story_events` 可直接加列；`foreshadows` 加 `seed_chapter_id` / `payoff_chapter_id`）。
- 影响：删章报告里这几类按 order 命中，可能因历史重排而命中错行；本契约不改变该语义，仅在 Impact 中如实报告。
- 地点 `chapters[]` / `relations[]` 已 ID 化，不在此限制内。

### 10.2 保留 id 引用、软删不清理

- `outline_nodes.linked_chapter_ids`、`writing_stats.chapter_id`、`ai_conversations.chapter_id` 保留；硬删后为悬挂 id（历史 / 统计用途，UI 应容忍）。
- `notes.linked_chapter_id` 硬删置 NULL（FK + 显式兜底）；`outline_nodes` 若指向已硬删章节，前端按「章节不存在」处理（后续可加清理）。
- 硬删时批注被删除，`foreshadows.seed_annotation_id` / `payoff_annotation_id` 可能悬挂（既有行为，本次不处理）。

### 10.3 其他

- TS 后端（`apps/server`）不同步本次校验 / 迁移 / 级联；Rust 后端为唯一真值（与 P0 一致）。
- `items.relations`、`locations.states` 无章节引用约定，不在本次范围（`locations.relations` 的章节锚点已 ID 化）。
- 手动删除物品不会清理 `credit_transactions.related_item_id`（既有行为，不在本次范围）。
- 还原不恢复关联（产品决策，UI 明示）；日志保留上限 500 条 / 项目，超出丢弃最旧。
- 回收站章节仍可通过 `PUT /api/chapters/{id}` 编辑（现有行为），但清空正文不触发联动清理。

---

## 11. 实施顺序与文件归属（避免并行冲突）

1. **后端（先）**：`db/src/lib.rs`（补列 / 补表 / 迁移）→ `chapter_impact.rs`（planner + Impact 类型 + 排序 / 截断）→ `chapters.rs`（路由、软删 / 硬删 / 还原 / 清空正文、日志）→ `characters.rs` / `items.rs` / `credits.rs`（读写规范化与投影）→ `project_tables.sql` → 测试。
2. **前端（依赖后端接口字段）**：`writing/api.rs`（类型 / 请求，绕过 GET 缓存）→ `writing/chapters.rs`（确认弹窗 / 报告 / 回收站 / 还原提示）→ `entities/characters.rs` + `panel.rs`（`chapterId` 解析、关系表单下拉）→ `credits/mod.rs`（章节列 / 表单 / 排序）→ `detection/api.rs`（`item_body` 写章节 id）。
3. **QA**：`docs/design/chapter-deletion-acceptance.md` + 自动化测试（待后端接口合并后补）。

文件归属见简报 §6；本文件（`docs/design/chapter-deletion-impact-contract.md`）为唯一契约来源，如与简报冲突以本文为准。

---

## 12. 与简报的差异 / 口径补充（总控已确认 2026-12-25；第 1 条按总控口径修正）

| # | 简报 | 本契约 | 原因 |
|---|---|---|---|
| 1 | 未提清空正文联动 | 清空正文走 planner 的 `ContentCleared` 安全范围：只清理现有级联本来就会清理的类别（事件、伏笔、角色出场引用、地点引用、物品 `chapters` / `holders` 引用，物品保留），**不删积分流水、不删角色 `states`、不清关系锚点、不删物品 `states`**；写 `reason: "content_cleared"` 日志；`PUT` 响应顶层附 `impact`（只含实际清理类别）；回收站章节跳过（§5.5、§4.7） | 清空正文不是删章——章节还在，积分 / 状态 / 关系仍属于它；避免一次普通 `PUT` 静默少数据（总控 2026-12-25 口径） |
| 2 | 日志表 6 列 | 增加 `reason`、`word_count` 两列；日志在硬删 / 清空 / 过期后保留；每项目保留最近 500 条（§6.1、§5.6） | 区分删除与清空正文；支持「旧报告仍可读」同时避免无限增长 |
| 3 | 「无法映射则清理」 | 细化：关系只删锚点保留关系；states / holders 删除条目；`chapters` 丢引用；积分旧行保留（`chapter_id` 留 NULL）（§7.3） | 与「关系保留、清空锚点」「章绑定条目删除」口径一致，且积分不丢数据 |
| 4 | 积分响应 `chapter` | 类型变为 `number | null`；新增 `chapterId`；旧行 `chapter_id IS NULL` 返回原数字（§7.4） | 章节已删 / 回收站时不返回错章号 |
| 5 | `GET delete-impact`「返回统一 Impact 结构」 | `data = { impact, alreadyDeleted, logId, reportSource }`；`impact` 本身不含时间戳与来源标记（§4.1、§4.4） | 与 `DELETE` 响应字段对齐；保证预览与实删 Impact 可深比较 |
| 6 | 未提硬删后日志读取 | `GET delete-log` 不要求章节行存在；`delete-impact` 仍要求章节行存在（§4.1、§4.2） | 硬删 / 清空回收站后仍能解释「为什么少了」 |
| 7 | 物品写入未提 | 物品写路径同样规范化（旧数字自动映射为 id；`holders` 提供且未给 `currentHolders` 时重算）（§7.6） | 防止旧客户端继续写数字 order 造成新脏数据 |
| 8 | `locations.chapters` 按 order 命中 | 已改为 ID 化：`chapters[]` 存章节 id 字符串、`relations[].chapter` 存 `chapterId`；旧数字按 order 兜底（§2.1、§7.2） | 与角色 / 物品 / 积分口径一致，重排后不漂移 |
| 9 | `DELETE` 响应增加 `impact` | 同时增加 `reportSource`（`computed` / `saved`）与 `hard`（已有） | 区分实时计算与日志回放，便于 UI 与排查 |
| 10 | 未提日志条目上限 | 每 section `entries` 最多 100 条，`count` 保持真实总数，超出标 `truncated: true`（§4.5） | 防止单章关联过多导致弹窗 / 日志 JSON 膨胀 |
