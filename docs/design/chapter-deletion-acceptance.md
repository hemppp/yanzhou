# 砚舟 · 章节删除影响与引用改 ID · 验收矩阵

> 版本：v3（2026-12-27，依据 `docs/design/chapter-deletion-impact-contract.md` v1 校准；同步地点章节引用 / 关系锚点 ID 化、M-12、整值浮点章序兜底）
> 状态：验收口径已按契约收敛；契约若变更，本文同步更新。
> 范围：`GET /api/chapters/{id}/delete-impact`、`GET /api/chapters/{id}/delete-log`、`DELETE /api/chapters/{id}[?hard=true]`、`POST /api/chapters/{id}/restore`、`PUT /api/chapters/{id}` 清空正文联动；角色 `states/relations`、物品 `chapters/holders/states`、地点 `chapters/relations`、积分 `credit_transactions.chapter_id`；web-rs 章节删除、回收站与实体/积分展示。
> 不在范围：`foreshadows.seed_chapter/payoff_chapter`、`timeline_events.chapter`、`story_events.chapter` 改 ID；TS 后端同步；打包与发布。
> 配套：`.tmp/chapter-deletion-brief.md`、`docs/design/chapter-deletion-impact-contract.md`（唯一契约来源）。

---

## 0. 判定标准与核心不变量

本轮验收必须同时满足以下 6 条：

| 编号 | 不变量 | 说明 |
|---|---|---|
| I1 | **预览 = 实际** | 同一份数据、无并发写入时，`GET delete-impact` 的 `impact` 与 `DELETE` 响应中的 `impact` 逐字段深度相等（含 section 顺序、count、entries、notes）；`GET delete-log` 读回的报告也相同。 |
| I2 | **可解释** | 每次删除（含清空正文联动）都有落库报告，回收站可回看；报告用用户认得出的名字说明删了什么、保留了什么、积分结余如何变化。 |
| I3 | **实体不静默消失** | 角色、物品、地点实体保留；物品不再因章节引用清空而删除；积分只删本章流水，余额由剩余流水实时派生。 |
| I4 | **引用按章节 ID 稳定** | 移卷、插队、调整顺序、还原导致 `order` 重排后，角色状态/关系、物品、积分仍指向原章节，不得显示成别的章节。 |
| I5 | **幂等** | 重复软删、重复硬删、重复打开旧库，不重复级联、不重复生成报告、不重复迁移。 |
| I6 | **可回滚验证** | 删除/清空正文的 planner、apply、日志写入与章节更新在同一事务；任一步失败，章节与业务数据都不发生变化。 |

**P0 门禁**：I1–I6 对应用例全部 PASS，且 `cargo test --workspace`、web-rs `cargo check --target wasm32-unknown-unknown` 全绿。P1 用例允许有经 lead 同意的书面豁免；P2 只记录不阻塞。

---

## 1. 契约口径摘要

### 1.1 生命周期

```text
活跃章节 ──DELETE（软删）──▶ 回收站（同一事务：planner → apply → deleted_at → 写日志）
活跃章节 ──DELETE?hard=true──▶ 400「请先移入回收站」
回收站章节 ──DELETE?hard=true──▶ 物理删除（不重复级联；清理章节自有子表；日志保留）
回收站章节 ──清空回收站 / 30 天过期──▶ 物理删除（同上）
回收站章节 ──POST restore──▶ 活跃章节（只恢复章节本身，不恢复已清理关联）
活跃章节 ──PUT 正文变空──▶ 同一 planner 清理 + 写 `reason=content_cleared` 日志（章节仍活跃）
```

- 级联发生在「移入回收站」时；硬删/清空回收站/过期清理不再扫描业务表。
- 还原后按原卷末尾重新编号（现有 `renumber_chapters_by_volumes` 行为）。
- 软删不重排，`order` 保留空洞；还原、移卷、插队、reorder 会压紧为 1..N。

### 1.2 级联策略

| 数据 | 策略 | 说明 |
|---|---|---|
| 时间线事件 / 故事事件 | 删除 | 按 `chapter = order` 命中；报告列出标题 |
| 系统积分流水 | 删除 | 按 `chapter_id` 命中；旧行 `chapter_id IS NULL` 按 `chapter = order` 兜底；报告每个持有者结余前/后 |
| 伏笔 | seed 删除 / payoff 置空 | 同一伏笔 seed 与 payoff 都命中时按 seed 处理 |
| 角色实体 | 保留 | 移除 `chapters` 出场引用；删除本章 `states`；清空本章 `relations` 锚点 |
| 物品实体 | **保留（不再静默删除）** | 清空本章 `chapters` / `holders` / `states`；按剩余 holders 重算 `current_holders` |
| 地点实体 | 保留 | 移除本章 `chapters` 引用；`Delete` 清空本章 `relations` 锚点（关系保留）；`ContentCleared` 只清 `chapters`、不动锚点 |
| 批注 / 划线 / 快照 / 文本标记 | 软删保留 | 硬删/清空回收站/过期时删除这些子表 |
| 笔记 `notes` | 软删保留 | 硬删/清空回收站/过期时 `linked_chapter_id` 置 NULL，笔记行保留 |
| 大纲关联 / 写作统计 / AI 会话 | 始终保留 | 历史/统计用途；硬删后允许悬挂 id |

### 1.3 Impact 结构

```json
{
  "chapter": {
    "id": "ch-3",
    "title": "第三章 雨夜",
    "order": 3,
    "wordCount": 1200,
    "volumeId": "vol-2"
  },
  "wordCountDelta": -1200,
  "sections": [
    {
      "key": "credits",
      "label": "系统积分",
      "policy": "delete",
      "count": 6,
      "entries": [
        {
          "id": "char-shen",
          "name": "沈砚",
          "detail": "删除 4 笔（获得 2 笔 +61 / 消耗 1 笔 -20 / 赠予 1 笔），结余 71 → 30",
          "deletedCount": 4,
          "gainAmount": 61,
          "spendAmount": 20,
          "giftCount": 1,
          "balanceBefore": 71,
          "balanceAfter": 30,
          "delta": -41
        }
      ]
    }
  ],
  "summary": {
    "sections": 6,
    "records": 17,
    "entitiesAffected": 11,
    "creditsDeleted": 6,
    "itemsKept": 2
  },
  "notes": [
    "角色、物品、地点实体保留，只清理本章关联；还原章节不会恢复这些关联。",
    "批注、划线、快照、笔记、大纲关联与写作统计随章节保留，硬删或清空回收站时一并删除。",
    "伏笔的播种章节命中会删除整条伏笔；回收章节命中只置空回收章节。",
    "系统积分按流水实时派生，删除本章流水后结余相应变化。"
  ]
}
```

**固定规则**

- `chapter` / `wordCountDelta`：清理时快照；`wordCountDelta = -chapter.wordCount`（删除时为该章字数；清空正文时为清空前的字数）。
- **Impact 不含时间戳**；时间只在日志行 `createdAt`。预览与实删必须可直接深比较。
- `sections` 固定顺序：`credits` → `events` → `foreshadows` → `characters` → `items` → `locations`；空 section 省略；全空时 `sections: []`。
- `policy`：`delete` / `keep` / `mixed`；本契约中 credits/events=`delete`，characters/items/locations=`keep`，foreshadows=`mixed`。
- `count`：该类别被删除/清理的记录数。`credits` 为删除的流水笔数；其余为受影响实体数。`entries` 被截断时 `count` 仍为真实总数。
- `entries` 每类最多 100 条；超过时 section 增加 `"truncated": true`，并按契约固定排序：
  - credits：持有者 `name` 升序，再 `id` 升序；
  - events：时间线事件在前、故事事件在后，各自按 `id` 升序；
  - foreshadows：`id` 升序；
  - characters / items / locations：`name` 升序，再 `id` 升序。
- `summary.sections` = 非空 section 数；`summary.records` = 所有 `count` 之和；`summary.creditsDeleted` = 删除流水笔数；`summary.itemsKept` = items section 的 count；`summary.entitiesAffected` = **完整数据**中各 section 受影响条目的 `id` 去重数（credits 用持有者角色 id，未指定为 `""`；不受 entries 截断影响）。
- `notes` 固定 4 条中文说明（内容见上），UI 在弹窗/报告底部渲染；后端改文案只改常量。注意第 2 条与 `§2.2/§10.2` 的硬删行为存在冲突（见 §10-1），门禁只校验「4 条存在且覆盖保留/硬删/伏笔/积分四类语义」，不把当前第 2 条逐字作为 UI 门禁。
- 积分 entry 数值字段：`deletedCount`、`gainAmount`、`spendAmount`、`giftCount`、`balanceBefore`、`balanceAfter`、`delta`；数值为 JSON number，整数不带 `.0`。
- 角色/物品/地点 entry 的 `detail` 只列非零项，末尾固定「（保留角色/物品/地点）」；事件 detail 为「时间线事件」/「故事事件」；伏笔 name 取 description 前 24 字，超出加 `…`。

### 1.4 响应信封与来源标记

| 接口 | 关键字段 |
|---|---|
| `GET delete-impact`（活跃） | `{ data: { impact, alreadyDeleted:false, logId:null, reportSource:"computed" } }` |
| `GET delete-impact`（回收站，有日志） | `{ data: { impact: 保存的报告, alreadyDeleted:true, logId:"…", reportSource:"saved" } }` |
| `GET delete-impact`（回收站，无日志） | 按当前数据计算；`alreadyDeleted:true`、`logId:null`、`reportSource:"computed"` |
| `DELETE` 首次软删 | `success:true, hard:false, alreadyDeleted:false, logId:"…", reportSource:"computed", impact` |
| `DELETE` 幂等软删 | `alreadyDeleted:true`；返回最近日志（`reportSource:"saved"`）；无日志则 computed、`logId:null` |
| `DELETE?hard=true` | `hard:true, alreadyDeleted:true`；返回最近日志的 impact（无日志按删除前当前数据计算） |
| `POST restore` | Chapter 字段 + `cascadeRestored:false` + `deleteLogId`（无日志为 null） |
| `GET delete-log` | `{ logId, chapterId, chapterTitle, chapterOrder, wordCount, reason, createdAt(ms), alreadyDeleted, reportSource:"saved", impact }` |
| `PUT` 清空正文联动 | 顶层 `{ data: Chapter, impact }`；未触发联动时响应与现在一致，不出现 `impact` |

### 1.5 预览与实际比较规则

1. 建立夹具后立刻调用预览，记录 `impact`。
2. 不做任何其他写操作，调用删除，取响应中的 `impact`。
3. 对两个 JSON 做规范化后**深度相等**比较：对象键顺序无关，数组顺序有关，数字按值比较；不得忽略 `sections[].count`、`entries`、`summary.records`、`summary.entitiesAffected` 或 `notes`。
4. 信封字段 `logId`、`alreadyDeleted`、`reportSource`、`createdAt` 不属于 `impact`，不参与比较。
5. 若两步之间发生并发写入，实际删除结果以 `DELETE` 响应/日志为准；这不属于 I1 失败，但必须在报告中说明。

### 1.6 积分数学

| 类型 | 对余额的作用 | 删除本章流水后的变化 | 报告要求 |
|---|---|---|---|
| `gain` | `+amount` | 余额减少 `amount` | 计入删除笔数、`gainAmount` |
| `spend` | `-amount` | 余额增加 `amount` | 计入删除笔数、`spendAmount` |
| `gift` | 不影响货币余额 | 余额不变 | 仍计入 `deletedCount`/`giftCount`，detail 注明「赠予」 |

- 余额 = `Σ gain − Σ spend`（`gift` 不影响余额），按持有者分别计算。
- 报告给「删除前结余（该角色全部流水）→ 删除后结余」，`delta = 删除后 − 删除前`。
- 金额格式：整数不带小数点，非整数最多 2 位小数；不得出现浮点尾噪。

### 1.7 引用改 ID 迁移

| 字段 | 旧数据 | 新数据 | 无法映射时 |
|---|---|---|---|
| 角色 `relations[].chapter` | 章序号 | `chapterId: string`；存储不再保留数字 `chapter` | 只删除锚点，关系保留 |
| 角色 `states[].chapter` | 章序号 | `chapterId: string`；存储不再保留数字 `chapter` | 删除整条 state；无锚点/非对象（如 `["young"]`）原样保留 |
| 物品 `chapters[]` | 章序号 | 章节 ID 字符串数组（去重保序） | 丢弃该引用 |
| 物品 `holders[].chapter` | 章序号 | `chapterId: string` | 删除该 holder 条目；无锚点原样保留 |
| 物品 `states[].chapter` | 章序号 | `chapterId: string` | 删除该条目；无锚点原样保留 |
| 物品 `current_holders` | 派生 | holders 变化时按 §1.8 重算 | — |
| 积分 `credit_transactions.chapter` | 章序号 | 新增 `chapter_id TEXT` 并回填；新写入两者都写 | `chapter_id=NULL`，保留旧 `chapter`；已有 `chapter_id` 但章节不存在则保留并 warn |
| 地点 `chapters[]` | 章序号 | 章节 ID 字符串数组（去重保序） | 丢弃该引用 |
| 地点 `relations[].chapter` | 章序号 | `chapterId: string`；存储不再保留数字 `chapter` | 只删除锚点，关系保留 |

映射规则（与 P0 `characters.chapters` 一致）：

- 按项目内 `order` 映射，**包含回收站章节**；
- 同一 `order` 多章时，未删除优先；仍相同按 `created_at` 早、`id` 小；
- 已是合法章节 ID 的字符串原样保留并去重；
- 旧数字匹配兼容**整值浮点**（如 JSON `3.0` 视为 `3`）；非整值 / 超出 `i64` 不命中；`chapterId` 非空但无效时不回退数字匹配；
- **严格幂等**：重复打开不改变 JSON 字节、不更新 `updated_at`、不重复回填；
- 无法映射清理时写 `tracing::warn!`（project_id/table/dropped），不 panic、不 500；
- 旧库由 `apply_project_compat_patches` / `project_pool` 自动补列、补表、迁移，无需手工操作。

### 1.8 读取投影与写入规范化

- 存储只保留 `chapterId`；响应统一投影补 `chapter` 数字：
  - 命中**活跃**章节 → 输出当前 `order`；
  - 有 `chapterId` 但命中已删/回收站/不存在 → `chapter: null`；
  - 无 `chapterId` 的旧数字行 → 原样输出数字。
- 覆盖角色列表/详情/创建/更新/合并/加删关系、`backRelations`、物品列表/详情/创建/更新、地点列表/详情/创建/更新（`relations[]`）、积分列表/详情/创建/更新。
- 角色/物品/地点写入接受 `chapterId` 或兼容数字 `chapter`：合法（含回收站章节）→ 存 `chapterId`；有锚点但无效 → 关系去锚、state/holder 条目丢弃；无锚点原样；地点 `chapters[]` 接受章节 ID 字符串或旧数字（映射为 ID，无效丢弃）。
- 积分写入：`chapterId` 必须非空且为**活跃**章节（400「chapterId 不能为空」/「章节不存在」）；只给数字 `chapter` 时映射活跃章节，映射不到则 `chapter_id=NULL`、保留原数字。
- 物品 `currentHolders`：请求显式提供则原样保存；提供 holders 但未提供 currentHolders 时按 holders 重算；都未提供保留原值。
- `current_holders` 重放排序键：`chapterId` → 章节 order（含回收站，查不到用 `i64::MAX`）；旧数字 → 数字；无锚点 → `i64::MAX`；同键稳定排序。

### 1.9 删除报告

```sql
chapter_delete_logs(
  id text PRIMARY KEY NOT NULL,
  project_id text NOT NULL,
  chapter_id text NOT NULL,
  chapter_title text NOT NULL,
  chapter_order integer NOT NULL,
  word_count integer DEFAULT 0 NOT NULL,
  reason text DEFAULT 'delete' NOT NULL,   -- 'delete' | 'content_cleared'
  impact text NOT NULL,
  created_at integer NOT NULL              -- 秒；响应转毫秒
)
CREATE INDEX idx_chapter_delete_logs_chapter
  ON chapter_delete_logs (project_id, chapter_id, created_at DESC)
```

- 报告记录删除时的标题/序号/字数；章节改名或硬删不影响报告可读。
- 同一章节允许多份报告（还原后再次删除）；`GET delete-log` 返回 `created_at DESC, rowid DESC` 最新一份。
- 日志与章节行无 FK；硬删/清空回收站/过期清理后保留；每项目最多保留 500 条，插入新日志时同事务清理更旧的，不删刚插入的。
- 报告写入与级联清理、`deleted_at` 更新（或正文更新）同一事务；报告失败则整体回滚。

### 1.10 已知限制（记录不阻塞）

- 伏笔 seed/payoff、时间线/故事事件仍按 order；重排可能错位，删除时按当前 order 命中并如实报告。地点 `chapters[]` / `relations[]` 已 ID 化，不在该限制内。
- `outline_nodes.linked_chapter_ids`、`writing_stats.chapter_id`、`ai_conversations.chapter_id` 硬删后允许悬挂；UI 需容忍。
- 硬删会删批注等子表；`foreshadows.seed_annotation_id/payoff_annotation_id` 可能悬挂（既有行为）。
- 旧版本已软删且无日志的章节，只能按当前残留数据补算并标 `alreadyDeleted:true`，无法还原当时的级联结果。
- 日志最多 500 条，超出后最旧报告不可回看。
- 角色/物品可锚定回收站章节（响应 `chapter:null`）；积分创建只允许活跃章节。
- 预览与删除之间若有并发写入，以删除响应为准。
- 清空正文联动的前端提示契约未定义（§8 未覆盖）；UI 目前可能只在编辑器内静默触发，列为 P2 风险。

---

## 2. 标准夹具 D-Fixture

所有 ID 在自动化中使用 UUID；下表用短名表示。

### 2.1 卷与章节

| 章节 | `order` | 卷 | 字数 | 说明 |
|---|---:|---|---:|---|
| C1 | 1 | V1 | 1000 | 保留 |
| C2 | 2 | V1 | 1100 | 保留 |
| **C3** | **3** | **V2** | **1200** | **删除目标** |
| C4 | 4 | V2 | 1300 | 保留，用于重排/投影断言 |
| C5 | 5 | V2 | 1400 | 保留，用于移卷断言 |

删除前项目总字数 6000；删除 C3 后 4800。C3 的 `volumeId` = V2。

### 2.2 角色

| 角色 | 出场章节 | `states` | `relations` |
|---|---|---|---|
| CH-A 沈砚 | C1, C3 | C3 境界 炼气三层→筑基初期；C1 所在地 青石镇→山神庙 | →CH-B 师徒，chapterId=C3，from，雨夜收徒；→CH-B 宿敌，chapterId=C2，mutual |
| CH-B 林疏 | C2, C3 | C3 伤势 无→重伤；C2 所在地 渡口→山神庙 | →CH-A 师徒，chapterId=C3，to；→CH-C 同门，chapterId=C1，mutual |
| CH-C 顾青 | C2 | 无 | 无 |

删除 C3 后：CH-A 出场 [C1]、状态只剩 C1 条目、两条关系都保留但「师徒」锚点清空；CH-B 出场 [C2]、状态只剩 C2 条目、「师徒」锚点清空；CH-C 不变。

### 2.3 物品

| 物品 | `chapters` | `holders` | `states` |
|---|---|---|---|
| IT-A 玉佩 | C3 | CH-A 在 C3 gained | C3 状态 完好→裂纹 |
| IT-B 青锋剑 | C2, C3 | CH-B 在 C2 gained；CH-B 在 C3 lost | C2 状态；C3 状态 |
| IT-C 铜镜 | C4 | 无 | 无 |

删除 C3 后：

- IT-A 仍存在，`chapters=[]`、`holders=[]`、`states=[]`、`current_holders=[]`；
- IT-B `chapters=[C2]`，只剩 C2 的 gained，`current_holders=["CH-B"]`（C3 的 lost 被移除后按剩余历史重算）；
- IT-C 整行不变。

### 2.4 积分

| 流水 | 角色 | 章节 | 类型 | 金额 | 说明 |
|---|---|---|---:|---|
| CR-A1 | CH-A | C3 | gain | 50 | 任务奖励 |
| CR-A2 | CH-A | C3 | spend | 20 | 购买丹药 |
| CR-A3 | CH-A | C3 | gift | 5 | 赠礼，关联 IT-A |
| CR-A4 | CH-A | C1 | gain | 30 | 保留 |
| CR-B1 | CH-B | C3 | spend | 10 | 购买情报 |
| CR-B2 | CH-B | C2 | gain | 100 | 保留 |
| CR-U1 | 未指定 | C3 | gain | 7 | 项目奖励 |
| CR-L1 | CH-A | C3 | gain | 11 | `chapter_id` 手工置 NULL，验证旧行按 order 兜底 |

删除前结余：沈砚 71、林疏 90、未指定 7。
删除 C3 后：沈砚 30、林疏 100、未指定 0；共删除 6 笔（CR-A1/A2/A3、CR-B1、CR-U1、CR-L1）。

### 2.5 事件、伏笔、地点、保留引用

| 类型 | 数据 | 删除后 |
|---|---|---|
| 时间线 | TL-1 C3 雨夜突围；TL-2 C3 山神庙对峙；TL-3 C4 渡口离别 | TL-1/2 删除；TL-3 保留 |
| 故事事件 | SE-1 C3 沈砚拜师；SE-2 C4 青锋剑易主 | SE-1 删除；SE-2 保留 |
| 伏笔 | FS-1「玉佩上的裂纹」seed=3 payoff=5；FS-2「旧信的去向」seed=1 payoff=3；FS-3「青锋剑的来历」seed=2 payoff=4 | FS-1 删除；FS-2 payoff 置空；FS-3 不变 |
| 地点 | LOC-1 山神庙 chapters=[C3,C4]，relations=[{type:"nearby", target:渡口, chapterId:C3}]；LOC-2 渡口 chapters=[C3]；LOC-3 青石镇 chapters=[C1,C2] | LOC-1 chapters=[C4]，nearby 关系保留但 `chapter`/`chapterId` 键移除；LOC-2 chapters=[]；LOC-3 不变；三者都保留。若为旧数字引用（如 `[3,4]` / `chapter:3`）同样按 order 兜底命中（含整值浮点 `3.0`） |
| 软删保留 | C3 上 2 条批注、1 条划线、1 个快照、1 个文本标记、1 条 `notes.linked_chapter_id=C3`、1 个大纲关联、1 条写作统计、1 个 AI 会话 | 全部保留；不进入 impact |
| 硬删清理 | 同上 | 批注/划线/快照/文本标记删除；notes 关联置 NULL；大纲/统计/会话保留（允许悬挂） |

> 说明：`chapter_deletion_acceptance.rs` 的 `seed_fixture` 目前仍用旧数字形式插入地点（`chapters=[3,4]` 等），覆盖的是防御性兜底路径；地点 ID 化与关系锚点的正向用例见 `domain/tests/map_locations.rs`（§5.1）。

### 2.6 C3 的预期 Impact

section 顺序按契约固定为 credits → events → foreshadows → characters → items → locations：

| section | `policy` | `count` | 关键 entries |
|---|---|---:|---|
| credits | delete | 6 | 沈砚 4 笔 71→30（+61/-20/赠予1）；林疏 1 笔 90→100（-10）；未指定 1 笔 7→0（+7） |
| events | delete | 3 | 雨夜突围（时间线）、山神庙对峙（时间线）、沈砚拜师（故事） |
| foreshadows | mixed | 2 | 玉佩上的裂纹（整条删除）；旧信的去向（回收点置空） |
| characters | keep | 2 | 沈砚（出场-1、状态-1（境界）、关系锚点-1（师徒→林疏））；林疏（同，伤势/沈砚） |
| items | keep | 2 | 玉佩（章节引用-1、流转-1（沈砚）、状态-1）；青锋剑（章节引用-1、流转-1（林疏）、状态-1） |
| locations | keep | 2 | 山神庙（章节引用-1、关系锚点-1（nearby → 渡口））；渡口（章节引用-1） |

`summary`：`sections=6`、`records=17`、`entitiesAffected=11`、`creditsDeleted=6`、`itemsKept=2`；`wordCountDelta=-1200`；`notes` 4 条。

**entitiesAffected 计算**：credits 持有者 id（CH-A、CH-B；未指定角色的 `""` 不计实体）+ 事件 3 + 伏笔 2 + 角色 2 + 物品 2 + 地点 2，去重后 11。契约对空串是否计入未明说（§10-3）；若裁定计入则为 12。

> 表中 entries 只列内容，不表示展示顺序；实际顺序按契约的 `name`/`id` 升序（Unicode 码点）生成，预览与实际用同一比较器校验，不跨版本假设中文 locale 排序。

---

## 3. 验收用例

> 证据默认保存到 `.tmp/qa-chapter-deletion/evidence/`；每条用例记录 PASS/FAIL、耗时与请求 ID。P0 为门禁用例；P1/P2 在用例号后标注。

### P · 预览

| ID | 前置/步骤 | 预期 | 证据 |
|---|---|---|---|
| P-01 | 建 D-Fixture；`GET /api/chapters/C3/delete-impact` | 200；`alreadyDeleted=false`、`logId=null`、`reportSource="computed"`；不写 `chapter_delete_logs`；章节 `deleted_at` 仍为空；业务表行数与内容不变 | 响应 JSON + 删除前后 SQL |
| P-02 | 同 P-01，逐项核对 §2.6 | 6 个 section 顺序/字段完整；credits 数值字段正确；summary 为 6/17/11/6/2；notes 4 条；`chapter.volumeId=V2`；`wordCountDelta=-1200` | JSON 断言 |
| P-03 | 先软删 C3，再 GET 预览 | 200；`alreadyDeleted=true`、`logId` 等于删除日志、`reportSource="saved"`；impact 与删除响应深度相等；不重新计算、不新增日志 | 两次 JSON diff |
| P-04（P1） | 手工把 C3 置为软删但不写日志，再 GET 预览 | 200；`alreadyDeleted=true`、`logId=null`、`reportSource="computed"`；按当前残留数据计算；不新增日志 | JSON + SQL |
| P-05 | 新建只有正文、无任何关联的章节，GET 预览 | 200；`sections=[]`；summary 的 sections/records/entitiesAffected/creditsDeleted/itemsKept 全 0；notes 仍 4 条；`wordCountDelta=-本章字数` | JSON |
| P-06 | 连续调用预览 3 次 | 3 份 impact 完全一致；无副作用；fixture 规模下响应 < 1s（P2 记录） | 3 份 JSON + 耗时 |

### D · 删除执行与报告

| ID | 前置/步骤 | 预期 | 证据 |
|---|---|---|---|
| D-01 | 建 D-Fixture；`DELETE /api/chapters/C3` | 200；`success=true`、`hard=false`、`alreadyDeleted=false`、`logId` 非空、`reportSource="computed"`；impact 与 P-01 预览深度相等 | 响应 + diff |
| D-02 | 删除后查 `chapter_delete_logs` 与 `GET delete-log` | 恰好 1 行；`chapter_id/title/order/word_count` 与 C3 一致；`reason="delete"`；`impact` 可解析且等于响应；`createdAt` 为毫秒；GET 返回同一份且 `reportSource="saved"` | SQL + 响应 |
| D-03 | 删除后查章节列表/回收站/项目字数 | 活跃列表无 C3；回收站含 C3；`deleted_at` 非空；项目总字数 6000→4800 | 列表 JSON + SQL |
| D-04 | 删除后查所有业务表 | 按 §2 的删除后状态；无 C3 引用残留在本次迁移范围内 | SQL 快照 |
| D-05 | 对比预览与响应 | impact 规范化后深度相等（含数组顺序、notes）；仅信封字段不同 | 自动 diff |
| D-06 | 对同一章节再次 DELETE | 200；`alreadyDeleted=true`、`reportSource="saved"`、`logId` 与首次相同；impact 相同；日志仍 1 行；章节 `deleted_at`/`updated_at` 不变；积分/物品/角色不再变化 | 两次响应 + SQL |
| D-07 | 两个并发 DELETE（P1） | 两个请求都 200；一个 `alreadyDeleted=false`，一个 `true`；最终 1 条日志；数据只清理一次；无 5xx/panic | 并发脚本 + SQL |
| D-08 | 建 `BEFORE INSERT ON chapter_delete_logs` 的 `RAISE(ABORT)` 触发器后删除（P1） | 删除 5xx；章节仍活跃；角色/物品/积分/事件/伏笔全部保持删除前状态；无半份报告 | SQL 前后快照 |
| D-09（P1） | 预置 505 条旧日志（不同 `created_at`）后软删一章 | 新日志存在；项目日志总数 = 500；最旧 6 条被清理；新日志不被清理 | SQL |
| D-10 | 删除后立即再调预览（若章节仍在回收站） | 返回保存报告；不重新扫描业务表（可用 SQL 快照/查询计数佐证） | JSON + SQL |

### C · 系统积分

| ID | 前置/步骤 | 预期 | 证据 |
|---|---|---|---|
| C-01 | 删除 C3 后查流水 | 只剩 CR-A4、CR-B2；CR-A1/A2/A3/B1/U1/L1 全删；共 6 笔 | SQL |
| C-02 | 删除后按角色重算余额与 impact entries | 沈砚 30、林疏 100、未指定 0；entry 字段 `deletedCount/gainAmount/spendAmount/giftCount/balanceBefore/balanceAfter/delta` 分别为 4/61/20/1/71/30/-41、1/0/10/0/90/100/+10、1/7/0/0/7/0/-7；detail 文案符合 §1.3 | SQL + JSON |
| C-03 | 检查 gift | CR-A3 删除但 5 不计入余额；沈砚余额差 41 = 50+11-20，不含 5；报告注明「赠予 1 笔」 | 计算日志 |
| C-04 | 旧行 CR-L1（`chapter_id IS NULL`，chapter=3） | 仍按 order 命中并删除；计入 creditsDeleted；不误删其他 order | SQL |
| C-05 | 检查保留流水 | CR-A4（C1）、CR-B2（C2）整行不变（含 `updated_at`） | SQL |
| C-06（P2） | C3 上 gain 12.5、spend 2.5 | 余额精确变化 10；JSON/展示无 9.999999；报告数字一致 | SQL + JSON |
| C-07 | `POST/PUT /api/credits` 使用 `chapterId` | 空串 → 400「chapterId 不能为空」；不存在/回收站 → 400「章节不存在」；活跃 → 201/200 且 DB 同时写 `chapter_id` 与当前 order；响应 `chapterId` 与 `chapter` 正确 | 响应 + SQL |
| C-08 | 只给数字 `chapter` | 能映射活跃章节 → 写 `chapter_id`；映射不到 → 201/200，`chapter_id=NULL`、`chapter` 保留原值；旧测试 `credits_crud_validation_and_scope` 不回归 | 响应 + SQL |
| C-09 | 更新积分未给 chapter/chapterId 且已有 chapter_id | `chapter` 重解析为该章当前 order；不丢锚点 | 响应 |
| C-10 | 直接 SQL 插入一条 `chapter_id` 指向已软删章节的积分（模拟旧数据/外部写入），再读取 | 列表/详情 `chapterId` 保留、`chapter=null`；不得显示错章号 | API JSON |
| C-11 | 插入 `chapter_id=C4`、`chapter=3` 的不一致行，删除 C3 | 该行**不**被删除（`chapter_id` 非空时不按数字兜底）；删除 C4 时才删除 | SQL + JSON |

### I · 物品

| ID | 前置/步骤 | 预期 | 证据 |
|---|---|---|---|
| I-01 | 删除后查 IT-A | 行仍存在；四数组均 `[]`；名称/类型/价格不变 | SQL |
| I-02 | 删除后查 IT-B | `chapters=[C2]`；holders 只剩 C2 gained；states 只剩 C2；`current_holders=["CH-B"]` | SQL |
| I-03 | 删除后查 IT-C | 整行不变（含 `updated_at`） | SQL 前后 diff |
| I-04 | impact items section | `count=2`、`itemsKept=2`；entries 含玉佩/青锋剑，detail 符合契约格式；无 UUID 作为 name | JSON |
| I-05 | 全表物品数 | 删除前后都是 3；不得静默删除 | SQL |
| I-06 | 物品写入规范化 | `chapters` 数字→id、无效丢弃；holders/states 的 `chapterId`/数字规范化；无效锚点条目丢弃；提供 holders 未给 currentHolders 时重算 | API + SQL |
| I-07 | 直接插入 `chapters=[3]`、holder/state `chapter=3`（无 chapterId）并删除 C3 | 数字兼容按 order 命中并清理；再插入 `chapterId=C4, chapter=3` 的不一致 holder/state，删除 C3 时不得命中（chapterId 优先） | SQL |

### H · 角色与关系

| ID | 前置/步骤 | 预期 | 证据 |
|---|---|---|---|
| H-01 | 删除后查角色表 | CH-A/B/C 三行都存在；除 `updated_at` 外基础字段不变 | SQL |
| H-02 | 查 `chapters` | CH-A=[C1]、CH-B=[C2]、CH-C=[C2]；无 C3 | SQL |
| H-03 | 查 `states` | CH-A 只剩 C1 条目；CH-B 只剩 C2 条目；C3 条目删除；其他字段不变 | SQL |
| H-04 | 查 `relations` | 两条关系都保留；师徒条目无 `chapterId`/`chapter`；宿敌/同门锚点仍在；无重复 `(targetId,type)` | SQL |
| H-05 | `GET /api/characters/CH-B`（含 backRelations） | 来自 CH-A 的师徒关系仍可见；方向语义不变；无章节徽标；不因删章删除关系 | API JSON |
| H-06 | impact characters section | count=2；detail 含「出场引用 -1；状态 -1（…）；关系锚点 -1（师徒 → …）（保留角色）」 | JSON |
| H-07 | 角色写入规范化 | 关系/状态 `chapterId` 优先；数字 `chapter` 映射为 id；无效关系锚点去锚、无效 state 丢弃；响应投影 `chapter` 正确 | API + SQL |
| H-08 | 直接插入旧格式 `chapters=[3]`、关系/状态 `chapter=3`（无 chapterId），删除 C3 | 防御性按 order 命中：出场引用移除、状态条目删除、关系只去锚；角色保留，不误删 | SQL |
| H-09 | 插入关系/状态 `chapterId=C4` 且 `chapter=3` 的不一致旧行，删除 C3 | `chapterId` 优先：不得删除/去锚该条目；删除 C4 时才处理 | SQL |

### E · 事件、伏笔、地点、保留引用

| ID | 前置/步骤 | 预期 | 证据 |
|---|---|---|---|
| E-01 | 删除后查 `timeline_events`/`story_events` | TL-1/TL-2/SE-1 删除；TL-3/SE-2 保留；impact events count=3，顺序为 TL-1、TL-2、SE-1（各自 id 升序） | SQL + JSON |
| E-02 | 删除后查 `foreshadows` | FS-1 删除；FS-2 `payoff_chapter=NULL`、其他字段不变；FS-3 不变；impact foreshadows 顺序 FS-1、FS-2，detail 区分播种/回收 | SQL + JSON |
| E-03 | 删除后查 `locations` | 三个地点都保留；LOC-1 `chapters=[C4]`；LOC-2 `chapters=[]`；LOC-3 不变；LOC-1 的 `nearby → 渡口` 关系仍在且 `chapter`/`chapterId` 键已移除；impact locations 中 LOC-1 detail 为「章节引用 -1；关系锚点 -1（nearby → 渡口）（保留地点）」、LOC-2 为「章节引用 -1（保留地点）」 | SQL + JSON |
| E-03a | 地点关系锚点指向其他章节（如 C4）时删除 C3 | 关系与 `chapterId=C4` 锚点原样保留，不进入 impact | SQL |
| E-03b | 清空正文（ContentCleared）命中地点 | 只移除 `chapters[]` 中本章引用；`relations[]` 的 `chapter`/`chapterId` 锚点不动；impact locations detail 不含「关系锚点」 | SQL + JSON |
| E-03c | 旧数字章序引用（`chapters=[3,4]`、关系 `chapter:3`，含整值浮点 `3.0`）删除 C3 | 防御性按 order 命中：`chapters` 移除 3、关系只去锚保留；整值浮点 `3.0` 与整数 `3` 等价 | SQL |
| E-04 | 软删后查批注/划线/快照/文本标记/笔记/大纲/统计/会话 | 全部保留；`notes.linked_chapter_id=C3`；不进入 impact | SQL |
| E-05 | impact notes 与 section | notes 4 条且顺序固定；sections 不含 notes/批注类；详情字段无时间戳 | JSON |

### R · 还原、硬删、清空回收站与过期

| ID | 前置/步骤 | 预期 | 证据 |
|---|---|---|---|
| R-01 | 软删 C3 后 `POST restore` | 200；`deletedAt=null`；`cascadeRestored=false`；`deleteLogId` 等于原报告 ID | JSON |
| R-02 | 还原后查章节顺序 | C3 回到 V2 末尾；全书 order 重排 1..N；活跃列表重新包含 C3 | 列表 JSON |
| R-03 | 还原后查关联数据 | 角色状态/关系锚点、物品章节/流转、积分流水都不恢复；与删除后快照一致 | SQL diff |
| R-04 | 还原后再次 GET 预览/日志 | 预览按当前数据计算（无关联为空），`alreadyDeleted=false`、`logId=null`、`reportSource="computed"`；delete-log 仍返回旧报告 | 两份 JSON |
| R-05 | 还原后再次软删 | 生成**新** `logId`（不同旧值）；报告数 2；delete-log 返回最新；若未新增关联，impact 全 0、sections=[] | SQL + JSON |
| R-06 | 软删后 `DELETE?hard=true` | 200；`hard=true`、`alreadyDeleted=true`；章节行消失；impact 为最近日志；业务数据不再二次级联；`GET delete-impact` 404 | JSON + SQL |
| R-07 | 活跃章节直接 `DELETE?hard=true` | 400「请先移入回收站」；章节仍活跃；无级联 | 响应 |
| R-08 | 软删两章后清空回收站 | 返回 removed 数；章节行消失；日志保留；关联数据不再二次变化；批注等子表清理（见 R-12） | JSON + SQL |
| R-09（P1） | 手工造「已软删但无报告」的旧章节 | 预览/幂等软删/硬删返回 `alreadyDeleted=true`、`logId=null`、`reportSource="computed"`；不重复级联、不新增日志；还原 `deleteLogId=null` | JSON + SQL |
| R-10 | 对活跃/不存在章节 restore | 400「章节不在回收站中」；无数据变化 | 响应 |
| R-11 | 硬删含自有子表的章节 | `annotations`/`earmarks`/`snapshots`/`text_markers` 按 `chapter_id` 删除；`notes.linked_chapter_id` 置 NULL；`outline_nodes`/`writing_stats`/`ai_conversations` 保留；日志保留 | SQL |
| R-12 | 清空回收站/30 天过期清理 | 同样删除子表、notes 置 NULL；不重复级联；日志保留；`delete-log` 可读；`delete-impact` 404 | SQL + JSON |
| R-13 | 硬删后 `GET delete-log` | 200；返回 `chapterTitle/chapterOrder/wordCount/reason/createdAt/impact`；`alreadyDeleted=true`；不要求章节行存在 | 响应 |

### M · 旧库迁移

| ID | 前置/步骤 | 预期 | 证据 |
|---|---|---|---|
| M-01 | 旧角色 `relations[].chapter=3`、`states[].chapter=3`，打开项目 | DB 中关系/状态写 `chapterId=C3`，数字 `chapter` 删除；读取 API 返回 `chapterId` 与派生 `chapter=3`；关系不丢、方向不变 | DB + API |
| M-02 | 旧物品 `chapters=[1,3]`、holders/states 数字，打开项目 | 合法序号映射为 ID 并去重；已是合法 ID 原样保留；`current_holders` 按重算后写回 | DB |
| M-02a | 旧地点 `chapters=[1,3]`、关系 `chapter=3`（无 `chapterId`），打开项目 | `chapters` 数字映射为 ID 并去重；关系写 `chapterId=C3`、删除数字 `chapter`；已是合法 ID 的条目保留；无效引用丢弃 / 只删锚点并 warn；`updated_at` 不变；重复打开字节级一致 | DB + 日志 |
| M-03 | 旧积分 `chapter=3`，打开项目 | `chapter_id=C3` 回填；`chapter` 保留；API 同时返回 `chapterId`/`chapter`；新列索引存在 | DB + API |
| M-04 | 两个章节同为 order=3（一个活跃、一个回收站） | 映射到活跃章节 ID；若都活跃按 `created_at`、`id` 稳定取第一；不崩 | DB |
| M-05 | 同一旧库连续打开 3 次 | 三份 JSON/列值字节级一致；不重复迁移；`updated_at` 不变；积分无重复回填 | SQL 快照 |
| M-06 | 字段已是合法 `chapterId` | 不被改写；不因字符串含数字被误当序号 | DB |
| M-07 | 脏引用：order=99、空串、非法类型 | 关系只去锚保留；states/holders 删条目；`chapters` 丢引用；积分 `chapter_id=NULL`；warn 有计数；无 panic/500 | DB + 日志 |
| M-08 | JSON 为 null、非法 JSON、对象、混合数组 | 迁移不崩；按空数组/合法条目清洗；无锚点 state/holder 原样保留；再次打开稳定 | DB |
| M-09 | 旧库没有 `chapter_delete_logs`/`chapter_id` | 打开后表与列/索引齐全；可插入/读取报告；重复打开不报 duplicate | `sqlite_master` + CRUD |
| M-10 | 新项目建库 | 新表/新列从 `project_tables.sql` 直接创建；重复打开无 duplicate column/table | SQL + 日志 |
| M-11 | P0 既有 `characters.chapters` 数字→ID、关系 sanitize、合并测试 | 全部仍通过；不改变旧字段语义 | `cargo test -p novel-domain` |
| M-12 | 迁移前已有软删章节，旧数字引用指向其 order（如 `locations.chapters=[3]` / 关系 `chapter=3`） | 映射到该**回收站章节的 ID**（同 order 多章时活跃优先；`order_to_id` 包含回收站章节），**不触发级联**；读取投影时回收站章节不算活跃 → `chapter: null`，不显示错章；历史已丢失的关联不凭空恢复 | DB + API |
| M-13 | `chapter_id` 已有值但章节不存在（P1） | 保留 `chapter_id` 并 warn，不置空、不丢行 | DB + 日志 |
| M-14 | 旧数字引用为整值浮点（`chapters=[3.0]`、关系 `chapter=3.0`） | 按整值浮点兜底（`integral_i64`）视为 `3` 命中：迁移映射为章节 ID；删除时按 order 命中并清理 | DB + SQL |

### N · 重排、投影与章节 ID 稳定性

| ID | 前置/步骤 | 预期 | 证据 |
|---|---|---|---|
| N-01 | 删除 C3 后还原（C4 原 order=4 变为 3） | 角色关系锚点、物品引用、积分仍解析到 **C4 标题**，不是新的第 3 章；徽标显示 C4 当前序号 | API + UI |
| N-02 | 把 C5 移到 V1 末尾触发重排 | 原指向 C4/C5 的引用仍指向各自章节；不因数字变化串章 | SQL + API |
| N-03 | 卷顺序调整/章节 reorder/插队后 | 同上；`chapterId` 不变；派生 `chapter` 随新 order 更新 | API |
| N-04 | 指向已删 C3 的旧数字锚点 | 删除后不显示章节徽标；还原 C3 后也不自动重新锚定；不得显示成新 order=3 的 C5 | API + UI |
| N-05 | 前端关系/状态/物品/积分列表 | 优先 `chapterId` 解析标题；未命中不显示徽标；旧数字显示「第 N 章」但不串章 | 截图 + DOM |
| N-06 | 角色/物品锚定回收站章节（P1） | 写入允许；响应 `chapterId` 保留、`chapter=null`；不显示错章；还原后 `chapter` 恢复当前 order | API + UI |

### A · API 错误与边界

| ID | 前置/步骤 | 预期 | 证据 |
|---|---|---|---|
| A-01 | 四个章节接口均不带 `X-Project-Id` | 400，信息包含 `projectId`；无数据变化 | 响应 |
| A-02 | `GET delete-impact`/`DELETE` 用不存在章节 ID | 404「章节不存在」；无日志新增 | 响应 |
| A-03 | 用项目 A 的头访问项目 B 的章节 | 404；不跨项目读取/删除 | 响应 |
| A-04 | `GET delete-log` 对从未删除的章节 | 404「暂无删除记录」；不新建报告 | 响应 |
| A-05 | 活跃章节 `DELETE?hard=true` | 400「请先移入回收站」；不级联 | 响应 |
| A-06 | 活跃/不存在章节 `POST restore` | 400「章节不在回收站中」；无数据变化 | 响应 |
| A-07 | 项目不存在 | 404「项目不存在」（四接口一致） | 响应 |
| A-08 | 所有 impact/log 响应 | JSON 可解析；无 `NaN`/`Infinity`；entry.name 非 UUID；时间为毫秒整数；impact 无时间戳 | schema 校验 |
| A-09 | 删除响应信封 | `data.impact/logId/alreadyDeleted/reportSource` 与契约一致；`hard` 在 `data` 内 | 解析器单测 |

### U · UI 交互

| ID | 前置/步骤 | 预期 | 证据 |
|---|---|---|---|
| U-01 | 章节行点删除，等待预览 | 应用内弹窗：先显示「正在计算删除影响…」；成功后标题「删除章节「{title}」？」；副标题含字数；按后端顺序渲染 section；分区头 label + 策略徽标（删除/保留/部分删除）+「{count} 项」；条目最多 3 条，超过显示「共 {count} 项」；credits 额外显示「结余 {before} → {after}」；底部固定警示「移入回收站会立即清理这些关联，还原章节不会恢复。」；notes 4 条；按钮「取消」/「移入回收站」；默认焦点取消；Esc 关闭；取消不发 DELETE | 截图 + DOM + 请求日志 |
| U-02 | 拦截预览接口返回 500 | 弹窗退回简单确认，文案「暂时无法读取删除影响。移入回收站仍会清理本章关联的角色状态、物品流转与积分流水，且还原章节不会恢复。」；仍需确认才 DELETE；可取消；不得静默删除 | 截图 + 请求日志 |
| U-03 | 确认删除成功 | 弹窗关闭/刷新；轻提示「已移入回收站」+ 操作「查看影响」；点击打开报告弹窗（标题「删除影响 · {chapterTitle}」，副标题「删除于 {时间} · 当时第 {order} 章 · {wordCount} 字」）；内容与预览一致；底部按钮「关闭」 | 截图 + JSON 对照 |
| U-04 | 打开回收站，点「删除影响」；再测无日志行 | 有日志：显示保存报告；无日志：轻提示「这一章没有保存的删除记录」 | 截图 |
| U-05 | 删除后查看角色关系/状态、物品、积分列表 | 章节徽标按 `chapterId` 解析活跃章节标题；未命中不显示徽标；旧数字显示「第 N 章」；不得出现错章 | 截图 + DOM |
| U-06 | 还原章节 | 轻提示「已还原「{title}」（删除时清理的关联数据不会恢复）」；章节回到列表；关联仍为空 | 截图 |
| U-07 | 全流程监听 `dialog`、`pageerror`、console | 原生 `confirm/alert` 调用 0；无未处理异常/WASM panic；失败有中文提示 | 事件日志 |
| U-08（P2） | 可访问性 | `role=dialog`/`aria-modal`、焦点圈闭、Esc 关闭、中文 ≥12px、颜色用视觉 token、无硬编码 hex | DOM/截图 |
| U-09 | 无关联章节删除 | 显示「这一章没有关联的角色、物品、积分等数据，可以放心移入回收站。」；不出现空 section；仍可取消/确认 | 截图 |
| U-10 | 某 section entries >100（P1） | section 头显示真实 count；条目区显示「共 {count} 项（仅列出前 100 项）」；预览/报告一致 | 截图 + JSON |
| U-11 | 打开预览→取消→新增一条本章积分→30 秒内再次打开 | 第二次预览看到新增流水（`delete-impact` 不得命中 30s GET 缓存）；count/结余变化正确 | 请求日志 + 截图 |
| U-12 | 关系表单/积分表单保存 | 关系表单章节下拉提交 `chapterId`（请求体无数字 `chapter`）；积分表单章节下拉提交 `chapterId`；无章节时积分保留 `chapter:1` 并提示 | 请求体 + 截图 |
| U-13 | 报告弹窗 notes | 4 条固定说明可见（可折叠但默认至少 1 行 +「更多」）；覆盖保留/硬删/伏笔/积分四类语义；第 2 条以 §10-1 裁定后的文案为准 | 截图 |
| U-14 | 积分表排序/章节列 | 按解析后的当前章节 order 排序；章节列显示标题（空标题「第 N 章」）；未命中显示「—」；旧数字「第 N 章」 | 截图 + DOM |

### X · 清空正文联动（`PUT`）

| ID | 前置/步骤 | 预期 | 证据 |
|---|---|---|---|
| X-01 | 在独立夹具中为活跃章节 C4（1300 字）补 1 条积分、CH-A 的 C4 状态/关系锚点、IT-C 的 C4 holder/state；`PUT` 正文改为 ≤20 字 | 200；响应顶层出现 `impact`；写 1 条日志 `reason="content_cleared"`；章节仍活跃（`deleted_at=null`）；`wordCountDelta=-1300`（清空前字数） | 响应 + SQL |
| X-02 | 同 X-01 核对业务数据 | 与删除 C4 相同的 planner：角色/物品/积分/事件/伏笔/地点按策略清理；地点只清 `chapters[]`、关系锚点不动（`ContentCleared`）；章节本身不删 | SQL |
| X-03 | 同 X-01 查 `GET delete-log` | 返回 `reason="content_cleared"`、`alreadyDeleted=false`、`reportSource="saved"`；impact 与响应一致 | JSON |
| X-04 | 对回收站章节 PUT 正文改为空 | 不触发联动、不写日志、响应无 `impact`；章节仍可编辑、仍软删 | 响应 + SQL |
| X-05 | 已 ≤20 字的活跃章节再次 PUT 为空 | 不重复清理、不新增日志、响应无 `impact` | SQL |
| X-06（P1） | 用 `RAISE(ABORT)` 触发器阻止日志插入后 PUT 清空 | PUT 5xx；正文保持原值；关联数据全部保持原样；无半份日志 | SQL 前后 |

### W · 写入规范化（API 层）

| ID | 前置/步骤 | 预期 | 证据 |
|---|---|---|---|
| W-01 | `POST/PUT /api/characters` 关系/状态带 `chapterId=C3` | DB 只存 `chapterId`；响应 `chapterId` + `chapter=3`；无数字 `chapter` 存储 | SQL + API |
| W-02 | 关系/状态只带数字 `chapter=3` | 映射为 C3 id 后存储；响应 `chapter=3`；回收站章节也可映射 | SQL + API |
| W-03 | 关系/状态锚点无效（不存在/空串） | 关系保留但去锚；state 条目丢弃；响应不报 500；投影 `chapter=null` 或不显示 | API + SQL |
| W-04 | 物品 `chapters`/holders/states 传 `chapterId` 与数字混合 | 合法条目规范化；无效条目丢弃；`current_holders` 按剩余 holders 重算；显式 `currentHolders` 原样保存 | API + SQL |
| W-05 | 积分 `chapterId` 指向回收站/不存在/空串 | 400「章节不存在」/「chapterId 不能为空」；不写库 | 响应 |
| W-06 | `backRelations` 投影 | 第三方关系中的 `chapterId` 同规则投影；未命中 `chapter=null`；无错章 | API |
| W-07（P2） | detection 写物品 | 前端 `item_body` 使用 `chapter_id` 写 `"chapters":[id]`，不再写数字 order（代码审查/单测） | 代码审查 |

---

## 4. 测试环境、数据准备与清理

1. **只用临时项目**：通过 API 新建 `QA-章节删除-*` 项目；不得使用「平和苍穹」或 8415 项目。
2. 建 C1–C5、V1/V2、角色、物品、积分、事件、伏笔、地点、批注等；除 CR-L1 外全部走 API，CR-L1 在迁移完成后用 SQL 手工插入 `chapter_id=NULL`。
3. 创建后保存完整 SQL 快照（`.tmp/qa-chapter-deletion/evidence/fixture-before.sql`），用于「预览不改数据」「事务回滚」对比。
4. 本地验证优先独立实例（不要重启 3774）：

```powershell
$env:PORT='3777'
$env:HOST='127.0.0.1'
$env:DB_PATH='G:\zhouyan\.tmp\qa-chapter-deletion\data\data.db'
$env:WEB_DIST_PATH='G:\zhouyan\apps\web-rs\dist'
.\apps\server-rs\target\debug\novel-server-rs.exe
```

5. 测试结束删除临时项目；若无法删除，保留 `.tmp` 证据并说明残留路径，**不得动真实项目库**。
6. UI 使用独立 3777 + 最新 `dist`；若复用 3774，只允许临时项目，不得清空真实回收站。

---

## 5. 自动化计划

### 5.1 Rust 单元/集成测试（接口就绪后由 QA 新增，避免与后端测试文件冲突）

实际文件（2026-12-25）：

- `apps/server-rs/crates/domain/tests/chapter_deletion_acceptance.rs`（QA，本轮新增）
  - 已覆盖：D-Fixture 预览字段与 summary、预览=删除响应深度相等、物品保留与 `current_holders` 重算、积分流水删除与余额（含未指定角色 7→0）、角色状态/关系锚点、事件/伏笔/地点、删除日志落库与 `delete-log` 回读、重复软删幂等、还原 `cascadeRestored=false`、还原后再删生成新日志、硬删不重复级联；清空正文 `ContentCleared` 安全范围（不删积分/角色状态/关系锚点/物品状态，章节仍活跃，日志 `reason=content_cleared`）；只传 `content` 不传 `wordCount` 时按正文推导并同步章节/项目字数，二次请求不重复写日志。
  - 待补：`BEFORE INSERT` 触发器回滚、日志 500 条上限、写入规范化。
- `apps/server-rs/crates/domain/tests/chapter_delete_impact.rs`（后端新增，非 QA 文件）
- `apps/server-rs/crates/domain/tests/chapter_delete_migration.rs`（QA，本轮新增）
  - 用当前 schema 建库后降级成 1.5.0 旧库（删 `credit_transactions.chapter_id`、删 `chapter_delete_logs`），交给 `project_pool` 走真实兼容补丁路径。
  - 2026-12-25 22:03 修复后已 **PASS**（补列/建表已移入 `apply_project_compat_patches`，旧流水 `chapter_id` 回填为 `ch-legacy`）。
- `apps/server-rs/crates/domain/tests/map_locations.rs`（地图 / 地点新增）
  - 已覆盖：地点 `chapters[]` 与 `relations[]` 锚点写入规范化与读投影（回收站章节 `chapter: null`、`chapterId` 保留）；删章清地点关系锚点并保留关系、报告含「章节引用 -1；关系锚点 -1（nearby → 邻镇）（保留地点）」；清空正文只清 `chapters[]` 不动锚点；整值浮点章序兜底；`assign-coords` v2（补全缺失分组、幂等、避开已有坐标）。
- `domain/tests/chapters.rs` 的旧断言已由后端按新策略更新（`item-orphan` 保留、三数组清空）。

已执行：

```powershell
cargo test -p novel-domain --test chapter_deletion_acceptance   # 3 passed
cargo test -p novel-domain --test chapter_delete_migration      # 1 passed
cargo test -p novel-domain                                      # 迁移修复后通过
```

迁移探针：`.tmp/qa-chapter-deletion/migration-probe.cjs`（Node `node:sqlite`，用 `HEAD` 的 1.5.0 schema 建旧库，再执行当前 `project_tables.sql`）。

命令：

```powershell
cd apps\server-rs
cargo test -p novel-domain
cargo test -p novel-db
cargo test --workspace
cd ..\web-rs
cargo check --target wasm32-unknown-unknown
node build.mjs
```

### 5.2 现场 API 矩阵脚本

`.tmp/qa-chapter-deletion/api-matrix.cjs`（Node 18+，内置 fetch）：

- `BASE_URL` 默认 `http://127.0.0.1:3777`；`X-Project-Id` 指向临时项目；
- 建夹具 → P → D → C/I/H/E → R → M（可复用 Rust 测试）→ N → A → X → W；
- 每步把请求/响应/断言写入 `evidence/<case>.json`；
- 结束时输出 `SUMMARY: X/Y PASS` 与 `exceptions=N`；
- 不跑番茄接口、不碰真实数据。

2026-12-25 实测（临时端口 `3781` + 临时 DB，未触碰 38401 /「平和苍穹」）：**30/30 PASS**，证据在 `.tmp/qa-chapter-deletion/api-evidence/`。

- 通过：旧库迁移后 preview 200（修复前 500）、预览=实删、日志回读、积分 71→30 / 90→100 / 未指定 7→0、物品保留、事件/伏笔、幂等/还原/硬删、重排后 `chapterId` 不变且 `chapter` 投影更新。

### 5.3 UI Playwright（Edge headless）

`.tmp/qa-chapter-deletion/ui-chapter-deletion.cjs`（不入库）：

- 独立 3777 + `WEB_DIST_PATH=apps/web-rs/dist`；
- 临时项目走 U-01..U-14；
- 截图：`ui-U01-impact-dialog.png`、`ui-U02-fallback.png`、`ui-U03-report.png`、`ui-U04-trash-report.png`、`ui-U05-stale-anchor.png`、`ui-U06-restore.png`、`ui-U10-truncated.png`、`ui-U11-cache-bypass.png`；
- 收集 `page.on('dialog')`、console、pageerror；
- 结束删除临时项目并核对项目列表恢复原状。

2026-12-25 实测（临时 `3782` + 临时项目 + 最新 `dist`）：**11/11 PASS**。

- 覆盖：删除确认弹窗（6 分区 + 积分「结余 40 → 10（-30）」+ 保留角色/物品 + 固定警示）、删除 toast「查看影响」、删除报告（删除于时间/当时第 3 章/1200 字）、回收站「删除影响」、还原提示「删除时清理的关联数据不会恢复」、无 WASM panic/pageerror/console error。
- 截图：`.tmp/qa-chapter-deletion/ui-shots/U2-delete-impact-dialog.png`、`U5-deleted-toast.png`、`U6-delete-report.png`、`U8-trash-impact.png`、`U9-restore-toast.png`。

前端积分故障注入（2026-12-26，临时 `3783` + 临时项目 + 最新 `dist`，脚本 `.tmp/qa-chapter-deletion/ui-credits-fault.cjs`）：**7/7 PASS**。

- 章节列表延迟：下拉显示「加载章节中…」，「记一笔」禁用并提示加载中，期间无 `POST /api/credits`；放行后选项与按钮恢复。
- 章节列表 500：下拉显示「章节加载失败」，按钮保持禁用并提示失败，无 `POST /api/credits`；仅出现 1 条注入 500 的预期 Chromium 资源 console error，无未处理异常。
- 删除当前选中章：经章节面板真实删除第二章并触发刷新后，积分面板的失效 `chapterId` 自动改选为现存第一章；随后提交的 `POST /api/credits` 与回读流水均指向第一章，未静默落至已删章。
- 全程无 WASM panic / pageerror；临时项目已删除并确认不在项目列表。
- 截图：`.tmp/qa-chapter-deletion/ui-fault-shots/F1-credits-loading-delay.png`、`F2-credits-load-500.png`、`F3-credits-stale-reselected.png`、`F4-credits-post-current-chapter.png`；报告：`ui-fault-report.json`。

### 5.4 迁移夹具

用 Rust `ProjectStore` 建临时项目库 → 直接插入旧 JSON/旧列 → 关闭 pool → 重新 `project_pool` 打开触发迁移 → 多次重开比对；不通过手工改真实库。

---

## 6. 执行顺序与退出标准

1. 契约/后端接口可运行后，先跑 M（迁移）与纯 domain 测试，确认旧库不炸。
2. 再跑 P/D/C/I/H/E（删除主链路），确认 I1、I2、I3。
3. 再跑 R/N/X（还原、硬删、重排、清空正文），确认 I4、I5、I6。
4. 最后跑 A/UI/W，确认用户可见行为、文案、写入规范。
5. 退出标准：
   - P0 用例 0 FAIL；
   - `cargo test --workspace` 0 failed；
   - wasm check、`node apps/web-rs/build.mjs` 通过；
   - 预览=实际 diff 0；
   - 临时项目清理完成，真实项目数据未改动；
   - 遗留风险（§1.10、§9）在报告中逐条列出。

---

## 7. 报告模板

```text
结论：PASS / FAIL
环境：BASE_URL、构建时间、commit、数据库路径
总计：P0 x/x PASS，P1 x/x PASS，P2 记录 n 条
失败：用例 ID / 请求 / 期望 / 实际 / 复现命令
关键证据：预览-实际 diff、积分余额表、迁移前后 SQL、UI 截图路径
回归：cargo test 结果、wasm check、P0 角色/地点测试
清理：临时项目 ID、是否已删除
残留风险：...
```

---

## 8. 契约对照（执行时保持不变）

| 本文主题 | 契约位置 | 说明 |
|---|---|---|
| planner 唯一、预览=实际 | §0.1、§4.4、§4.5 | Impact 不含时间戳；section 顺序/排序/截断固定 |
| 删章级联策略 | §2.1、§2.2 | 实体保留、物品不再静默删除、积分按 ID 命中 |
| API 响应/错误 | §4.1–§4.9 | `reportSource`、`alreadyDeleted`、`logId` 信封字段 |
| 硬删/清空/过期 | §5.2、§5.4 | 不重复级联；删章节自有子表；日志保留 |
| 清空正文联动 | §5.5 | 同一 planner；`reason=content_cleared`；顶层 `impact` |
| 日志与 500 条上限 | §5.6、§6.1 | 硬删后仍可读；插入时清理最旧 |
| 引用 ID 化/迁移 | §7 | 严格幂等、无 updated_at 变更、脏数据清理口径 |
| 读取投影/写入规范化 | §7.4–§7.6 | `chapter:null` 不显示错章；积分 chapterId 仅活跃 |
| 前端流程/文案 | §8 | 弹窗、报告、回收站、表单、缓存绕过 |

**本文与契约不一致时以契约为准。** 若契约后续改动以下内容，需同步修改本文：section 顺序/字段、summary 计算、notes 文案、迁移清理口径、日志上限、清空正文语义。

---

## 9. 风险提示（不阻塞但需记录）

- **清空正文联动的前端轻提示已补齐**（P2 关闭）：自动保存触发清理时提示「正文已清空：本章关联的事件、伏笔与出场/物品引用已清理（积分与状态保留）」；契约主路径仍按 §5.5 验收。
- 旧测试「孤儿物品删除」必须改为「保留」，否则会出现假回归/假 PASS；提交前统一更新。
- 若 planner 与实际删除各写一份逻辑，I1 会在后续迭代漂移；代码审查应要求同一函数、同一 section 组装顺序。
- 积分余额若由前端各自计算，删除报告的「前→后」可能与列表显示不一致；验收必须同时比对报告与积分列表 API/UI。
- 重排后若仍有页面直接显示数字 `chapter`，会出现串章；U-05/N-05 必须覆盖。
- 500 条日志上限意味着很老的硬删章节可能无法回看报告；产品需知悉。
- 角色/物品允许锚定回收站章节（响应 `chapter:null`），若 UI 错误显示数字会串章；N-06/U-05 覆盖。
- entries 截断 100 条时，前端只显示前 3 条 + 总数，用户无法在弹窗内看到完整 100 条；契约允许，若产品需要完整列表需另开导出/详情页。
- `outline_nodes`/`writing_stats`/`ai_conversations` 硬删后悬挂 id，相关页面需容忍「章节不存在」。

---

## 10. 契约裁定（QA 发现，2026-12-25 总控确认）

以下为契约内部的表述冲突或未覆盖项。验收暂按「契约正文（§2.2/§4.5/§10.2）」执行；若裁定不同，先改契约再改本文用例。

| # | 位置 | 问题 | QA 暂按 |
|---|---|---|---|
| 1 | 契约 §4.4 `notes` 第 2 条 vs §2.2 / §10.2 | 原第 2 条把大纲关联/写作统计/笔记的硬删行为写得与 §2.2/§10.2 不一致。 | **已裁定**：第 2 条改为「批注、划线、快照、文本标记硬删时删除；笔记解除关联；大纲关联、写作统计与 AI 会话保留」。R-11/E-04 按此断言。 |
| 2 | 契约 §3 引用清单「Impact section」列 vs §4.5 | 清单把保留项标为 `notes` section，但 §4.5 固定 section 不含 notes。 | **已裁定**：Impact 无 `notes` section；§3 该列只是规划分组。E-05 断言 sections 不含 `notes`。 |
| 3 | 契约 §4.4 `summary.entitiesAffected` | credits 未指定角色时 `id=""`，空串是否算实体未明说。 | **已裁定**：不计空串；D-Fixture 期望 `entitiesAffected=11`。 |
| 4 | 契约 §5.5 / §8 | 清空正文联动会清理关联并写日志，但前端没有对应提示流程。 | **已裁定**：API 按 §5.5 验收（X 组）；前端提示列为 P2，不阻塞本轮。 |

以上 4 项已按总控 2026-12-25 裁定收敛；其余与契约 v1 一致。
