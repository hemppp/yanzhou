// 发布中心 —— Web 面带鉴权 API 句柄（由 apply() 注入 ctx.api）
import type { WebApiFetch } from '@novel/core/web';

let apiFetch: WebApiFetch = (path, init) => fetch(path, init);

export function setApiFetch(fn: WebApiFetch): void {
  apiFetch = fn;
}

export interface PlatformInfo {
  id: string;
  label: string;
  consoleUrl: string;
  notes: string;
  requiresVolume: boolean;
}

export interface PreviewChapter {
  id: string;
  order: number;
  title: string;
  label: string | null;
  status: string;
  wordCount: number;
  text: string;
  charCount: number;
}

export interface PreviewIssue {
  level: 'error' | 'warn';
  code: string;
  message: string;
  chapterId?: string;
}

export interface PreviewData {
  project: {
    id: string;
    name: string;
    penName: string | null;
    description: string | null;
    genre: string | null;
    currentWordCount: number;
    targetWordCount: number | null;
  } | null;
  chapters: PreviewChapter[];
  issues: PreviewIssue[];
  stats: {
    chapterCount: number;
    totalChars: number;
    volumes: string[];
    errorCount: number;
    warnCount: number;
  };
}

export interface PackageData {
  platform: { id: string; label: string; consoleUrl: string; notes: string };
  bookInfo: string;
  checklist: string;
  chapters: Array<{
    id: string;
    order: number;
    title: string;
    label: string | null;
    charCount: number;
    text: string;
  }>;
  fullText: string;
  stats: { chapterCount: number; totalChars: number };
}

export interface PublishConfig {
  defaultPlatform?: string;
  penNameOverride?: string;
  consoleUrls?: Record<string, string>;
}

export interface PublishRecord {
  id: string;
  at: number;
  platform: string;
  platformBookId?: string;
  note?: string;
  chapters: Array<{ id: string; order: number; title: string; platformChapterId?: string }>;
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await apiFetch(path, {
    ...init,
    headers: {
      'Content-Type': 'application/json',
      ...(init?.headers ?? {}),
    },
  });
  const json = (await res.json().catch(() => null)) as
    | { data?: T; error?: { code?: string; message?: string } }
    | null;
  if (!res.ok) {
    throw new Error(json?.error?.message || `请求失败（${res.status}）`);
  }
  return (json?.data ?? json) as T;
}

export function fetchPlatforms(): Promise<{ platforms: PlatformInfo[]; config: PublishConfig }> {
  return request('/api/plugins/publish/platforms');
}

export function fetchPreview(): Promise<PreviewData> {
  return request('/api/plugins/publish/preview');
}

export function buildPackage(input: {
  platform: string;
  chapterIds: string[];
  includeArchived?: boolean;
}): Promise<PackageData> {
  return request('/api/plugins/publish/package', {
    method: 'POST',
    body: JSON.stringify(input),
  });
}

export function fetchConfig(): Promise<PublishConfig> {
  return request('/api/plugins/publish/config');
}

export function saveConfig(patch: Partial<PublishConfig>): Promise<PublishConfig> {
  return request('/api/plugins/publish/config', {
    method: 'PUT',
    body: JSON.stringify(patch),
  });
}

export function fetchRecords(): Promise<PublishRecord[]> {
  return request('/api/plugins/publish/records');
}

export function createRecord(input: {
  platform: string;
  chapterIds: string[];
  platformBookId?: string;
  note?: string;
  platformChapterIds?: Record<string, string>;
}): Promise<PublishRecord> {
  return request('/api/plugins/publish/records', {
    method: 'POST',
    body: JSON.stringify(input),
  });
}

export function deleteRecord(id: string): Promise<{ ok: boolean; id: string }> {
  return request(`/api/plugins/publish/records/${encodeURIComponent(id)}`, { method: 'DELETE' });
}
