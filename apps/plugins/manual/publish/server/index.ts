// ============================================================
// 发布中心 —— Server 面
//
// 定位：把本地章节整理成「可直接粘贴到平台作者后台」的发布包，并记录发布进度。
// 明确边界：**不保存平台账号/Cookie，不代登录，不自动提交**；平台写操作仍由作者完成。
//
// 路由：/api/plugins/publish（宿主强制前缀 + 本地用户上下文 + X-Project-Id 校验）
// 存储：项目级 KV（pluginId = novel.publish）
//   · config   —— 发布默认项（默认平台、笔名覆盖、作者后台地址覆盖）
//   · records  —— 发布记录（哪几章、发到哪个平台、时间、平台章节号、备注）
// ============================================================

import { Hono } from 'hono';
import { randomUUID } from 'node:crypto';
import type { ServerPluginContext } from '@novel/core';
import { schema, eq, and, isNull, asc, getDb, getProjectDb } from '@novel/db';

export const name = 'novel.publish';
export const inject = ['routes', 'db'];

const NS = 'novel.publish';
const KEY_CONFIG = 'config';
const KEY_RECORDS = 'records';
const MAX_RECORDS = 500;

interface PlatformDef {
  id: string;
  label: string;
  consoleUrl: string;
  /** 章节包格式说明（给作者看，不影响生成逻辑） */
  notes: string;
  /** 平台是否要求分卷 */
  requiresVolume: boolean;
}

const PLATFORMS: PlatformDef[] = [
  {
    id: 'qidian',
    label: '阅文 · 起点',
    consoleUrl: 'https://write.qq.com/',
    notes: '章节名独占一行，正文纯文本；分卷需在作者后台单独创建。',
    requiresVolume: true,
  },
  {
    id: 'fanqie',
    label: '番茄小说',
    consoleUrl: 'https://fanqienovel.com/main/writer/',
    notes: '章节名独占一行，正文纯文本；分类与标签在作品信息里填写。',
    requiresVolume: false,
  },
  {
    id: 'qimao',
    label: '七猫',
    consoleUrl: 'https://www.qimao.com/author/',
    notes: '章节名独占一行，正文纯文本；分卷与定时发布在作者后台设置。',
    requiresVolume: false,
  },
  {
    id: 'generic',
    label: '通用平台',
    consoleUrl: '',
    notes: '通用章节包：书名 + 章节名 + 正文，可粘贴到任意作者后台。',
    requiresVolume: false,
  },
];

interface PublishConfig {
  defaultPlatform?: string;
  penNameOverride?: string;
  /** 平台 id → 作者后台地址覆盖（团队/个人常用入口不同） */
  consoleUrls?: Record<string, string>;
}

interface PublishRecordChapter {
  id: string;
  order: number;
  title: string;
  platformChapterId?: string;
}

interface PublishRecord {
  id: string;
  at: number;
  platform: string;
  platformBookId?: string;
  chapters: PublishRecordChapter[];
  note?: string;
}

interface ChapterRow {
  id: string;
  projectId: string;
  title: string;
  content: string | null;
  order: number;
  wordCount: number | null;
  status: string | null;
  label: string | null;
}

interface ProjectRow {
  id: string;
  name: string;
  description: string | null;
  penName: string | null;
  genre: string | null;
  currentWordCount: number;
  targetWordCount: number | null;
}

const ANNOTATION_BLOCK_RE = /<div\b[^>]*(?:data-annotation-block|nm-annotation-block)[^>]*>[\s\S]*?<\/div>/gi;
const HTML_BREAK_RE = /<\/(?:p|div|h[1-6]|li|blockquote|tr|section|article)>/gi;
const HTML_LI_RE = /<li[^>]*>/gi;
const HTML_BR_RE = /<br\s*\/?>/gi;
const HTML_TAG_RE = /<[^>]*>/g;

function decodeEntities(value: string): string {
  return value
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&#0?39;/g, "'")
    .replace(/&nbsp;/g, ' ')
    .replace(/&#x([0-9a-fA-F]+);/g, (_m, hex: string) => String.fromCodePoint(parseInt(hex, 16)))
    .replace(/&#(\d+);/g, (_m, dec: string) => String.fromCodePoint(parseInt(dec, 10)))
    .replace(/&amp;/g, '&');
}

/** HTML 正文 → 平台可粘贴的纯文本（去掉批注块、保留段落换行） */
export function htmlToPlainText(html: string | null | undefined): string {
  if (!html) return '';
  const withoutBlocks = html.replace(ANNOTATION_BLOCK_RE, '');
  const text = withoutBlocks
    .replace(HTML_BR_RE, '\n')
    .replace(HTML_LI_RE, '- ')
    .replace(HTML_BREAK_RE, '\n')
    .replace(HTML_TAG_RE, '');
  return decodeEntities(text)
    .replace(/\r\n/g, '\n')
    .replace(/[ \t]+\n/g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

function platformOf(id: unknown): PlatformDef {
  return PLATFORMS.find((p) => p.id === id) ?? PLATFORMS[PLATFORMS.length - 1]!;
}

async function loadProject(projectId: string): Promise<ProjectRow | null> {
  const db = getDb();
  if (!db) return null;
  const row = db
    .select()
    .from(schema.projects)
    .where(eq(schema.projects.id, projectId))
    .get() as ProjectRow | undefined;
  return row ?? null;
}

async function loadChapters(projectId: string): Promise<ChapterRow[]> {
  try {
    const db = await getProjectDb(projectId);
    return db
      .select()
      .from(schema.chapters)
      .where(and(eq(schema.chapters.projectId, projectId), isNull(schema.chapters.deletedAt)))
      .orderBy(asc(schema.chapters.order))
      .all() as ChapterRow[];
  } catch (e) {
    console.warn('[publish] 读取项目库失败（按无章节处理）:', e);
    return [];
  }
}

function getConfig(ctx: ServerPluginContext, projectId: string): PublishConfig {
  return ctx.db.kv.get<PublishConfig>(NS, KEY_CONFIG, { projectId }) ?? {};
}

function getRecords(ctx: ServerPluginContext, projectId: string): PublishRecord[] {
  const rows = ctx.db.kv.get<PublishRecord[]>(NS, KEY_RECORDS, { projectId });
  return Array.isArray(rows) ? rows : [];
}

interface PreviewChapter {
  id: string;
  order: number;
  title: string;
  label: string | null;
  status: string;
  wordCount: number;
  text: string;
  charCount: number;
}

interface PreviewIssue {
  level: 'error' | 'warn';
  code: string;
  message: string;
  chapterId?: string;
}

function buildPreview(project: ProjectRow | null, chapters: ChapterRow[]) {
  const items: PreviewChapter[] = chapters.map((ch) => {
    const text = htmlToPlainText(ch.content ?? '');
    return {
      id: ch.id,
      order: ch.order,
      title: ch.title || `第 ${ch.order} 章`,
      label: ch.label ?? null,
      status: ch.status ?? 'draft',
      wordCount: ch.wordCount ?? text.length,
      text,
      charCount: text.length,
    };
  });

  const issues: PreviewIssue[] = [];
  if (items.length === 0) {
    issues.push({ level: 'error', code: 'NO_CHAPTERS', message: '项目还没有章节，无法生成发布包。' });
  }
  const seenTitles = new Map<string, number>();
  const volumes = new Set<string>();
  let totalChars = 0;
  for (const ch of items) {
    totalChars += ch.charCount;
    if (ch.charCount === 0) {
      issues.push({
        level: 'error',
        code: 'EMPTY_CHAPTER',
        message: `第 ${ch.order} 章「${ch.title}」没有正文。`,
        chapterId: ch.id,
      });
    } else if (ch.charCount < 500) {
      issues.push({
        level: 'warn',
        code: 'SHORT_CHAPTER',
        message: `第 ${ch.order} 章「${ch.title}」仅 ${ch.charCount} 字，发布前建议确认。`,
        chapterId: ch.id,
      });
    }
    if (ch.status === 'archived') {
      issues.push({
        level: 'warn',
        code: 'ARCHIVED_CHAPTER',
        message: `第 ${ch.order} 章「${ch.title}」处于归档状态，默认不会进入发布包。`,
        chapterId: ch.id,
      });
    } else if (ch.status !== 'final') {
      issues.push({
        level: 'warn',
        code: 'NOT_FINAL',
        message: `第 ${ch.order} 章「${ch.title}」尚未定稿（当前 ${ch.status}）。`,
        chapterId: ch.id,
      });
    }
    const duplicated = seenTitles.get(ch.title);
    if (duplicated !== undefined) {
      issues.push({
        level: 'warn',
        code: 'DUPLICATE_TITLE',
        message: `第 ${duplicated} 章与第 ${ch.order} 章标题相同：「${ch.title}」。`,
        chapterId: ch.id,
      });
    } else {
      seenTitles.set(ch.title, ch.order);
    }
    if (ch.label) volumes.add(ch.label);
  }

  if (!project) {
    issues.push({ level: 'error', code: 'PROJECT_NOT_FOUND', message: '读不到项目信息，请确认项目仍然存在。' });
  } else {
    if (!project.penName) {
      issues.push({ level: 'warn', code: 'MISSING_PEN_NAME', message: '项目还没有笔名，发布包里会留空。' });
    }
    if (!project.description) {
      issues.push({ level: 'warn', code: 'MISSING_DESCRIPTION', message: '项目还没有简介，平台通常要求填写。' });
    }
    if (!project.genre) {
      issues.push({ level: 'warn', code: 'MISSING_GENRE', message: '项目还没有分类/流派，发布前需要补。' });
    }
  }
  if (items.some((c) => c.charCount > 0) && volumes.size === 0) {
    issues.push({ level: 'warn', code: 'NO_VOLUME', message: '所有章节都没有分卷标签；需要分卷的平台请先在章节里补 label。' });
  }

  return {
    project: project
      ? {
          id: project.id,
          name: project.name,
          penName: project.penName,
          description: project.description,
          genre: project.genre,
          currentWordCount: project.currentWordCount,
          targetWordCount: project.targetWordCount,
        }
      : null,
    chapters: items,
    issues,
    stats: {
      chapterCount: items.length,
      totalChars,
      volumes: [...volumes],
      errorCount: issues.filter((i) => i.level === 'error').length,
      warnCount: issues.filter((i) => i.level === 'warn').length,
    },
  };
}

function renderBookInfo(
  project: ProjectRow | null,
  platform: PlatformDef,
  chapters: PreviewChapter[],
  config: PublishConfig,
): string {
  const penName = config.penNameOverride || project?.penName || '（未填写）';
  const volumes = [...new Set(chapters.map((c) => c.label).filter(Boolean))] as string[];
  const lines = [
    `# 发布信息 · ${project?.name ?? '未命名作品'}`,
    '',
    `- 平台：${platform.label}`,
    `- 书名：${project?.name ?? '（未填写）'}`,
    `- 笔名：${penName}`,
    `- 分类 / 流派：${project?.genre || '（未填写）'}`,
    `- 目标字数：${project?.targetWordCount ?? '（未设置）'}`,
    `- 当前字数：${project?.currentWordCount ?? 0}`,
    `- 连载状态：连载中`,
    `- 章节数：${chapters.length}`,
    '',
    '## 简介',
    project?.description?.trim() || '（未填写）',
    '',
    '## 标签（按平台要求填 3–8 个）',
    '- ',
    '',
    '## 分卷',
    ...(volumes.length > 0 ? volumes.map((v) => `- ${v}`) : ['- （未设置分卷）']),
    '',
    '## 平台提示',
    platform.notes,
  ];
  return lines.join('\n');
}

function renderChecklist(project: ProjectRow | null, platform: PlatformDef, chapters: PreviewChapter[]): string {
  const total = chapters.reduce((n, c) => n + c.charCount, 0);
  return [
    `# 发布清单 · ${project?.name ?? '未命名作品'} → ${platform.label}`,
    '',
    `- [ ] 在作者后台创建作品，填写书名、笔名、简介、分类`,
    `- [ ] 上传封面`,
    ...(platform.requiresVolume ? ['- [ ] 按分卷创建卷名（顺序见发布信息）'] : []),
    `- [ ] 逐章创建并粘贴正文（共 ${chapters.length} 章 / ${total} 字）`,
    `- [ ] 检查章节名与正文首尾是否完整`,
    `- [ ] 设置定时发布或立即发布`,
    `- [ ] 回到「发布中心」标记已发布章节，记录平台章节号`,
  ].join('\n');
}

function renderFullText(platform: PlatformDef, chapters: PreviewChapter[]): string {
  const blocks = chapters.map((ch) => `${ch.title}\n\n${ch.text}`);
  const head = platform.id === 'generic' ? '' : '';
  return [head, ...blocks].filter(Boolean).join('\n\n\n');
}

export function apply(ctx: ServerPluginContext): void {
  const router = new Hono();

  const projectIdOf = (c: { req: { header: (name: string) => string | undefined } }): string | null =>
    c.req.header('x-project-id')?.trim() || null;

  const fail = (c: any, status: 400 | 404 | 500, code: string, message: string) =>
    c.json({ error: { code, message } }, status);

  router.get('/platforms', (c) => {
    const projectId = projectIdOf(c);
    const config = projectId ? getConfig(ctx, projectId) : {};
    return c.json({
      platforms: PLATFORMS.map((p) => ({
        ...p,
        consoleUrl: config.consoleUrls?.[p.id] || p.consoleUrl,
      })),
      config,
    });
  });

  router.get('/preview', async (c) => {
    const projectId = projectIdOf(c);
    if (!projectId) return fail(c, 400, 'PROJECT_REQUIRED', '缺少 X-Project-Id 请求头');
    const [project, chapters] = await Promise.all([loadProject(projectId), loadChapters(projectId)]);
    return c.json({ data: buildPreview(project, chapters) });
  });

  router.post('/package', async (c) => {
    const projectId = projectIdOf(c);
    if (!projectId) return fail(c, 400, 'PROJECT_REQUIRED', '缺少 X-Project-Id 请求头');
    type PackageBody = { platform?: string; chapterIds?: string[]; includeArchived?: boolean };
    const body = (await c.req.json<PackageBody>().catch(() => ({}))) as PackageBody;
    const [project, chapters] = await Promise.all([loadProject(projectId), loadChapters(projectId)]);
    const preview = buildPreview(project, chapters);
    const wanted = new Set(body.chapterIds ?? []);
    const selected = preview.chapters.filter((ch) => {
      if (!body.includeArchived && ch.status === 'archived') return false;
      return wanted.size === 0 ? true : wanted.has(ch.id);
    });
    if (selected.length === 0) {
      return fail(c, 400, 'NO_CHAPTER_SELECTED', '没有可发布的章节（已排除归档章节）');
    }
    const platform = platformOf(body.platform);
    const config = getConfig(ctx, projectId);
    return c.json({
      data: {
        platform: { id: platform.id, label: platform.label, consoleUrl: config.consoleUrls?.[platform.id] || platform.consoleUrl, notes: platform.notes },
        bookInfo: renderBookInfo(project, platform, selected, config),
        checklist: renderChecklist(project, platform, selected),
        chapters: selected.map((ch) => ({
          id: ch.id,
          order: ch.order,
          title: ch.title,
          label: ch.label,
          charCount: ch.charCount,
          text: ch.text,
        })),
        fullText: renderFullText(platform, selected),
        stats: { chapterCount: selected.length, totalChars: selected.reduce((n, ch) => n + ch.charCount, 0) },
      },
    });
  });

  router.get('/config', (c) => {
    const projectId = projectIdOf(c);
    if (!projectId) return fail(c, 400, 'PROJECT_REQUIRED', '缺少 X-Project-Id 请求头');
    return c.json({ data: getConfig(ctx, projectId) });
  });

  router.put('/config', async (c) => {
    const projectId = projectIdOf(c);
    if (!projectId) return fail(c, 400, 'PROJECT_REQUIRED', '缺少 X-Project-Id 请求头');
    const body = (await c.req.json<Partial<PublishConfig>>().catch(() => ({}))) as Partial<PublishConfig>;
    const next: PublishConfig = { ...getConfig(ctx, projectId) };
    if (typeof body.defaultPlatform === 'string') {
      next.defaultPlatform = body.defaultPlatform || undefined;
    }
    if (typeof body.penNameOverride === 'string') {
      next.penNameOverride = body.penNameOverride.trim() || undefined;
    }
    if (body.consoleUrls && typeof body.consoleUrls === 'object') {
      const merged: Record<string, string> = { ...(next.consoleUrls ?? {}) };
      for (const [key, value] of Object.entries(body.consoleUrls)) {
        const url = typeof value === 'string' ? value.trim() : '';
        if (url) merged[key] = url;
        else delete merged[key];
      }
      next.consoleUrls = merged;
    }
    await ctx.db.kv.set(NS, KEY_CONFIG, next, { projectId });
    return c.json({ data: next });
  });

  router.get('/records', (c) => {
    const projectId = projectIdOf(c);
    if (!projectId) return fail(c, 400, 'PROJECT_REQUIRED', '缺少 X-Project-Id 请求头');
    return c.json({ data: getRecords(ctx, projectId) });
  });

  router.post('/records', async (c) => {
    const projectId = projectIdOf(c);
    if (!projectId) return fail(c, 400, 'PROJECT_REQUIRED', '缺少 X-Project-Id 请求头');
    type RecordBody = {
      platform?: string;
      chapterIds?: string[];
      platformBookId?: string;
      note?: string;
      platformChapterIds?: Record<string, string>;
    };
    const body = (await c.req.json<RecordBody>().catch(() => ({}))) as RecordBody;
    const platform = platformOf(body.platform);
    const [, chapters] = await Promise.all([loadProject(projectId), loadChapters(projectId)]);
    const wanted = new Set(body.chapterIds ?? []);
    const picked = chapters
      .filter((ch) => wanted.has(ch.id))
      .map((ch) => ({
        id: ch.id,
        order: ch.order,
        title: ch.title || `第 ${ch.order} 章`,
        ...(body.platformChapterIds?.[ch.id] ? { platformChapterId: body.platformChapterIds[ch.id] } : {}),
      }));
    if (picked.length === 0) {
      return fail(c, 400, 'NO_CHAPTER_SELECTED', '请选择要标记为已发布的章节');
    }
    const record: PublishRecord = {
      id: randomUUID(),
      at: Date.now(),
      platform: platform.id,
      chapters: picked,
      ...(body.platformBookId?.trim() ? { platformBookId: body.platformBookId.trim() } : {}),
      ...(body.note?.trim() ? { note: body.note.trim() } : {}),
    };
    const records = [record, ...getRecords(ctx, projectId)].slice(0, MAX_RECORDS);
    await ctx.db.kv.set(NS, KEY_RECORDS, records, { projectId });
    return c.json({ data: record }, 201);
  });

  router.delete('/records/:id', async (c) => {
    const projectId = projectIdOf(c);
    if (!projectId) return fail(c, 400, 'PROJECT_REQUIRED', '缺少 X-Project-Id 请求头');
    const id = c.req.param('id');
    const records = getRecords(ctx, projectId);
    const next = records.filter((r) => r.id !== id);
    if (next.length === records.length) return fail(c, 404, 'RECORD_NOT_FOUND', '发布记录不存在');
    await ctx.db.kv.set(NS, KEY_RECORDS, next, { projectId });
    return c.json({ data: { ok: true, id } });
  });

  ctx.effect(() => ctx.routes.register('/api/plugins/publish', router), 'novel.publish: routes');
  ctx.logger.info('发布中心 Server 面已挂载');
}
