# 角色模块 P0 契约（关系语义 / 级联 / 出场章节）

> 版本：v1（2026-12-22）
> 范围：`apps/server-rs/crates/domain/src/{characters,chapters}.rs`、`apps/web-rs/src/features/{entities,graph}`、detection 写入路径
> 状态：P0 已实现，本文为现行契约；前后端共同依据
> 关联：`docs/design/chapter-volume-management-design.md` §6.1（按章节序号引用的存量风险）

---

## 0. 结论摘要

1. **存储不变**：`characters.relations` / `characters.chapters` 仍是 JSON 列，不拆表；但所有写路径由服务端规范化（sanitize），不再信任客户端数组。拆 `character_relations` 表留待后续（触发条件：需要按关系查询 / 多端并发写 / TS 写路径下线）。
2. **关系唯一键 `(ownerId, targetId, type)`**：同一对角色允许多种 `type`；重复添加按幂等 upsert 处理（200），新增返回 201。
3. **反向不落库**：只存一份记录（owner 视角）；读取时计算只读的 `backRelations` 视图，避免双写一致性。
4. **删除粒度**：`DELETE .../relations/{targetId}?type=xxx` 只删该 type；不带 `type` 保留旧行为（删该目标全部关系）并标 deprecated。
5. **级联**：删除角色时清理所有指向它的入边；合并角色时把所有第三方 `targetId == secondary` 改写为 `primary` 并按唯一键去重。
6. **出场章节改存章节 id**：旧序号数据在项目库打开时幂等迁移；取消「章引用清空即删除角色」的孤儿删除；新增 `GET /api/characters/{id}/appearances`。

非目标（P0 不做）：关系拆表、按关系查询的独立接口、关系的 `chapter` 字段改章节 id（记为历史字段，P1 处理）、TS 后端同步实现新校验（TS 写路径视为弃用，见 §8）。

---

## 1. 现状问题（代码依据）

| 问题 | 位置（函数 / 章节引用；行号可能漂移，以符号名为准） |
|---|---|
| `add_relation` 不校验目标存在 / 重复 / 自反，直接 push 原样 body | `domain/src/characters.rs` `add_relation` |
| `remove_relation` 按 `targetId` 删掉该目标全部关系，无法只删某一 type | `domain/src/characters.rs` `remove_relation` |
| A→B 不写反向，B 的详情看不到入边 | `domain/src/characters.rs` `add_relation` |
| `PUT /api/characters/{id}` 原样写入 `relations` / `chapters` | `domain/src/characters.rs` `update_character` |
| `delete_character` 硬删，不清理其他角色指向它的关系 | `domain/src/characters.rs` `delete_character` |
| 合并只合并双方 relations，不改写第三方指向 secondary 的 `targetId` | `domain/src/characters.rs` `merge_two_characters` |
| `chapters` 存章序号（`order`），卷重排 / 移卷 / 删卷后会静默错位 | `detection/api.rs` `character_body`、`chapters.rs` `cascade_clean_chapter_relations`、`chapter-volume-management-design.md` §6.1 |
| 章引用清空即删除角色（会误删 AI 识别出的角色） | `chapters.rs` `cascade_clean_chapter_relations` |
| 前端整包回写 `relations` / `chapters` | `web-rs/src/features/entities/characters.rs` |

---

## 2. 关系数据模型

### 2.1 记录结构（`characters.relations` 数组元素）

```json
{
  "targetId": "char-b",
  "type": "师徒",
  "direction": "from",          // "from" | "to" | "mutual"，缺省 "mutual"
  "description": "…",           // 可选，≤ 1000 字符
  "chapter": 12                 // 可选，历史字段（章序号），不参与校验，P1 再改 chapterId
}
```

- **唯一键**：`(ownerId, targetId, type)`。`type` 去首尾空白后非空、≤ 64 字符、不含控制字符。
- **ownerId** = 持有该条记录的角色 id（即 `characters.id`）。
- **direction**（从 owner 视角表述）：
  - `mutual`：对称关系，一条记录对双方都成立；
  - `from`：owner 是主体（owner → target）；
  - `to`：owner 是客体（target → owner）。
  - 缺省 / 非法值统一按 `mutual` 处理。
- **自反**：`targetId == ownerId` 永远非法（400）。
- **目标存在**：`targetId` 必须是同项目 `characters` 中存在的 id（404「目标角色不存在」）。
- **数量上限**：单个角色最多 200 条自有关系，超出 400。

### 2.2 反向视图 `backRelations`（只读，不落库）

`GET /api/characters/{id}` 与 `GET /api/characters/projects/{project_id}` 返回的每个角色额外带 `backRelations`：由本项目其他角色 `relations` 中 `targetId == 该角色 id` 的记录推导，字段：

```json
{
  "sourceId": "char-a",         // 记录所有者
  "targetId": "char-b",         // 当前查看的角色
  "type": "师徒",
  "direction": "to",            // 从当前查看角色（char-b）视角翻转：from↔to，mutual 不变
  "description": "…",
  "chapter": 12,
  "mirror": true
}
```

- 客户端**不得**把 `mirror: true` 或带 `sourceId` 的条目回写到 `relations`（PUT sanitize 会丢弃）。
- 关系图 / 列表遍历所有角色的 `relations` 即可覆盖全部边，`backRelations` 只用于详情展示。

---

## 3. API 契约

沿用现有约定：项目作用域走 `X-Project-Id` 头，成功返回 `{ "data": ... }`，时间戳毫秒。`Character` JSON 字段不变，新增只读 `backRelations`。

### 3.1 添加关系（幂等 upsert）

`POST /api/characters/{id}/relations`

请求体：

```json
{ "targetId": "char-b", "type": "师徒", "direction": "from", "description": "…", "chapter": 12 }
```

- 规范化：`type` trim；`direction` 缺省/非法 → `mutual`；只保留白名单字段（`targetId/type/direction/description/chapter`），忽略 `mirror`/`sourceId` 等其他键；`description` trim、≤ 1000 字符。
- 同 `(targetId, type)` 已存在 → 更新该条（`direction` 以请求为准，`description` / `chapter` 提供则覆盖、未提供保留旧值），返回 **200**。
- 不存在 → 追加，返回 **201**。
- 响应：`{ "data": Character }`（含 `relations` 与 `backRelations`）。

错误：400「缺少 targetId」/「不能建立与自身的关系」/「关系类型不能为空」/「关系类型过长」/「关系数量已达上限」；404「角色不存在」/「目标角色不存在」。

### 3.2 删除关系

`DELETE /api/characters/{id}/relations/{target_id}?type=xxx`

- 带 `type`（trim 后非空）：只删除 `targetId == target_id && type == type` 的条目。
- 不带 `type`：兼容旧行为，删除 `targetId == target_id` 的全部条目（deprecated，新代码必须带 `type`）。
- 幂等：没有匹配条目也返回 200，`deletedCount = 0`。
- 响应：`{ "data": Character, "meta": { "deletedCount": n } }`（保留 `data` 为角色对象，兼容旧调用方）。

错误：400「缺少 targetId」；404「角色不存在」。

### 3.3 更新角色（sanitize）

`PUT /api/characters/{id}`（行为不变：不存在则按创建语义新建，201；存在则 200）

- `relations` **缺省** → 保留原值；**提供数组** → 服务端 sanitize 后写入：
  1. 非对象 / 缺 `targetId` / 缺 `type` 的条目丢弃；
  2. `targetId == 自身 id` 丢弃；
  3. `targetId` 不存在于本项目角色 丢弃；
  4. `mirror: true` 或带 `sourceId` 的条目丢弃（防止回写反向视图）；
  5. `type` trim 后为空或超长 丢弃；
  6. 按 `(targetId, type)` 去重，保留**最后一条**；
  7. `direction` 非法 / 缺省 → `mutual`；`description` trim 截断至 1000；只保留白名单字段。
  - sanitize 不返回 400（旧前端整包回写不能因此保存失败），响应返回规范化后的角色。
- `chapters` **缺省** → 保留原值；**提供数组** → 只保留字符串且属于本项目章节 id 的条目，去重保序；数字（旧章序号）与非字符串丢弃（迁移已在读库时完成，见 §5）。**不再接受章序号。**

### 3.4 删除角色

`DELETE /api/characters/{id}`

- 同一事务内：删除角色；遍历本项目其余角色的 `relations`，删除 `targetId == id` 的条目并更新其 `updated_at`。
- 响应：`{ "data": { "success": true, "removedRelations": n } }`（新增 `removedRelations`，旧字段保留）。
- 删除不存在的角色仍返回 200 `success: true`（幂等，与现状一致）。

### 3.5 合并角色

`POST /api/characters/{id}/merge/{target_id}`

在现有合并逻辑（`merge_two_characters` 合并双方 relations，丢弃指向主/被合并角色的条目）之上追加：

1. 对项目内**所有**角色（含主角色）：把 `relations` 中 `targetId == secondaryId` 的条目改写为 `targetId = primaryId`；
2. 改写后若 `targetId == 自身 id`（主角色自己的条目）则丢弃；
3. 按 `(targetId, type)` 去重，保留最后一条（description 拼接沿用现有合并策略）；
4. `chapters` 取双方章节 id 并集、去重；
5. 全部与 `deleteMerged` 在同一事务内完成（含删除 secondary）。

响应结构不变（`primaryId` / `deletedId` / `character` / `mergedItems`）。

### 3.6 出场章节

`GET /api/characters/{id}/appearances`

响应 `{ "data": Appearance[] }`，按章节当前 `order` 升序：

```json
{ "chapterId": "…", "order": 3, "title": "第三章 夜雨", "wordCount": 3200 }
```

- 只返回未删除（`deleted_at IS NULL`）且仍存在的章节；`characters.chapters` 中失效 / 非字符串 id 跳过。
- `characters.chapters` 存**章节 id 字符串数组**（迁移后）。当前写入来源：`PUT /api/characters/{id}`（sanitize）、detection 创建角色时写当前章节 id、合并取并集。
- 软删 / 硬删章节时（`cascade_clean_chapter_relations`）：
  - 改为按**章节 id** 从 `characters.chapters` 移除该章引用；
  - **取消孤儿删除**：即使 `chapters` 被清空也不再删除角色（`chapters.rs` `cascade_clean_chapter_relations` 中的 `DELETE FROM characters` 已移除）；
  - 章节还原（restore）不自动恢复角色出场引用（P0 已知限制，不补写）。
- 写入接口 `PUT /api/characters/{id}/chapters { chapterIds }` 列为 P1；P0 通过角色 PUT 与 detection 写入。
- **来源范围（P0）**：出场章节的唯一真值是 `characters.chapters`（手动编辑 + AI detection 写入）；不从批注 / 故事事件 / 时间线推导汇总，相关数据源列为 P1 评估。

### 3.7 关系图（前端 `graph/mod.rs`）

- 刷新条件由「节点数相同」改为内容签名（节点 id 集合 + 全部 relations 摘要），关系增删改后重绘。
- 同一对角色多条 `type` 的边合并为一条，标签合并展示（如「师徒 / 敌对」），不画重叠直线。

---

## 4. 错误码汇总

| 场景 | 状态码 | 文案 |
|---|---|---|
| 缺少 / 空 `targetId` | 400 | 缺少 targetId |
| 自反关系 | 400 | 不能建立与自身的关系 |
| `type` 为空 / 超长 / 含控制字符 | 400 | 关系类型不能为空 / 过长 / 含非法字符 |
| `direction` 非法 | 不报错 | 归一化为 `mutual` |
| 单角色关系数 > 200 | 400 | 关系数量已达上限 |
| `description` > 1000 | 不报错 | 截断至 1000 |
| 角色不存在 | 404 | 角色不存在 |
| 目标角色不存在 | 404 | 目标角色不存在 |

---

## 5. 旧数据迁移（项目库打开时，幂等）

触发点：Rust `novel-db` 的 `apply_project_compat_patches`（每次 `project_pool` 打开项目库执行，已有同类补丁）。单个项目一个事务；无 schema 变更。迁移只 UPDATE 有变化的行，重复执行零改动。

### 5.1 `characters.chapters`：章序号 → 章节 id

1. 读取该项目全部章节 `id, "order", deleted_at, created_at`，构建 `order → id` 映射；重复 `order`（历史脏数据）时优先未删除章节，其次 `created_at` 最小、再按 `id` 字典序，保证确定性（当前实现此处不记日志）。
2. 对每个角色：
   - 数组元素为字符串且是现存章节 id → 保留（去重保序）；
   - 元素为数字 → 按映射替换为 id；映射不到（章节已删）→ 丢弃并计入日志；
   - 其他类型 → 丢弃。
3. 结果与原值相同则不写库。

### 5.2 `characters.relations`：清洗

按 §3.3 的 sanitize 规则清洗（去重保留最后一条、丢弃自反 / 悬空目标 / 空 type、`direction` 归一化、白名单字段、`description` 截断）。结果不变则不写库。

### 5.3 迁移风险与回退

- **幂等**：每次打开都执行；只有脏数据会变化。
- **失败处理**：事务回滚，保留原数据并记录 warn 日志（`db/src/lib.rs` `migrate_character_json_references` 调用处 `warn!`）；接口层对非字符串 `chapters` 条目容错跳过，应用不崩溃。
- **不可逆点**：章序号 → id 后，回退到 1.4.9 之前的旧二进制会看到字符串章节引用（旧前端/TS 后端按数字解析会显示为空或异常）；关系清洗丢弃的脏条目不可恢复。项目库文件如需保留可先备份。
- **TS 后端**：`apps/server` 仍读写同一 JSON 列，但不会执行迁移与校验；P0 之后角色写路径以 Rust 后端为准，TS 侧不保证一致（见 §8）。

---

## 6. 兼容性

- `Character` 现有字段名与类型不变；新增只读 `backRelations`、删除响应新增 `removedRelations`、关系删除响应新增 `meta.deletedCount` —— 旧调用方可忽略。
- `POST /api/characters/{id}/relations` 旧行为是永远追加，新行为同键返回 200 并更新；旧调用方若依赖重复追加，需要改为不同 `type`。
- `DELETE .../relations/{targetId}` 不带 `type` 语义保持（删全部），仅响应多出 `meta`。
- 旧 React 前端不调用关系专用接口，整包 PUT 会走 sanitize，不会因脏数据报错。

---

## 7. 验收与测试清单

后端（Rust 集成测试，`apps/server-rs/crates/domain/tests/characters_p0.rs`）：

- [x] add：目标不存在 404；自反 400；type 空 / 超长 400；同 `(targetId,type)` 重复添加返回 200 且数组只有一条；不同 type 可并存；201/200 区分。（`relations_validate_upsert_back_relations_and_precise_delete`）
- [x] backRelations：A 对 B 的 `from` 关系，在 B 的详情中显示 `direction: "to"`、`mirror: true`。（同上；`mutual` 不变、`to` 翻转为 `from` 两个分支尚无显式断言，待补）
- [x] remove：`?type=` 只删指定 type，其他 type 保留；不带 `type` 删全部；`deletedCount` 正确；重复删除幂等 200。（同上）
- [x] PUT sanitize：自反 / 悬空 / 重复 / `mirror:true` / 空 type 被丢弃，direction 归一化；`chapters` 数字与非字符串被丢弃。（`put_sanitizes_relations_and_chapters_and_delete_cleans_inbound_edges`）
- [x] 删除角色：其他角色指向它的关系被清除，`removedRelations` 正确。（同上）
- [x] 合并角色：第三方指向 secondary 的关系改写为 primary 并去重；主角色自指被丢弃；`chapters` 取并集。（`merge_rewrites_third_party_edges_and_keeps_chapter_id_union`）
- [x] appearances：按章节 order 排序；已删章节不返回。（`appearances_use_chapter_ids_exclude_annotations_and_survive_chapter_delete`；「卷重排 / 跨卷移动 / 卷排序后仍指向原章节」尚无专门断言，待补）
- [x] 软删章节：只移除角色 `chapters` 引用，不删除角色（即使引用清空）。（同上）
- [ ] 迁移：旧数字章节引用转为 id；重复 order 确定性映射；映射不到丢弃；脏关系清洗；重复打开零改动；新旧混合数据正确。（`db/src/lib.rs` `migrate_character_json_references` 已实现，尚无专门测试，待补）

前端（`web-rs`）：

- [ ] 角色详情展示关系（含入边 `backRelations`）与出场章节 chips，chips 可跳转到对应章节。
- [ ] 新增 / 删除关系走专用接口；删除按 `type` 精准删除。
- [ ] 关系图在关系增删改后重绘；同一对角色多关系合并为单边标签。
- [ ] 无原生 `confirm` / `alert`，无硬编码 hex 颜色，无 10px 以下文字（遵循 `docs/design/yanzhou-visual-identity.md`）。

> 说明：前端 4 项为手工验收项（见 `character-module-p0-acceptance.md`），无自动化测试，保留未勾选。

---

## 7.1 对产品待确认项的答复

| 待确认项 | 结论 |
|---|---|
| 旧 `direction` 缺失时的默认口径 | 缺省或非法值统一按 `mutual`（对称）处理，写入时归一化。 |
| 关系 `chapter` 在出场章节改 id 后的取值 | P0 仍是可选整数历史字段（章序号），不校验、不迁移；新关系建议省略，P1 改 `chapterId`。 |
| `appearances` 响应字段名 | `chapterId` / `order` / `title` / `wordCount`，按 `order` 升序，仅未删除章节。 |
| 出场汇总是否含批注来源 | P0 不含；真值仅为 `characters.chapters`（手动 + AI detection），批注/事件推导留 P1。 |
| 无法映射的旧章序号 | 丢弃并记录 warn 日志，不在数组中保留（避免后续误显示为 id）。 |

## 8. 后续（P1 / 待决）

1. 关系拆表 `character_relations`（唯一约束落库）+ `chapter_characters` 关联表，取决于是否继续保留 TS 后端写路径。
2. `relations[].chapter` 改为 `chapterId`（当前仍为章序号历史字段）。
3. `PUT /api/characters/{id}/chapters` 显式写入出场章节；章节还原时恢复/提示出场引用。
4. 关系图独立接口 `GET /api/characters/projects/{id}/relations`（图规模变大后再做）。
5. 全站范围按章节序号引用的存量数据（`foreshadows` / `timeline_events` / `story_events` / `items.chapters`）统一迁移评估。
