// ============================================================
// AI 对话面板（manual 模块 · 手写台右栏）
//
// ★ 归属与隔离：本面板是**手写台自己的组件** —— 由
//   `apps/plugins/manual/workbench/web/index.tsx` 以 key='ai-chat'、
//   modes:['manual'] 注册；不上移到 auto，也不反向引用 auto（AI 写作）模块。
//
//   迁移来源：`apps/plugins/auto/workbench/web/ai/AiChatPanel.tsx`（逐行同源，
//   仅本头注不同）。原注册在 auto 包里、且把 modes 放宽到 ['manual','auto']，
//   使得「手写台的右栏 UI 由 AI 写作模块提供」，同一个 key 在 ProjectLayout 的
//   `builtinPanels ∪ projectPanels` 合池里出现两个注册者（`byKey.set` 后写覆盖、
//   无告警 ⇒ 谁生效取决于 glob 挂载顺序）。本轮收回手写台所有：
//   auto 侧的同 key 注册已删除，其原文件仅留档（见该文件头注）。
//
// t3 ② 契约：消息列表（AI 消息带 agent 名 / 用户消息浅灰底块）
//   + 底部输入（占位「问点什么...」、Enter 发送 / Shift+Enter 换行）
//   + **真实**流式追加 + 滚动区自动到底。
//
// ★ 端点是 `/ai/chat-stream`（SSE，apps/server/src/modules/ai.ts:745），
//   不是 `/ai/chat` —— 后者返回完整 JSON（styleService.ts:182 在用），
//   不能满足「流式增量显示」。两者同源同 schema，只是响应形态不同。
//
// ★ 鉴权与 apiClient 同口径（apiClient.ts:264-277）：
//   Cookie（credentials:'include'）+ Authorization: Bearer + X-Project-Id。
//   这里手写 fetch 而非走 apiClient，只因为要拿 `res.body` 读流；
//   resolveApiUrl 复用同一个 base 推导（保住 /api 前缀）。
// ============================================================

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { BookMarked, RotateCcw, Sparkles, Trash2, Wrench } from 'lucide-react';
import { nanoid } from 'nanoid';
import { useNavigate } from 'react-router-dom';
import { PromptBar, SkillsBar, StreamingText, dispatchToastEvent } from '@novel-plugins/ui-kit';
import { ToolChip } from '@novel-plugins/ui-kit/primitives';
import { useChapterStore, useProjectStore, useReferenceStore } from '@novel-plugins/data-core/stores';
import {
  buildSkillContext,
  getSkillMeta,
  loadChatHistory,
  saveChatHistory,
  useSkillBarProps,
} from '@novel-plugins/data-core';
import { PATHS } from '@/routes/paths';
import {
  getCurrentProjectId,
  getToken,
  resolveApiUrl,
} from '@novel-plugins/data-core/api/apiClient';
import {
  REWRITE_EVENT,
  takePendingRewrite,
  type RewriteRequest,
} from '@/components/shell/rewriteRequest';
import { readSseStream } from './sse';
import {
  ChapterProposalDialog,
  readChapterProposal,
  type ChapterProposal,
} from './ChapterProposalDialog';

/** SSE `agent` 帧（服务端最小增量下发；缺省时用 DEFAULT_AGENT 兜底） */
export interface ChatAgentMeta {
  id: string;
  name: string;
  short?: string;
  color?: string;
  mode?: string;
}

/** 一次工具调用（`{tool_call}` + 配对的 `{tool_result}`） */
export interface ToolEvent {
  id: string;
  name: string;
  status: 'calling' | 'success' | 'error';
  result?: string;
  entity?: { type: string; action: string; name?: string };
}

export interface ChatMessage {
  id: string;
  role: 'user' | 'assistant';
  content: string;
  /** 思考过程（服务端 `{thinking}` 帧；与正文分开展示，不混进消息体） */
  thinking: string;
  /** 本轮调用过的工具（服务端 `{tool_call}` / `{tool_result}` 帧） */
  tools: ToolEvent[];
  agent: ChatAgentMeta;
  status: 'streaming' | 'done' | 'error';
  error?: string;
}

/**
 * 工具名 → 中文动词。
 *
 * ★ 只映射**已经接进来的**工具（读资料 + 章节提案）。未命中时 ToolChip 会退回
 *   显示原始工具名 —— 宁可显示 `create_faction` 这种生名，也不要编一个中文名。
 */
const TOOL_LABELS: Record<string, string> = {
  list_project_assets: '盘点项目资料',
  list_chapters: '查看章节列表',
  read_chapter: '读取章节正文',
  list_characters: '查看角色设定',
  list_locations: '查看地点设定',
  list_items: '查看物品设定',
  list_foreshadows: '查看伏笔',
  list_events: '查看剧情事件',
  list_outline: '查看大纲',
  list_reference_books: '查看参考书',
  read_reference_book: '读取参考书',
  list_notes: '查看笔记',
  propose_chapter_edit: '提交正文修改提案',
};

/**
 * 兜底身份：真源是 `apps/server/src/ai/agents/skill-targets.ts` 的 `chat`
 * 条目的 id/name/short/color（'我' / #5B7CFA）—— 这里只做镜像，不新造名字。
 * 有 SSE `agent` 帧时以后端为准。
 */
export const DEFAULT_AGENT: ChatAgentMeta = {
  id: 'chat',
  name: '对话智能体',
  short: '我',
  color: '#5B7CFA',
};

function readAgent(value: unknown): ChatAgentMeta | null {
  if (!value || typeof value !== 'object') return null;
  const o = value as Record<string, unknown>;
  if (typeof o.id !== 'string' || typeof o.name !== 'string') return null;
  return {
    id: o.id,
    name: o.name,
    short: typeof o.short === 'string' ? o.short : undefined,
    color: typeof o.color === 'string' ? o.color : undefined,
    mode: typeof o.mode === 'string' ? o.mode : undefined,
  };
}

/**
 * 把 localStorage 里读出的历史消息补齐成完整 `ChatMessage`。
 *
 * `saveChatHistory` 落盘时会**剔除 `thinking`**（思维链只在内存里看），
 * 旧版本还可能没有 `tools` / `agent` 字段；直接拿去渲染会读
 * `message.thinking.length` / `message.tools.length` 崩掉整块面板。
 * 这里统一补默认值，坏消息（缺 id / role 非法）直接丢弃。
 */
function normalizeHistoryMessage(raw: unknown): ChatMessage | null {
  if (!raw || typeof raw !== 'object') return null;
  const m = raw as Record<string, unknown>;
  if (m.role !== 'user' && m.role !== 'assistant') return null;
  if (typeof m.id !== 'string' || !m.id) return null;
  const tools = Array.isArray(m.tools)
    ? m.tools.filter(
        (t): t is ToolEvent =>
          !!t &&
          typeof t === 'object' &&
          typeof (t as ToolEvent).id === 'string' &&
          typeof (t as ToolEvent).name === 'string',
      )
    : [];
  const status: ChatMessage['status'] =
    m.status === 'streaming' ? 'done' : m.status === 'error' ? 'error' : 'done';
  return {
    id: m.id,
    role: m.role,
    content: typeof m.content === 'string' ? m.content : '',
    thinking: typeof m.thinking === 'string' ? m.thinking : '',
    tools,
    agent: readAgent(m.agent) ?? DEFAULT_AGENT,
    status,
    error: typeof m.error === 'string' ? m.error : undefined,
  };
}

/** 读取并按当前 `ChatMessage` 形状归一化历史（兼容旧版持久化数据） */
function loadNormalizedHistory(
  projectId: string | null | undefined,
  scope: string,
): ChatMessage[] {
  return loadChatHistory<ChatMessage>(projectId, scope)
    .map((m) => normalizeHistoryMessage(m))
    .filter((m): m is ChatMessage => m !== null);
}

/**
 * `{tool_call}` → `{id, name}`。
 *
 * 形状由 provider 决定（`provider-factory.ts` 的 delta，可能是
 * `{id,name,arguments}` 或 `{function:{name}}`），所以两种都认。
 * **不解析 arguments** —— 前端只用它显示「正在调用 X」，参数由服务端执行时解析。
 */
function readToolCall(value: unknown): { id: string; name: string } | null {
  if (!value || typeof value !== 'object') return null;
  const o = value as Record<string, unknown>;
  let name = '';
  if (typeof o.name === 'string' && o.name) name = o.name;
  else {
    const fn = o.function;
    if (fn && typeof fn === 'object') {
      const n = (fn as Record<string, unknown>).name;
      if (typeof n === 'string' && n) name = n;
    }
  }
  if (!name) return null;
  const id = typeof o.id === 'string' && o.id ? o.id : `tc-${name}-${Math.random().toString(36).slice(2, 8)}`;
  return { id, name };
}

/** `{tool_result}` → 执行结果（含可选的 entity，提案就藏在 entity 里） */
function readToolResult(value: unknown): {
  id: string;
  name: string;
  success: boolean;
  result: string;
  entity?: unknown;
} | null {
  if (!value || typeof value !== 'object') return null;
  const o = value as Record<string, unknown>;
  const name = typeof o.name === 'string' ? o.name : '';
  const id = typeof o.id === 'string' ? o.id : '';
  if (!name && !id) return null;
  return {
    id,
    name,
    success: o.success === true,
    result: typeof o.result === 'string' ? o.result : '',
    entity: o.entity,
  };
}

export function AiChatPanel() {
  const project = useProjectStore((s) => s.currentProject);
  const chapters = useChapterStore((s) => s.chapters);
  const currentChapterId = useChapterStore((s) => s.currentChapterId);

  /**
   * ★ 2026-11-05：对话记录**按「项目 + 章节」持久化**到 localStorage。
   *   原来只有 `useState([])` —— 刷新 / HMR 整页重载后记录全丢
   *   （用户实测反馈：「AI 对话刷新一下聊天记录就没有了」）。
   *   换章时也切到该章自己的对话，互不串台（见下方同步 effect）。
   */
  const chatScope = currentChapterId ?? 'project';
  const [messages, setMessages] = useState<ChatMessage[]>(
    () => loadNormalizedHistory(project?.id, chatScope),
  );
  const [input, setInput] = useState('');
  const [streaming, setStreaming] = useState(false);
  /**
   * 工具调用开关。
   *
   * ★ 默认**开**：手写台的 AI 对话此前完全没有工具能力，等于「看不见自己的书」——
   *   问「这个角色之前怎么出场的」它只能靠对话里提过的内容硬答。
   *   开了之后能查章节/角色/参考书/笔记，这是这个面板能不能用的分水岭。
   * ★ 工具集是**只读 + 提案**（服务端白名单 READ_TOOL_NAMES + propose_chapter_edit），
   *   不含任何直接写库的工具，所以默认开是安全的。
   */
  const [enableTools, setEnableTools] = useState(true);
  /**
   * 当前激活的技能（null = 普通对话）。
   *
   * ★ 技能与「工具」是叠加关系：技能给模型叠加专家 system prompt（如
   *   「去 AI 味」「对白打磨师」「落笔纪律」），工具让它能读章节并提交
   *   `propose_chapter_edit` 提案 —— 两者都开，AI 才能真正润色/改文；
   *   写入仍要作者在确认框里逐次确认（三道防线不变）。
   */
  const [activeSkillId, setActiveSkillId] = useState<string | null>(null);
  const navigate = useNavigate();
  const skillBarProps = useSkillBarProps(activeSkillId);
  /** 待确认的正文修改提案（非 null 时弹确认框） */
  const [proposal, setProposal] = useState<ChapterProposal | null>(null);
  /**
   * 扫榜拆书：列出扫榜收藏的参考书，选中后以该书文案发起一次拆书，
   * 流完成后把报告回存到同一本参考书（书架内可查看）。
   * 数据源与收藏入口都在「参考书 → 书源」，这里只负责发起与回存。
   */
  const [scanPickerOpen, setScanPickerOpen] = useState(false);
  const refBooks = useReferenceStore((s) => s.books);
  const loadRefBooks = useReferenceStore((s) => s.loadBooks);
  const scanBooks = useMemo(
    () => refBooks.filter((b) => b.source?.startsWith('扫榜')),
    [refBooks],
  );

  const scrollRef = useRef<HTMLDivElement>(null);
  const abortRef = useRef<AbortController | null>(null);
  const enableToolsRef = useRef(enableTools);
  const activeSkillIdRef = useRef<string | null>(activeSkillId);

  const currentChapter = useMemo(
    () => chapters.find((c) => c.id === currentChapterId) ?? null,
    [chapters, currentChapterId],
  );

  // 面板头部显示「最近一次回答用的智能体」，空会话时显示默认身份
  const activeAgent = useMemo(() => {
    for (let i = messages.length - 1; i >= 0; i -= 1) {
      const m = messages[i];
      if (m && m.role === 'assistant') return m.agent;
    }
    return DEFAULT_AGENT;
  }, [messages]);

  // 工具开关同步进 ref：`sendText` 的 deps 里不放它，避免每次切换都重建回调
  useEffect(() => { enableToolsRef.current = enableTools; }, [enableTools]);
  useEffect(() => { activeSkillIdRef.current = activeSkillId; }, [activeSkillId]);

  // 打开拆书选择器时确保参考书已加载（参考书面板没打开过时 store 可能是空的）
  useEffect(() => {
    if (!scanPickerOpen) return;
    const pid = project?.id;
    if (pid && useReferenceStore.getState().books.length === 0) void loadRefBooks(pid);
  }, [scanPickerOpen, project?.id, loadRefBooks]);

  // 换章 / 换项目 → 载入该会话自己的历史（每个章节一份对话，互不串台）
  useEffect(() => {
    setMessages(loadNormalizedHistory(project?.id, chatScope));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [project?.id, chatScope]);

  // 消息变化 → 落盘（streaming 中的消息由 saveChatHistory 自动剔除）。
  // ★ 防抖 500ms：流式回复时 messages 每个 chunk 都变，同步 JSON.stringify
  //   整个会话 + localStorage.setItem 会持续阻塞主线程（长对话尤其明显）。
  useEffect(() => {
    const timer = window.setTimeout(() => {
      saveChatHistory(project?.id, chatScope, messages);
    }, 500);
    return () => window.clearTimeout(timer);
  }, [project?.id, chatScope, messages]);

  // 流式追加 → 自动到底（内容每帧都在变，故依赖 messages 整体）
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    el.scrollTop = el.scrollHeight;
  }, [messages]);

  // 卸载时掐断在途请求，避免响应回来后 setState 落到已卸载组件
  useEffect(() => () => abortRef.current?.abort(), []);

  const patchLast = useCallback((patch: (m: ChatMessage) => ChatMessage) => {
    setMessages((prev) => {
      const last = prev[prev.length - 1];
      if (!last || last.role !== 'assistant') return prev;
      const next = prev.slice();
      next[next.length - 1] = patch(last);
      return next;
    });
  }, []);

  const applyEvent = useCallback(
    (data: Record<string, unknown>) => {
      // ★ 先取成局部 const 再进闭包：属性访问的类型收窄在回调里会失效
      const thinking = typeof data.thinking === 'string' ? data.thinking : '';
      const chunk = typeof data.chunk === 'string' ? data.chunk : '';
      const agent = readAgent(data.agent);
      const call = readToolCall(data.tool_call);
      const result = readToolResult(data.tool_result);

      if (thinking) patchLast((m) => ({ ...m, thinking: m.thinking + thinking }));
      if (chunk) patchLast((m) => ({ ...m, content: m.content + chunk }));

      // 工具调用：先以 calling 入列，等 tool_result 到了再改状态
      if (call) {
        patchLast((m) => (
          m.tools.some((t) => t.id === call.id)
            ? m
            : { ...m, tools: [...m.tools, { id: call.id, name: call.name, status: 'calling' }] }
        ));
      }
      if (result) {
        // ★ 显式标注返回类型 `ToolEvent`：`status` 是字面量联合，
        //   不标注时 TS 会把三元推成 `"error" | "success"` 宽类型而报错。
        patchLast((m) => ({
          ...m,
          tools: m.tools.map((t): ToolEvent => (
            t.id === result.id || t.name === result.name
              ? {
                ...t,
                status: result.success ? 'success' : 'error',
                result: result.result,
                entity: result.entity as ToolEvent['entity'],
              }
              : t
          )),
        }));
        // ★ 章节提案：**只弹确认框，不写库**。
        //   服务端 propose_chapter_edit 的 handler 里没有任何 updateChapter 调用，
        //   真正落库发生在这个对话框里作者点「确认」之后。
        const p = readChapterProposal(result);
        if (p) setProposal(p);
      }

      if (agent) patchLast((m) => ({ ...m, agent }));
      if (data.error === true || typeof data.error === 'string') {
        const detail =
          typeof data.message === 'string' && data.message ? data.message : '生成失败，请重试';
        patchLast((m) => ({ ...m, status: 'error', error: detail }));
      }
      if (data.done === true) patchLast((m) => ({ ...m, status: 'done' }));
    },
    [patchLast],
  );

  /** 拆书流完成后把报告写回参考书的「拆书报告」章节 */
  const saveBreakdownReport = useCallback(async (bookId: string, report: string) => {
    const ok = await useReferenceStore.getState().appendReportChapter(bookId, report);
    if (!ok) {
      dispatchToastEvent({ type: 'error', message: '拆书完成，但报告回存参考书失败' });
      return;
    }
    setMessages((prev) => [...prev, {
      id: nanoid(),
      role: 'assistant',
      content: '📎 拆书完成：报告已存入参考书。打开「参考书 → 书架」点击「查看拆书报告」即可阅读。',
      thinking: '',
      tools: [],
      agent: DEFAULT_AGENT,
      status: 'done',
    }]);
    dispatchToastEvent({ type: 'success', message: '拆书报告已回存参考书' });
  }, []);

  const sendText = useCallback(
    async (raw: string, opts?: { freshContext?: boolean; reportToBookId?: string }) => {
      const text = raw.trim();
      if (!text) return; // ★ 空输入不发送
      if (streaming) return; // 在途时 PromptBar 已禁用，这里再兜一道

      const userMsg: ChatMessage = {
        id: nanoid(),
        role: 'user',
        content: text,
        thinking: '',
        tools: [],
        agent: DEFAULT_AGENT,
        status: 'done',
      };
      const placeholder: ChatMessage = {
        id: nanoid(),
        role: 'assistant',
        content: '',
        thinking: '',
        tools: [],
        agent: DEFAULT_AGENT,
        status: 'streaming',
      };
      // ★ 拆书用 freshContext：不带历史对话 —— 旧对话里的闲聊/失败消息会把
      //   模型带偏（此前实测会把「拆书报告」写成模型的元回复）。
      const history = opts?.freshContext
        ? []
        : messages
          .filter((m) => m.status !== 'error' && m.content.trim().length > 0)
          .slice(-20)
          .map((m) => ({ role: m.role, content: m.content }));

      setMessages((prev) => [...prev, userMsg, placeholder]);
      setInput('');
      setStreaming(true);

      const controller = new AbortController();
      abortRef.current = controller;
      try {
        const projectId = getCurrentProjectId() ?? project?.id ?? null;
        // ★ 技能：skillId 让服务端叠加专家 system prompt；extraContext 按技能声明的
        //   contextKeys 注入实体资料（与自动写作 ChatPanel 同口径，收集器在 shared）。
        const skillId = activeSkillIdRef.current;
        const skillMeta = skillId ? getSkillMeta(skillId) : null;
        const extraContext =
          skillId && projectId && skillMeta && skillMeta.contextKeys.length > 0
            ? buildSkillContext(projectId, skillMeta.contextKeys).slice(0, 10000)
            : '';
        const token = getToken();
        const headers: Record<string, string> = { 'Content-Type': 'application/json' };
        if (token) headers.Authorization = `Bearer ${token}`;
        if (projectId) headers['X-Project-Id'] = projectId;

        const res = await fetch(resolveApiUrl('/ai/chat-stream'), {
          method: 'POST',
          headers,
          credentials: 'include',
          signal: controller.signal,
          body: JSON.stringify({
            // phase 命中 chatSchema 的 refine 白名单（'小说对话'），
            // 所以这一路请求永远合法；userMessage 仍是必填
            userMessage: text,
            phase: '小说对话',
            conversationHistory: history,
            ...(project?.name ? { projectName: project.name } : {}),
            ...(currentChapter?.title ? { currentChapter: currentChapter.title } : {}),
            ...(projectId ? { projectId } : {}),
            // ★ 工具调用：服务端要 `enableTools && projectId` 两个条件同时成立才走
            //   Branch B（runChatAgentWithTools）。只给 enableTools 不给 projectId
            //   会静默降级成普通对话 —— 表现为「AI 说它查不到资料」。
            ...(enableToolsRef.current && projectId ? { enableTools: true } : {}),
            ...(skillId ? { skillId } : {}),
            ...(extraContext ? { extraContext } : {}),
          }),
        });

        if (!res.ok) {
          // ★ 失败必须「可见且可解释」：鉴权 /ensureConfig / 限流这三类错误是
          //   HTTP 状态码 + JSON 体（不是 SSE 帧），其中文文案才是用户能照做的
          //   那句话（如「未配置 AI 提供商」「请求过于频繁」），只报 `HTTP 401`
          //   会让用户无从下手。故优先取 body 里的 message/error 文案。
          let detail = `HTTP ${res.status}${res.statusText ? ` ${res.statusText}` : ''}`;
          try {
            const body: unknown = await res.json();
            if (body && typeof body === 'object') {
              const o = body as { message?: unknown; error?: unknown };
              const msg =
                typeof o.message === 'string' && o.message
                  ? o.message
                  : typeof o.error === 'string' && o.error
                    ? o.error
                    : '';
              if (msg) detail = `${detail} · ${msg}`;
            }
          } catch {
            // 错误体不是 JSON（如网关 HTML 页）——保留状态码文案即可
          }
          throw new Error(detail);
        }
        if (!res.body) throw new Error('响应没有流式主体（res.body 为空）');

        let sawDone = false;
        let sawError = false;
        let assistantText = '';
        for await (const frame of readSseStream(res.body)) {
          if (frame.data.done === true) sawDone = true;
          if (frame.data.error === true || typeof frame.data.error === 'string') sawError = true;
          if (typeof frame.data.chunk === 'string') assistantText += frame.data.chunk;
          applyEvent(frame.data);
        }
        // 流干净结束但没收到 done:true（代理截断）时也要收敛状态，
        // 否则输入框会一直停在「停止」态、用户再也发不出消息
        if (!sawDone && !sawError) patchLast((m) => ({ ...m, status: 'done' }));
        // ★ 拆书报告回存：只在这条流正常结束时写，失败/中止都不写。
        //   80 字下限防止把模型的一句道歉/元回复当成报告存进书架。
        if (!sawError && opts?.reportToBookId && assistantText.trim().length > 80) {
          void saveBreakdownReport(opts.reportToBookId, assistantText);
        }
      } catch (err) {
        const aborted = err instanceof DOMException && err.name === 'AbortError';
        if (aborted) {
          // 用户点「停止」：保留已生成的部分，不算错误
          patchLast((m) => (m.status === 'streaming' ? { ...m, status: 'done' } : m));
        } else {
          const detail = err instanceof Error ? err.message : String(err);
          patchLast((m) => ({ ...m, status: 'error', error: detail }));
        }
      } finally {
        abortRef.current = null;
        setStreaming(false);
      }
    },
    [applyEvent, currentChapter, messages, patchLast, project, saveBreakdownReport, streaming],
  );

  /** 扫榜拆书：选中一本收藏的书 → 以官方文案发起拆书 → 报告回存该书 */
  const handleScanBreakdown = useCallback((bookId: string) => {
    if (streaming) return;
    const book = useReferenceStore.getState().books.find((b) => b.id === bookId);
    if (!book) return;
    const intro = book.chapters[0]?.content || '';
    setScanPickerOpen(false);
    void sendText([
      `请对《${book.title}》（作者：${book.author || '未知'}）进行拆书分析。以下是该书的官方文案：`,
      '',
      intro,
      '',
      '请分节输出：1) 题材定位与核心卖点；2) 核心冲突与钩子设计；3) 从文案推断的人物配置；4) 开篇策略；5) 可借鉴的写作手法。',
    ].join('\n'), { freshContext: true, reportToBookId: book.id });
  }, [sendText, streaming]);

  /**
   * ★ 顶栏「重写」→ 本面板：**真正发出一次请求**（不只是回填输入框）。
   *
   * 两处时序问题都在这里处理：
   *   1. 本面板是 `React.lazy` —— 首次打开前模块都没加载，监听器不存在。
   *      kernel 侧把请求写进待处理缓冲，下面 effect 在**挂载时补消费**一次。
   *   2. 提示词必须**带上具体章节**：顶栏给的原文是「重写当前章节」，
   *      对模型而言"当前"没有指向；这里从 store 补出「第 N 章「标题」」，
   *      并要求它先读该章再给提案（避免凭空编造原文）。
   */
  const sendTextRef = useRef(sendText);
  useEffect(() => {
    sendTextRef.current = sendText;
  }, [sendText]);

  const handleRewrite = useCallback(
    (req: RewriteRequest) => {
      if (streaming) {
        dispatchToastEvent({ type: 'info', message: 'AI 正在回复，等这条结束后再试「重写」' });
        return;
      }
      const target = req.chapterId ? chapters.find((c) => c.id === req.chapterId) : undefined;
      const label = target
        ? `第 ${target.order} 章「${target.title}」`
        : req.chapterTitle
          ? `「${req.chapterTitle}」`
          : '当前章节';
      void sendTextRef.current(
        `${req.prompt}：${label}。请先读取这一章的正文，再给出修改提案。`,
      );
    },
    [chapters, streaming],
  );

  useEffect(() => {
    // 挂载补偿：面板打开前点过的「重写」请求在这里补上
    const pending = takePendingRewrite();
    if (pending) handleRewrite(pending);

    const onRewrite = (event: Event) => {
      // 事件路径也清空缓冲，否则重新挂载时会重复触发同一条请求
      takePendingRewrite();
      const req = (event as CustomEvent<RewriteRequest>).detail;
      if (req) handleRewrite(req);
    };
    window.addEventListener(REWRITE_EVENT, onRewrite);
    return () => window.removeEventListener(REWRITE_EVENT, onRewrite);
  }, [handleRewrite]);

  const handleSubmit = useCallback(() => {
    void sendText(input);
  }, [input, sendText]);

  const handleStop = useCallback(() => {
    abortRef.current?.abort();
  }, []);

  const handleClear = useCallback(() => {
    abortRef.current?.abort();
    setMessages([]);
  }, []);

  const lastUserText = useMemo(() => {
    for (let i = messages.length - 1; i >= 0; i -= 1) {
      const m = messages[i];
      if (m && m.role === 'user') return m.content;
    }
    return '';
  }, [messages]);

  const handleRetry = useCallback(() => {
    if (lastUserText) void sendText(lastUserText);
  }, [lastUserText, sendText]);

  return (
    <div className="h-full flex flex-col font-[Inter,sans-serif]" aria-label="AI 对话面板">
      {/* 面板标题条 —— 与左栏「章节」条同规格
          ★ t6 尺寸对齐参考图：33px（与 dock 组头等高），参考图实测右栏标题条占应用区
          y31..63（原 `h-9` = 36px 偏高 3px）；且参考图右栏 y63 无分隔线（`#fdfdfd`），
          故不画 `border-b` —— 全应用只有中心栏组头在 y63 有一条 `#dcdcdc` 细线。 */}
      <div className="flex h-[33px] shrink-0 items-center justify-between px-3">
        <span className="flex items-center gap-1.5 text-xs font-semibold text-tone">
          <Sparkles size={12} aria-hidden="true" className="text-tone-3" />
          AI 对话
        </span>
        <span className="flex items-center gap-1.5">
          {/* 工具开关：关掉后 AI 只能凭对话历史作答（看不见书里的章节/设定） */}
          <button
            type="button"
            onClick={() => setEnableTools((v) => !v)}
            title={
              enableTools
                ? '工具已开：AI 可查章节、角色、参考书、笔记，并能提交正文修改提案（需你确认）'
                : '工具已关：AI 只能凭对话内容作答，看不到书里的资料'
            }
            aria-label={enableTools ? '关闭工具调用' : '开启工具调用'}
            aria-pressed={enableTools}
            className="flex items-center gap-1 rounded-chip px-1 py-0.5 text-xs transition-colors"
            style={{
              color: enableTools ? 'hsl(var(--primary))' : 'hsl(var(--muted-foreground))',
              background: enableTools ? 'hsl(var(--primary) / 0.1)' : 'transparent',
            }}
          >
            <Wrench size={11} aria-hidden="true" />
            {enableTools ? '工具' : '工具关'}
          </button>
          <span
            className="text-xs text-tone-3"
            title={`当前智能体：${activeAgent.name}（${activeAgent.id}）`}
          >
            {activeAgent.name}
          </span>
          {messages.length > 0 && (
            <button
              type="button"
              onClick={handleClear}
              title="清空对话"
              aria-label="清空对话"
              className="rounded-chip p-0.5 text-tone-3 transition-colors hover:text-tone"
            >
              <Trash2 size={12} aria-hidden="true" />
            </button>
          )}
        </span>
      </div>

      {/* 消息列表：面板内部滚动（flex-1 + min-h-0），不撑破 100vh */}
      {/* ★ t6 F-5：容器只有一个 `aria-label="对话消息"`，任何「按 aria-label 数消息」的
          探针恒得 1。这里给**每条消息**补上 `data-message-role` 与逐条 `aria-label`，
          使「用户/助手」消息可被计数与区分（`role="log"` + `aria-live` 保留给流式播报）。 */}
      <div
        ref={scrollRef}
        role="log"
        aria-live="polite"
        aria-label="对话消息"
        className="flex-1 min-h-0 overflow-y-auto mc-scrollbar px-3 py-3 space-y-3"
      >
        {messages.length === 0 ? (
          <p className="pt-6 text-center text-xs leading-[1.7] text-tone-3">
            问点什么，开始与 AI 讨论这一章。
          </p>
        ) : (
          messages.map((m) =>
            m.role === 'user' ? (
              <UserBubble key={m.id} text={m.content} />
            ) : (
              <AssistantBlock
                key={m.id}
                message={m}
                canRetry={!streaming && lastUserText.length > 0}
                onRetry={handleRetry}
              />
            ),
          )
        )}
      </div>

      {/* 输入区 */}
      <div
        className="shrink-0 border-t px-2.5 pb-2.5 pt-2"
        style={{ borderColor: 'hsl(var(--paper-line))' }}
      >
        {/* 技能选择器（润色 / 改文 / 审阅等）：激活后本轮对话叠加专家提示词与实体上下文 */}
        <SkillsBar
          skills={skillBarProps.skills}
          activeSkill={skillBarProps.activeSkill}
          activeSkillId={skillBarProps.activeSkillId}
          loading={skillBarProps.loading}
          onExpand={skillBarProps.onExpand}
          onActivate={(id) => setActiveSkillId(id)}
          onCancel={() => setActiveSkillId(null)}
          disabled={streaming}
          onOpenSettings={() => navigate(PATHS.settings)}
        />
        <PromptBar
          value={input}
          onChange={setInput}
          onSubmit={handleSubmit}
          placeholder="问点什么..."
          streaming={streaming}
          onStop={handleStop}
          disabled={false}
          toolbar={
            <div className="relative">
              <button
                type="button"
                onClick={() => setScanPickerOpen((open) => !open)}
                disabled={!project || streaming}
                aria-pressed={scanPickerOpen}
                aria-label={scanPickerOpen ? '关闭扫榜拆书' : '扫榜拆书：选择收藏的书'}
                title="扫榜拆书：从扫榜收藏的书里选一本，AI 就地拆书，报告自动存入参考书"
                className="flex items-center gap-1 rounded-chip px-1 py-0.5 text-xs transition-colors disabled:pointer-events-none disabled:opacity-40"
                style={{
                  color: scanPickerOpen ? 'hsl(var(--primary))' : 'hsl(var(--muted-foreground))',
                  background: scanPickerOpen ? 'hsl(var(--primary) / 0.1)' : 'transparent',
                }}
              >
                <BookMarked size={11} aria-hidden="true" />
                拆书
              </button>
              {scanPickerOpen && (
                <div className="absolute bottom-full left-0 z-20 mb-1.5 max-h-60 w-64 overflow-y-auto rounded-window border border-paper-line bg-paper p-1.5 shadow-card">
                  <div className="px-2 py-1 text-xs text-tone-3">
                    扫榜收藏的书（在「参考书 → 书源」中收藏）
                  </div>
                  {scanBooks.length === 0 ? (
                    <div className="px-2 py-3 text-xs text-tone-3">
                      还没有收藏的书，去「参考书 → 书源」收藏一本
                    </div>
                  ) : (
                    scanBooks.map((b) => (
                      <button
                        key={b.id}
                        type="button"
                        onClick={() => handleScanBreakdown(b.id)}
                        disabled={streaming}
                        title={b.source ?? undefined}
                        className="flex w-full items-center gap-2 rounded-chip px-2 py-1.5 text-left text-xs text-tone transition-colors hover:bg-paper-hover-2 disabled:opacity-50"
                      >
                        <span className="min-w-0 flex-1 truncate">{b.title}</span>
                        <span className="shrink-0 text-xs text-tone-3">{b.author}</span>
                      </button>
                    ))
                  )}
                </div>
              )}
            </div>
          }
          hint={
            <span className="flex items-center justify-between">
              <span>Enter 发送 · Shift+Enter 换行</span>
              <span className="mc-num">{streaming ? '生成中…' : ''}</span>
            </span>
          }
        />
      </div>

      {/* 正文修改提案确认框：AI 只能提议，写入必须作者点确认 */}
      <ChapterProposalDialog
        proposal={proposal}
        baseContent={proposal ? (chapters.find((c) => c.id === proposal.chapterId)?.content ?? '') : ''}
        onClose={() => setProposal(null)}
        onApplied={(r) => {
          dispatchToastEvent({
            type: 'success',
            message: `已写入「${r.title}」（${r.wordCount} 字）`,
          });
        }}
      />
    </div>
  );
}

/** 用户消息：浅灰底块右对齐（与 AI 的裸文左对齐形成对比） */
function UserBubble({ text }: { text: string }) {
  return (
    <div className="flex justify-end" data-message-role="user" aria-label="用户消息">
      <div
        className="max-w-[86%] whitespace-pre-wrap rounded-window px-2.5 py-1.5 text-xs leading-[1.6] text-tone"
        style={{ background: 'hsl(var(--paper-hover-2))' }}
      >
        {text}
      </div>
    </div>
  );
}

/** AI 消息：agent 名 + 正文（流式挂光标）+ 工具调用 + 错误态 */
function AssistantBlock({
  message,
  canRetry,
  onRetry,
}: {
  message: ChatMessage;
  canRetry: boolean;
  onRetry: () => void;
}) {
  const agent = message.agent ?? DEFAULT_AGENT;
  const thinking = message.thinking ?? '';
  const content = message.content ?? '';
  const tools = message.tools ?? [];
  return (
    <div className="space-y-1" data-message-role="assistant" aria-label="助手消息">
      <div className="flex items-center gap-1.5">
        <span
          aria-hidden="true"
          className="flex size-4 shrink-0 items-center justify-center rounded-full text-xs font-medium text-paper"
          style={{ background: agent.color ?? 'hsl(var(--tone-3))' }}
        >
          {agent.short ?? '·'}
        </span>
        <span className="text-xs font-medium text-tone-2">{agent.name}</span>
        <span className="mc-num text-xs text-tone-3" title="智能体 id">
          {agent.id}
        </span>
      </div>

      {thinking.length > 0 &&
        (content.length > 0 ? (
          <div className="mc-num text-xs text-tone-3">
            已思考 {thinking.length} 字
          </div>
        ) : (
          <div className="whitespace-pre-wrap text-xs leading-[1.6] text-tone-3">
            {thinking}
          </div>
        ))}

      {content.length > 0 ? (
        <StreamingText
          streaming={message.status === 'streaming'}
          className="whitespace-pre-wrap text-xs leading-[1.65] text-tone"
        >
          {content}
        </StreamingText>
      ) : message.status === 'streaming' ? (
        <StreamingText streaming className="text-xs text-tone-3">
          正在思考…
        </StreamingText>
      ) : null}

      {/* 工具调用：一行一条，成功/失败/进行中有颜色区分；失败自动展开详情 */}
      {tools.length > 0 && (
        <div className="space-y-0.5 pt-0.5">
          {tools.map((t) => (
            <ToolChip key={t.id} event={t} label={TOOL_LABELS[t.name] ?? t.name} />
          ))}
        </div>
      )}

      {message.status === 'error' && (
        <div role="alert" className="space-y-1">
          <div className="text-xs leading-[1.6] text-sig-stop">
            发送失败：{message.error ?? '未知错误'}
          </div>
          <button
            type="button"
            onClick={onRetry}
            disabled={!canRetry}
            className="inline-flex items-center gap-1 rounded-chip px-1.5 py-0.5 text-xs text-tone-2 transition-colors hover:text-tone disabled:opacity-50"
          >
            <RotateCcw size={11} aria-hidden="true" />
            重试
          </button>
        </div>
      )}
    </div>
  );
}

export default AiChatPanel;
