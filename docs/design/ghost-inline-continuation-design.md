# 砚舟 · Ghost 预判与内联续写设计

> 版本：草案 v1（2026-12-20）
> 范围：`apps/web-rs`（Leptos 前端 + `js/editor.ts` TipTap 引擎）、`apps/server-rs/crates/ai-api`、`crates/ai`
> 状态：部分实施：P0 Ghost 预判已上线；P1 内联续写未实施

---

## 0. 结论摘要

把「AI 帮写」收敛成**两层、同一套内联草稿机制**：

| 层 | 触发 | 长度 | 形态 | 写入方式 |
|---|---|---|---|---|
| **Ghost 预判**（零打扰） | 停笔 1.2s 自动 | 8–40 字 | 光标处灰色占位 | `Tab` 采纳；不采纳就继续写，自动消失 |
| **内联续写**（主动发起） | `Ctrl+Enter` / 选区气泡 / 顶栏 | 80–400 字（流式） | 光标处或选区上的「AI 草稿」 | 操作条：`Tab` 采纳 / `Alt+R` 重试 / `Esc` 丢弃 |

两者在编辑器里共用 **ProseMirror 草稿插件 `nmInlineDraft`**：AI 生成的文字**在采纳前只存在于 Decoration**，不写入文档、不触发 `onUpdate` / 自动保存 / undo 栈；采纳时一次性提交为一个事务（**单步撤销**）。

后端拆成两个轻量端点：`POST /api/ai/ghost`（短、非流式、失败静默）与 `POST /api/ai/inline/continue`（SSE 流式、支持 `continue / rewrite / polish / expand / condense`）。

---

## 1. 现状盘点（基于代码）

### 1.1 Ghost 预判链路

```
EditorHost (TipTap)
  ├─ js/editor.ts  GhostText 扩展：Decoration.widget(.nm-ghost-text)，Tab 接受
  └─ src/features/editor/ghost_text.rs  GhostText 组件（headless）
        input/compositionend/focusin/selectionchange → 1500ms 防抖
        → POST /api/ai/ghost { beforeText(末600字), afterText:null, storyNote:null,
                                chapterTitle, maxChars:18 }
        → 200 { ghost } → insertGhostText()
server-rs/crates/ai-api/src/ghost.rs
  40 次/分限流 · 10s 超时 · temperature 0.8 · maxTokens 1024
  build_ghost_messages → complete_chat（非流式）→ sanitize_ghost
  任何失败返回 200 + ghost:""（绝不打断写作）
```

### 1.2 现有问题清单

| # | 问题 | 位置 | 影响 |
|---|---|---|---|
| G1 | Ghost 永远渲染在**文档末尾**（`doc.content.size - 1`），而不是光标处 | `js/editor.ts` `insertGhostText` | 光标在中间段落时提示出现在文末；`Tab` 仅在 `selection.from === ghost.pos` 时生效 → 中段根本按不了 Tab |
| G2 | 前端没传 `afterText` / `storyNote` / `projectName`，后端能力空转 | `ghost_text.rs` | 光标后有文字时会重复；人物设定不受约束 |
| G3 | 请求发出后用户继续打字**不会中止**在途请求，只在响应回来时丢弃 | `ghost_text.rs` | 白烧 token、白占 40 次/分额度 |
| G4 | `focusin` / `selectionchange` 也会排请求 | `ghost_text.rs` | 只是点来点去也会 1.5s 后冒提示，干扰 |
| G5 | `maxTokens: 1024` 只为 8–25 字 | `ghost.rs` | 延迟与费用浪费；上限 25 字偏短 |
| G6 | 没有「换一条」、没有设置开关/长度档位、无缓存 | 两端 | 不可控、重复位置重复计费 |
| I1 | 文档说的「选中一段文字即可让 AI 接着写，结果写入光标处，可撤销」**实际不存在** | — | 选区气泡菜单只有格式/批注/伏笔/标记 |
| I2 | 顶栏「重写 / 续写 / 润色」把**整章纯文本**丢进 AI 对话面板，依赖 `propose_chapter_edit` 工具弹**整章替换/追加**确认框 | `pages/project.rs` + `ai/chat.rs` `queue_rewrite` | 颗粒度是整章；要等对话模型+工具调用；不是内联体验 |
| I3 | `/api/ai/ghost` 没有流式 | `ghost.rs` | 长一点的续写只能等全文返回 |

---

## 2. 设计目标与原则

1. **不打断写作**：任何 AI 失败、超时、限流都不能弹错、不能阻塞输入（内联续写允许在操作条上给出轻量错误与「重试」）。
2. **草稿不落地**：AI 文字在采纳前是 Decoration，不是文档内容——不触发自动保存、不进 undo 栈、不参与字数统计。
3. **一次采纳 = 一步撤销**：采纳后 `Ctrl+Z` 必须完整还原（含选区改写）。
4. **位置正确**：一切内联 AI 都锚定在**光标 / 选区**，而不是文档末尾。
5. **上下文克制**：只发必要的局部上下文（光标前后 + 精简设定卡），隐私与延迟优先。
6. **同一套引擎**：Ghost 与内联续写复用同一草稿插件、同一清洗器、同一上下文构建器。

---

## 3. 体验设计

### 3.1 Ghost 预判（自动、零打扰）

**触发条件（全部满足才请求）**

- 编辑器聚焦、选区折叠（空选区）、非 IME 组合态；
- 文档自上次请求后**有输入**（`input` / `compositionend`），不再由 `focusin` / `selectionchange` 单独触发；
- 停笔 ≥ **1200ms**；
- 光标前有效文本 ≥ **8 字**；
- 当前光标位置没有处于「刚被用户拒绝」冷却期（同锚点 `Esc` 后 4s 内不再请求；同锚点连续拒绝 3 次则本次停笔周期不再请求，直到再次输入）；
- 设置里开启「AI 续写预判」（默认开）。

**取消条件（任一命中立即清占位并 abort 在途请求）**

- 任何文档变更（输入、粘贴、撤销…）、光标移动、选区变化、失焦、IME `compositionstart`、切章/卸载；
- `Esc` 显式忽略；窗口失焦；超过 30s 未采纳自动淡出。

**交互**

| 操作 | 行为 |
|---|---|
| `Tab` | 全部采纳：写入文档、光标移到末尾、单步可撤销 |
| `Alt+]` | 换一条（同锚点重新请求，`temperature` 略升，最多连续 3 次） |
| `Esc` | 忽略并进入同锚点冷却 |
| 继续打字 | 直接忽略（占位随文档变更消失，不拦截输入） |
| `Alt+→`（P2） | 逐词/逐短语采纳（按 `，、；` 切分） |

**显示**

- 光标处内联灰色文字（现有 `.nm-ghost-text`），不加任何浮层；
- 首次使用的前 3 次在占位下方显示一行极淡提示：`Tab 采纳 · Alt+] 换一条 · Esc 忽略`，写 `nm:web-rs:ghost-hint-seen=1` 后不再出现。

**长度档位**（设置 → 通用 → 写作辅助）

| 档位 | maxChars | 默认 |
|---|---|---|
| 短 | 8–15 | |
| 中 | 16–25 | ✔ |
| 长 | 26–40 | |

### 3.2 内联续写（主动发起）

**入口**

1. **光标处续写**：`Ctrl+Enter`（空选区、光标在正文任意位置）→ 从光标处续写；
2. **选区续写 / 改写**：选中文字 → 气泡菜单新增「AI 续写」「AI 改写 ▾（重写 / 润色 / 扩写 / 缩写）」；
3. **顶栏「重写」下拉**：有选区作用于选区，无选区作用于**当前段落**（不再默认整章）；菜单底部保留「整章重写…」走原有对话提案流程；
4. **命令面板**：`AI: 续写当前段落`。

**流程**

```
触发 → 光标处出现「生成中…」占位（带脉动光标）
     → SSE 流式：文字逐步出现在光标处（插入模式）或覆盖在选区上（改写模式，原文划线变淡 + 新文绿底）
     → 流结束进入「审阅」态，草稿下方/上方浮出操作条：
        [采纳 Tab/Enter]  [重试 Alt+R]  [继续延长 +]  [丢弃 Esc]
     → 采纳：单事务写入（插入或替换选区）→ 触发正常 onChange / 自动保存
     → 丢弃 / 继续输入 / Esc：清空草稿，文档零变化
```

**规则**

- **流式期间用户打字**：视为放弃本次生成（abort + 清草稿），不把半截内容混进正文；
- **审阅态**：文档仍可滚动；任何文档编辑、选区变化、失焦、切章都会丢弃草稿；只有操作条上的动作和快捷键生效；
- **改写模式**：原文用 `Decoration.inline` 标成删除线（`.nm-ai-old`），新文用 widget 显示（`.nm-ai-new`）；采纳 = 用新文替换原区间；**不接受部分采纳**（P2 再做逐段勾选）；
- **继续延长**：在已生成草稿末尾追加 `maxChars` 再请求一次（把草稿并入 `beforeText`），上限 2 次；
- **目标长度**：默认「一段」（120–220 字）；可在操作条/设置切「多段」（300–500 字）；
- **重试**：保留同一锚点与上下文，`temperature + 0.1`，清空当前草稿重来。

### 3.3 快捷键总表

| 快捷键 | 作用域 | 行为 |
|---|---|---|
| `Tab` | Ghost / 内联草稿 | 采纳（列表缩进等原语义在无草稿时不变） |
| `Esc` | Ghost / 内联草稿 / 流式 | 丢弃 |
| `Ctrl+Enter` | 编辑器空选区 | 从光标处发起内联续写 |
| `Alt+R` | 内联草稿 | 重试 |
| `Alt+]` | Ghost | 换一条 |
| `Ctrl+Shift+Z` | 采纳后 | 普通撤销（走编辑器 undo） |

### 3.4 视觉

- Ghost：`rgba(127,127,127,.55)`，`pointer-events:none; user-select:none`（沿用）。
- 流式生成中的新文：正文前景色 + 细下划线（`text-decoration: underline dotted`），末尾一个 1px 脉动竖线。
- 改写模式原文：`text-decoration: line-through; opacity:.45;` 新文：浅绿底 `rgba(34,197,94,.12)`。
- 操作条：沿用 `.nm-tour-card` 风格的小浮条（纸色 + 墨色描边），贴选区/草稿下方，放不下翻到上方。

---

## 4. 总体架构

```
┌──────────────────────────── apps/web-rs ────────────────────────────┐
│                                                                     │
│  pages/project.rs ── 顶栏 重写/续写/润色 ─┐                          │
│  selection_menu.rs ─ 选区「AI 续写/改写」─┤                          │
│  Ctrl+Enter 快捷键 ─────────────────────┤                          │
│                                          ▼                          │
│                 features/editor/inline_ai/                          │
│   ┌────────────────┬──────────────────┬───────────────────────┐    │
│   │ context.rs     │ ghost.rs         │ continuation.rs       │    │
│   │ 采集锚点/前后文 │ 防抖·取消·缓存·   │ 会话状态机·SSE 解析·   │    │
│   │ 设定卡/风格摘要 │ 静默降级          │ 操作条信号             │    │
│   └───────┬────────┴────────┬─────────┴──────────┬────────────┘    │
│           │                 │ POST /api/ai/ghost │ POST /api/ai/inline/continue (SSE)
│           ▼                 ▼                    ▼                  │
│  EditorHandle (Rust ⇄ JS)  ── js/editor.ts  nmInlineDraft 插件      │
│   setDraft / clearDraft / commitDraft / getAnchor / getSelection   │
└─────────────────────────────────────────────────────────────────────┘
                                   │
┌───────────────────── apps/server-rs/crates/ai-api ──────────────────┐
│  ghost.rs    → inline_ai/ghost.rs    （短、非流式、静默、LRU 缓存）   │
│  inline.rs   → inline_ai/stream.rs   （SSE、流式清洗、可中断）        │
│  inline_ai/context.rs                （项目上下文精简卡 + 60s 缓存）  │
│  inline_ai/sanitize.rs               （一次性清洗 + 流式增量清洗）    │
│  rate_limit.rs：GHOST 40/min · INLINE 15/min                        │
│  crates/ai：AiClient::stream_chat（已有，复用）                       │
└─────────────────────────────────────────────────────────────────────┘
```

### 4.1 前端模块划分

```
features/editor/
├── inline_ai/
│   ├── mod.rs          对外组件：InlineAiController（headless）+ InlineAiBar（浮条）
│   ├── context.rs      从编辑器与项目缓存采集 InlineContext（纯函数 + 单测）
│   ├── ghost.rs        替代现有 ghost_text.rs：触发规则/取消/冷却/缓存
│   ├── continuation.rs 内联续写会话状态机 + SSE 消费
│   └── prompt_sync.rs  把项目设定卡/风格摘要推给后端或本地拼装
├── ghost_text.rs       删除（由 inline_ai/ghost.rs 取代）
└── selection_menu.rs   新增「AI 续写」「AI 改写 ▾」按钮组
```

### 4.2 编辑器草稿插件（`js/editor.ts`）

把现有 `nmGhostText` 扩展升级为 **`nmInlineDraft`**（单一状态源）：

```ts
interface InlineDraft {
  id: string;                 // 请求代次，过期响应凭它丢弃
  kind: 'ghost' | 'insert' | 'replace';
  from: number;               // 锚点（ProseMirror pos）
  to: number;                 // replace 时的原区间；ghost/insert 时等于 from
  text: string;               // 当前草稿文本（流式时不断增长）
  status: 'streaming' | 'ready';
}

const DRAFT_META = 'nmInlineDraft';
// meta 传值：InlineDraft | null（null = 清除）
```

**Decoration 渲染**

| kind | Decoration |
|---|---|
| `ghost` | `Decoration.widget(from, span.nm-ghost-text, {side:1, ignoreSelection:true})` |
| `insert` | 同上 + `.nm-ai-draft`（下划线 + 脉动光标） |
| `replace` | `Decoration.inline(from, to, {class:'nm-ai-old'})` + `Decoration.widget(to, span.nm-ai-new)` |

**提交语义（`commitDraft(id)`）**

- `ghost` / `insert`：`tr.insertText(text, from, from)` → `TextSelection.create(doc, from + text.length)` → 清 meta；
- `replace`：`tr.insertText(text, from, to)` → 光标到 `from + text.length` → 清 meta；
- 同一事务里 `setMeta` 清草稿，**整个操作是单步 undo**；事务正常触发 `onUpdate` → 现有自动保存。

**状态 apply 规则**

- `meta` 存在 → 替换当前草稿；`meta === null` → 清空；
- 没有 meta 的事务：`tr.docChanged` → 清空（打字即消失）；`tr.selectionSet` → 对 `ghost` 清空，对 `insert/replace` 仅当光标离开锚点/选区时才清空（由 Rust 侧会话控制，插件本身只按 `from/to` 校验）。

**JS 桥接接口（`EditorHandle` 新增，旧方法保留为薄包装）**

```ts
setInlineDraft(draft: { id, kind, from, to, text, status }): void
updateInlineDraft(id: string, text: string, status?: string): boolean  // 流式增量
commitInlineDraft(id: string): boolean       // 采纳
clearInlineDraft(id?: string): void          // 丢弃
getInlineDraft(): InlineDraft | null
getAnchor(): { from: number; to: number; empty: boolean; text: string } // 光标/选区位置
getContext(radius?: number): { before: string; after: string; paragraph: string }
```

> `getContext` 直接由 ProseMirror 文档按 `from/to` 截取（而不是整篇 `getText()` 再截尾），
> 解决光标在中间时上下文取错的问题（G1）。

### 4.3 后端模块划分

```
crates/ai-api/src/
├── inline_ai/
│   ├── mod.rs          router：/api/ai/ghost、/api/ai/inline/continue
│   ├── ghost.rs        短预判（由现有 ghost.rs 迁移）
│   ├── stream.rs       SSE 续写/改写端点
│   ├── context.rs      项目上下文精简卡（复用 context.rs 的读取函数，独立预算）
│   ├── sanitize.rs     sanitize_ghost + StreamingSanitizer
│   └── cache.rs        64 条 LRU，TTL 5min（仅 ghost）
└── rate_limit.rs       新增 INLINE_RATE_LIMITER（15/min）
```

---

## 5. API 契约

### 5.1 `POST /api/ai/ghost`（v2，向后兼容）

请求（camelCase，现有字段全保留）：

```json
{
  "beforeText": "……最后 800 字",
  "afterText": "光标后 200 字（可选）",
  "storyNote": "精简设定卡 ≤ 800 字（可选）",
  "styleProfile": "文风摘要 ≤ 200 字（可选）",
  "projectName": "边城",
  "chapterTitle": "第一章 夜雨",
  "projectId": "uuid（可选，给了则服务端自建设定卡，storyNote 优先）",
  "chapterId": "uuid（可选）",
  "maxChars": 18,
  "avoid": ["上一条被换掉的建议（可选，换一条时传）"]
}
```

校验：`beforeText ≤ 2000`、`afterText ≤ 2000`、`storyNote ≤ 4000`、`styleProfile ≤ 500`、`maxChars ∈ 8..=40`。

响应：

```json
{ "success": true, "data": { "ghost": "他抬手推开了门。", "cached": false } }
```

行为：

- `temperature 0.75`、`max_tokens 128`（不再 1024）；
- 8s 超时；任何失败/未配置 → **200 + `ghost: ""`**（保持静默降级）；
- 429 仍返回 429 + `Retry-After`（前端静默退避）；
- 缓存键：`sha256(beforeText 末 400 字 | afterText 前 120 字 | storyNote 哈希 | maxChars)`，命中直接返回；`avoid` 非空时不走缓存。

### 5.2 `POST /api/ai/inline/continue`（SSE）

请求：

```json
{
  "mode": "continue",            // continue | rewrite | polish | expand | condense
  "beforeText": "……",
  "afterText": "……",
  "selectionText": "仅 rewrite/polish/expand/condense 必填",
  "instruction": "可选，用户自定义要求",
  "maxChars": 180,               // continue/expand 的目标上限（40..=600）
  "storyNote": "……",
  "styleProfile": "……",
  "projectName": "边城",
  "chapterTitle": "第一章 夜雨",
  "projectId": "uuid",
  "chapterId": "uuid"
}
```

响应 `text/event-stream`（与 `/api/ai/chat-stream` 同帧风格）：

```
data: {"delta":"他推开门，"}

data: {"delta":"雨声扑面而来。"}

data: {"done":true,"text":"他推开门，雨声扑面而来。","finishReason":"stop"}

data: {"error":true,"message":"上游超时","code":"TIMEOUT"}
```

- 首 token 超时 10s，总超时 60s；超时/上游错误发 `error` 帧后结束；
- 客户端断开（`AbortController.abort()`）→ axum 流被 drop → 取消上游请求；
- 限流：`INLINE_RATE_LIMITER` 15 次/分（与 ghost 独立）；超限返回 429 JSON + `Retry-After`，前端操作条显示「太频繁，稍后再试」；
- 未配置 AI：返回 503 JSON `{code:"AI_NOT_CONFIGURED"}`，前端 toast 并引导去设置；
- 服务端在达到 `maxChars` 或首个句末标点（continue 模式）时主动停止上游并补 `done`。

### 5.3 与现有 `/api/ai/chat-stream` 的关系

- 对话面板的「工具 + 章节提案」流程保持不变（整章重写、讨论、拆书）；
- 顶栏「整章重写…」仍走对话提案；顶栏默认的「重写 / 续写 / 润色」改为调用 `/api/ai/inline/continue`（选区优先，其次当前段落）。

---

## 6. 上下文与 Prompt

### 6.1 上下文预算（服务端组装，前端只传原文与 id）

| 片段 | Ghost | 内联续写 |
|---|---|---|
| `beforeText` | 光标前 800 字（优先整段 + 上一段尾） | 光标前 1200 字 |
| `afterText` | 光标后 200 字 | 光标后 400 字 |
| 设定卡 `storyNote` | 600 字：当前场景出场角色（姓名/身份/一句话关系）+ 地点 + 最近 3 条未回收伏笔标题 | 1200 字，另加当前章大纲条目 |
| 风格摘要 `styleProfile` | 200 字：人称、时态、平均句长、对话占比、常用标点 | 同左 |
| 书名 / 章名 | ✔ | ✔ |

设定卡构建：复用 `context.rs` 的查询函数，但用独立预算与 60s 进程内缓存（按 `projectId + chapterId`），避免每 2 秒打一次库。前端若已传 `storyNote` 则以其为准（兼容旧版与手动传入）。

### 6.2 Ghost System Prompt（在现有基础上收敛）

```
你是小说写作的内联续写助手。作者停笔时，你要给出紧接着的一小段文字，像输入法候选一样短。
硬性要求：
1. 只输出续写文字本身；不要解释、引号、Markdown、「续写：」等引导词。
2. 不超过 {limit} 个汉字，宁可更短；遇到句号、问号、叹号、换行即停。
3. 必须能直接接在【光标前文本】末尾，读起来是一句话的自然延续；不得重复其最后一句。
4. 若给了【光标后文本】，续写要能自然衔接到它，不要与它重复或矛盾。
5. 人物、称呼、设定以【设定卡】为准；情节走向以【光标前文本】为准，不要倒回旧情节。
6. 保持【风格摘要】中的人称、时态与句式习惯。
7. 没有把握就输出空字符串。
```

用户消息分段与现有 `build_ghost_messages` 保持一致（新增【风格摘要】【避免与以下建议重复】两段，按需出现）。

### 6.3 内联续写 Prompt

| mode | 指令要点 |
|---|---|
| `continue` | 顺着光标前文本续写，长度约 `maxChars` 字，不重复光标后文本；允许在段末另起一段 |
| `rewrite` | 保持原意与事实不变，优化表达，长度与原选区相近（±15%）；直接输出改写结果 |
| `polish` | 只做用词、节奏、标点层面的润色，不改情节与信息量 |
| `expand` | 在保持原意基础上扩写细节（动作/感官/心理），不超过 `maxChars` |
| `condense` | 压缩冗余，保留关键信息与语气，不少于原长度 50% |

共用约束：只输出正文、不加解释/标题/引号、遵守设定卡与风格摘要、不得引入设定卡与前后文没有的新人物姓名。

### 6.4 输出清洗

- **一次性**（ghost）：沿用 `sanitize_ghost`（首行、去引导词/包裹引号/Markdown/前置标点、截断到 limit、句末截断），新增去前导空白；
- **流式**（inline）：`StreamingSanitizer` 维护状态：
  1. 开头缓冲至出现第一个非空白字符，剥掉引导词/引号/`**`（与一次性规则同口径）；
  2. 逐块吐出前检查累计字数 ≤ `maxChars`，超出即截断并通知上游停止；
  3. `continue` 模式遇到首个句末标点后停止；
  4. 结束时与 `sanitize_ghost` 结果做一致性兜底（保证「流式结果 == 一次性清洗结果」有单测）。

---

## 7. 前端状态机

### 7.1 Ghost（`inline_ai/ghost.rs`）

```
Idle ──input/compositionend──▶ Debouncing(1200ms) ──超时且满足条件──▶ Requesting
  ▲                                   │ 任意输入/移动/失焦/IME          │
  │                                   ▼                                  ▼
  └────────────────────────────── Idle ◀──abort── 失败/空 ── 200 有内容 ──▶ Showing
                                                                           │ Tab
                                                                           ▼
                                                                       Accepted → Idle
```

- 每次请求携带 `generation` 与 `anchor`（ProseMirror pos）；响应回来时 `generation` 不符或锚点已变 → 丢弃；
- 发起请求时保留 `AbortHandle`（`services/stream.rs` 的 `SseHandle` 同款 fetch abort）；任何取消条件触发即 `abort()`；
- 同锚点结果缓存（LRU 4 条，TTL 60s）：用户移开光标又移回来时直接显示，不再计费；
- 冷却：`Esc` 后同锚点 4s 不发；同锚点连续 3 次忽略 → 直到文档再次变化前不发。

### 7.2 内联续写（`inline_ai/continuation.rs`）

```
Idle ──触发──▶ Streaming(草稿 kind=insert|replace) ──done──▶ Review
  ▲                    │ error/timeout/abort                    │
  │                    ▼                                        ├─ Tab/Enter → Commit → Idle
  └────────────────────┘                                        ├─ Esc/编辑/选区变 → Reject → Idle
                                                                ├─ Alt+R → Streaming（重试）
                                                                └─ 继续延长 → Streaming（append）
```

- 同一时间只允许一个内联会话；新触发先取消旧会话；
- 会话保存 `id / kind / from / to / mode / text / retries`；
- 流式每帧 `updateInlineDraft(id, text, 'streaming')`；`done` 帧用服务端终稿覆盖并置 `ready`；
- 操作条 `InlineAiBar` 作为 Portal 浮层，位置由 `getInlineDraft()` 的锚点矩形计算（复用 `selection_menu.rs` 的定位函数）。

---

## 8. 边界条件与降级

| 场景 | 行为 |
|---|---|
| 未配置 AI / 无 key | Ghost：静默无提示；内联续写：操作条显示「未配置 AI，去设置」 |
| 网络失败 / 超时 | Ghost：静默；内联续写：操作条显示「生成失败 · 重试」 |
| 429 限流 | Ghost：静默退避 10s；内联续写：操作条提示「太频繁，稍后再试」 |
| IME 组合态 | 不触发、不显示；`compositionstart` 立即取消并清草稿 |
| 切章 / 切项目 / 编辑器卸载 | 取消在途请求、清草稿（`on_cleanup`） |
| 文档在审阅态被修改（如协作/粘贴） | 校验 `from/to` 与草稿 `id`，不匹配直接丢弃 |
| 光标处位于列表/引用/代码块内 | Ghost 可用（按纯文本续写）；内联 `rewrite` 保留原区块样式 |
| 文档为空 / 上下文不足 8 字 | 不请求 ghost；内联续写允许（用大纲/设定卡兜底） |
| 模型返回空 | Ghost 静默；内联续写操作条显示「没有生成内容 · 重试」 |
| 选区跨多个区块 | 改写模式仅支持单段落选区；跨块时降级为走对话提案并提示 |

---

## 9. 限流、成本与性能

- **Ghost**：客户端最短请求间隔 = 停笔 1200ms + 同锚点冷却；服务端 40 次/分不变；单次 `max_tokens 128`（原 1024），成本约降 80%；
- **内联续写**：独立 15 次/分；总 token 上限按 `maxChars × 3` 估算；
- **缓存**：服务端 ghost LRU 64（TTL 5min）+ 前端同锚点 LRU 4（TTL 60s）；
- **取消**：输入即 abort，避免白烧额度（修 G3）；
- **上下文**：项目设定卡 60s 缓存，避免高频查 SQLite；
- **延迟目标**：ghost 端到端 p95 ≤ 1.5s（触发 1.2s + 请求 ≤ 2s，超时 8s）；内联续写首字 ≤ 2.5s。

---

## 10. 设置项与持久化

| localStorage 键 | 值 | 默认 |
|---|---|---|
| `nm:web-rs:ghost-enabled` | `1` / `0` | `1` |
| `nm:web-rs:ghost-length` | `short` / `medium` / `long` | `medium` |
| `nm:web-rs:ghost-hint-seen` | `1` | 未设 |
| `nm:web-rs:inline-length` | `paragraph` / `multi` | `paragraph` |

设置页「通用」新增「写作辅助」分组：开关、长度档位、内联续写长度、快捷键说明。命令面板新增：`切换 Ghost 预判`、`AI: 续写当前段落`、`AI: 改写选区`。

---

## 11. 分阶段实施

### P0 · 修齐 Ghost（小改动、先见效）

1. `js/editor.ts`：`nmGhostText` 升级为 `nmInlineDraft`（支持 `from` 锚点 + `insert`/`replace`），`insertGhostText` 兼容为「锚点=文档末尾」；新增 `setInlineDraft / updateInlineDraft / commitInlineDraft / clearInlineDraft / getInlineDraft / getAnchor / getContext`。
2. `inline_ai/ghost.rs`（取代 `ghost_text.rs`）：光标锚点、`getContext` 取前后文、传 `afterText` / `storyNote` / `projectId`、输入即 abort、取消 `focusin`/`selectionchange` 触发、冷却与同锚点缓存。
3. `ai-api/src/ghost.rs`：`maxChars 8..=40`、`max_tokens 128`、`temperature 0.75`、LRU 缓存、`avoid`、`styleProfile` 字段、服务端设定卡（`inline_ai/context.rs`）。
4. 设置开关/长度档位；`Ctrl+Enter` 暂不开放。

### P1 · 内联续写

1. 后端 `inline_ai/stream.rs`：`POST /api/ai/inline/continue` SSE、`StreamingSanitizer`、`INLINE_RATE_LIMITER`、上游取消。
2. 前端 `inline_ai/continuation.rs` + `InlineAiBar`；`SelectionMenu` 新增 AI 按钮；顶栏重写/续写/润色改走新端点（选区 → 当前段落 → 整章走对话）。
3. 改写 diff 装饰、重试、继续延长、错误提示。
4. 单测 + 端到端冒烟。

### P2 · 打磨

- Ghost 流式输出（首字更快）；逐词/逐短语采纳；多条候选切换；
- 设定卡实体感知（当前场景出场角色自动提取）、风格蒸馏摘要接入；
- 采纳率本地统计（仅本机 localStorage），用于调温度/长度默认值；
- 可选「快速模型」单独配置用于 ghost。

---

## 12. 测试与验收清单

**Rust 单测**
- `sanitize_ghost` 现有用例保持；新增 `StreamingSanitizer` 分块输入 == 一次性清洗结果（覆盖逐字、跨块标点、超限截断）；
- `build_ghost_messages` 新字段顺序与预算截断；`maxChars` 8..=40 边界；
- 缓存键稳定性与 `avoid` 绕过缓存；
- SSE 帧格式 `delta / done / error`；
- 限流独立桶（ghost 40、inline 15）。

**前端单测（纯函数）**
- `context.rs` 的窗口截取（光标在首/中/尾、超长段落、空文档）；
- Ghost 状态机：触发/取消/冷却/代次丢弃/缓存命中；
- Continuation 状态机：流式增量、重试、延长、提交/丢弃、过期响应丢弃。

**手工 / E2E 验收**
1. 光标在段落中间停笔 1.2s → 灰色建议出现在**光标处**，`Tab` 写入且 `Ctrl+Z` 一步还原；
2. 打字、移动光标、切章、IME 组合均立刻清掉建议；连续打字只产生 0 次无效请求（Network 面板验证 abort）；
3. 有 `afterText` 时建议不与下文重复；设定卡中人物名/关系不串；
4. `Ctrl+Enter` 在光标处流式续写，期间打字自动放弃；`Esc` 丢弃后文档零变化；
5. 选区改写：原文划线 + 新文绿底，采纳后单步撤销可还原原文；
6. 未配置 AI / 断网 / 429 三种降级下写作不被打断；
7. 限流计数：Ghost 40/min、内联 15/min 各自独立。
