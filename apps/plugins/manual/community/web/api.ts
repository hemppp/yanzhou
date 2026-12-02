// 拼字社区 —— Web 面带鉴权 API 句柄（由 apply() 注入 ctx.api）
import type { WebApiFetch } from '@novel/core/web';

let apiFetch: WebApiFetch = (path, init) => fetch(path, init);

export function setApiFetch(fn: WebApiFetch): void {
  apiFetch = fn;
}

export function pluginFetch(path: string, init?: RequestInit): Promise<Response> {
  return apiFetch(path, init);
}

export interface MemberInfo {
  id: string;
  nickname: string;
  words: number;
  isHost: boolean;
  updatedAt: number;
}

export interface RoomInfo {
  code: string;
  name: string;
  hostName: string;
  createdAt: number;
  targetWords: number;
  durationMin: number;
  members: MemberInfo[];
}

export interface NetworkInfo {
  port: number;
  binding: string;
  lanAccessible: boolean;
  addresses: string[];
  joinUrls: string[];
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await apiFetch(path, {
    ...init,
    headers: { 'Content-Type': 'application/json', ...(init?.headers ?? {}) },
  });
  const json = (await res.json().catch(() => null)) as
    | { data?: T; error?: { code?: string; message?: string } }
    | null;
  if (!res.ok) throw new Error(json?.error?.message || `请求失败（${res.status}）`);
  return (json?.data ?? json) as T;
}

export function fetchNetwork(): Promise<NetworkInfo> {
  return request('/api/plugins/community/network');
}

export function createRoom(input: {
  nickname: string;
  roomName?: string;
  targetWords?: number;
  durationMin?: number;
}): Promise<{ room: RoomInfo; memberId: string }> {
  return request('/api/plugins/community/rooms', {
    method: 'POST',
    body: JSON.stringify(input),
  });
}

export function joinRoom(code: string, nickname: string): Promise<{ room: RoomInfo; memberId: string }> {
  return request(`/api/plugins/community/rooms/${encodeURIComponent(code)}/join`, {
    method: 'POST',
    body: JSON.stringify({ nickname }),
  });
}

export function getRoom(code: string, memberId?: string): Promise<RoomInfo> {
  const suffix = memberId ? `?memberId=${encodeURIComponent(memberId)}` : '';
  return request(`/api/plugins/community/rooms/${encodeURIComponent(code)}${suffix}`);
}

export function reportProgress(code: string, memberId: string, words: number): Promise<{ ok: boolean; words: number }> {
  return request(`/api/plugins/community/rooms/${encodeURIComponent(code)}/progress`, {
    method: 'POST',
    body: JSON.stringify({ memberId, words }),
  });
}

export function pingRoom(code: string, memberId: string): Promise<{ ok: boolean }> {
  return request(`/api/plugins/community/rooms/${encodeURIComponent(code)}/ping`, {
    method: 'POST',
    body: JSON.stringify({ memberId }),
  });
}

export function leaveRoom(code: string, memberId: string): Promise<{ ok: boolean }> {
  return request(`/api/plugins/community/rooms/${encodeURIComponent(code)}/leave`, {
    method: 'POST',
    body: JSON.stringify({ memberId }),
  });
}

export function closeRoom(code: string, memberId: string): Promise<{ ok: boolean }> {
  return request(`/api/plugins/community/rooms/${encodeURIComponent(code)}`, {
    method: 'DELETE',
    body: JSON.stringify({ memberId }),
  });
}
