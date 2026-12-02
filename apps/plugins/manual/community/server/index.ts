// ============================================================
// 拼字社区 —— Server 面（局域网拼字房）
//
// 定位：同一台机器上的 server 开房，其他人用房间码加入；只同步昵称、目标字数与进度，
//       **不同步正文**。不做账号、不做公网托管，房间只在内存里（进程重启即清空）。
//
// 路由：/api/plugins/community（宿主统一本地用户上下文）
// 实时：SSE 广播房间快照（全仓无 WebSocket；与 autowrite 的流式实现同构）
// ============================================================

import { Hono } from 'hono';
import { randomUUID } from 'node:crypto';
import os from 'node:os';
import type { ServerPluginContext } from '@novel/core';

export const name = 'novel.community';
export const inject = ['routes'];

const MAX_MEMBERS = 20;
const MEMBER_IDLE_MS = 5 * 60 * 1000;
const ROOM_MAX_AGE_MS = 6 * 60 * 60 * 1000;
const MAX_WORDS = 10_000_000;
const CODE_ALPHABET = 'ABCDEFGHJKLMNPQRSTUVWXYZ23456789';

interface Member {
  id: string;
  nickname: string;
  words: number;
  joinedAt: number;
  lastSeen: number;
  lastProgressAt: number;
  isHost: boolean;
}

interface Room {
  code: string;
  name: string;
  hostName: string;
  createdAt: number;
  targetWords: number;
  durationMin: number;
  members: Map<string, Member>;
}

interface PublicMember {
  id: string;
  nickname: string;
  words: number;
  isHost: boolean;
  updatedAt: number;
}

interface PublicRoom {
  code: string;
  name: string;
  hostName: string;
  createdAt: number;
  targetWords: number;
  durationMin: number;
  members: PublicMember[];
}

type RoomListener = (room: PublicRoom) => void;

interface Subscriber {
  send: RoomListener;
  /** 服务端主动关闭这条 SSE（房间关闭/过期时调用） */
  close: () => void;
}

const rooms = new Map<string, Room>();
const subscribers = new Map<string, Set<Subscriber>>();

function publicRoom(room: Room): PublicRoom {
  const members = [...room.members.values()]
    .sort((a, b) => Number(b.isHost) - Number(a.isHost) || b.words - a.words || a.nickname.localeCompare(b.nickname))
    .map((m) => ({
      id: m.id,
      nickname: m.nickname,
      words: m.words,
      isHost: m.isHost,
      updatedAt: m.lastSeen,
    }));
  return {
    code: room.code,
    name: room.name,
    hostName: room.hostName,
    createdAt: room.createdAt,
    targetWords: room.targetWords,
    durationMin: room.durationMin,
    members,
  };
}

function broadcast(code: string): void {
  const room = rooms.get(code);
  if (!room) return;
  const snapshot = publicRoom(room);
  for (const subscriber of subscribers.get(code) ?? []) {
    try {
      subscriber.send(snapshot);
    } catch {
      // 单个订阅者失败不影响其他人
    }
  }
}

/** 房间关闭/过期：先通知并关闭所有 SSE 连接，避免心跳定时器泄漏 */
function closeRoomSubscribers(code: string): void {
  const set = subscribers.get(code);
  if (!set) return;
  for (const subscriber of set) {
    try {
      subscriber.close();
    } catch {
      // 已关闭
    }
  }
  subscribers.delete(code);
}

function randomCode(): string {
  let code = '';
  do {
    code = Array.from({ length: 6 }, () => CODE_ALPHABET[Math.floor(Math.random() * CODE_ALPHABET.length)]).join('');
  } while (rooms.has(code));
  return code;
}

function normalizeNickname(raw: unknown): string | null {
  const value = typeof raw === 'string' ? raw.trim() : '';
  if (value.length < 1 || value.length > 24) return null;
  return value;
}

function clampInt(raw: unknown, min: number, max: number, fallback: number): number {
  const n = typeof raw === 'number' ? raw : Number(raw);
  if (!Number.isFinite(n)) return fallback;
  return Math.min(max, Math.max(min, Math.floor(n)));
}

function lanAddresses(): string[] {
  const out: string[] = [];
  for (const list of Object.values(os.networkInterfaces())) {
    for (const net of list ?? []) {
      if (net.family === 'IPv4' && !net.internal) out.push(net.address);
    }
  }
  return out;
}

function touch(room: Room, memberId: string): Member | undefined {
  const member = room.members.get(memberId);
  if (member) member.lastSeen = Date.now();
  return member;
}

export function apply(ctx: ServerPluginContext): void {
  const router = new Hono();

  const fail = (c: any, status: 400 | 403 | 404 | 409 | 429, code: string, message: string) =>
    c.json({ error: { code, message } }, status);

  const roomOf = (c: any): Room | null => rooms.get(String(c.req.param('code') ?? '').toUpperCase()) ?? null;

  router.get('/network', (c) => {
    const port = process.env.PORT !== undefined ? Number(process.env.PORT) : 3774;
    const binding = process.env.HOST === '0.0.0.0' ? '0.0.0.0' : '127.0.0.1';
    const addresses = lanAddresses();
    return c.json({
      data: {
        port,
        binding,
        lanAccessible: binding === '0.0.0.0',
        addresses,
        joinUrls: addresses.map((ip) => `http://${ip}:${port}/community`),
      },
    });
  });

  router.post('/rooms', async (c) => {
    const body = (await c.req
      .json<{ nickname?: string; roomName?: string; targetWords?: number; durationMin?: number }>()
      .catch(() => ({}))) as { nickname?: string; roomName?: string; targetWords?: number; durationMin?: number };
    const nickname = normalizeNickname(body.nickname);
    if (!nickname) return fail(c, 400, 'NICKNAME_INVALID', '昵称需为 1–24 个字符');
    const code = randomCode();
    const host: Member = {
      id: randomUUID(),
      nickname,
      words: 0,
      joinedAt: Date.now(),
      lastSeen: Date.now(),
      lastProgressAt: 0,
      isHost: true,
    };
    const room: Room = {
      code,
      name: (typeof body.roomName === 'string' ? body.roomName.trim() : '').slice(0, 40) || `${nickname} 的拼字房`,
      hostName: nickname,
      createdAt: Date.now(),
      targetWords: clampInt(body.targetWords, 0, MAX_WORDS, 0),
      durationMin: clampInt(body.durationMin, 0, 720, 60),
      members: new Map([[host.id, host]]),
    };
    rooms.set(code, room);
    return c.json({ data: { room: publicRoom(room), memberId: host.id } }, 201);
  });

  router.post('/rooms/:code/join', async (c) => {
    const room = roomOf(c);
    if (!room) return fail(c, 404, 'ROOM_NOT_FOUND', '房间不存在或已关闭');
    if (room.members.size >= MAX_MEMBERS) return fail(c, 429, 'ROOM_FULL', '房间人数已满');
    const body = (await c.req.json<{ nickname?: string }>().catch(() => ({}))) as { nickname?: string };
    const nickname = normalizeNickname(body.nickname);
    if (!nickname) return fail(c, 400, 'NICKNAME_INVALID', '昵称需为 1–24 个字符');
    const member: Member = {
      id: randomUUID(),
      nickname,
      words: 0,
      joinedAt: Date.now(),
      lastSeen: Date.now(),
      lastProgressAt: 0,
      isHost: false,
    };
    room.members.set(member.id, member);
    broadcast(room.code);
    return c.json({ data: { room: publicRoom(room), memberId: member.id } });
  });

  router.get('/rooms/:code', (c) => {
    const room = roomOf(c);
    if (!room) return fail(c, 404, 'ROOM_NOT_FOUND', '房间不存在或已关闭');
    const memberId = c.req.query('memberId');
    if (memberId) touch(room, memberId);
    return c.json({ data: publicRoom(room) });
  });

  router.post('/rooms/:code/progress', async (c) => {
    const room = roomOf(c);
    if (!room) return fail(c, 404, 'ROOM_NOT_FOUND', '房间不存在或已关闭');
    const body = (await c.req
      .json<{ memberId?: string; words?: number }>()
      .catch(() => ({}))) as { memberId?: string; words?: number };
    const member = body.memberId ? room.members.get(body.memberId) : undefined;
    if (!member) return fail(c, 403, 'MEMBER_INVALID', '成员不存在，请重新加入房间');
    const now = Date.now();
    // 轻量节流：同一成员 700ms 内的重复上报直接忽略（防止客户端抖动刷屏）
    if (now - member.lastProgressAt < 700) {
      return c.json({ data: { ok: true, words: member.words } });
    }
    member.lastProgressAt = now;
    member.words = clampInt(body.words, 0, MAX_WORDS, member.words);
    member.lastSeen = now;
    broadcast(room.code);
    return c.json({ data: { ok: true, words: member.words } });
  });

  router.post('/rooms/:code/ping', async (c) => {
    const room = roomOf(c);
    if (!room) return fail(c, 404, 'ROOM_NOT_FOUND', '房间不存在或已关闭');
    const body = (await c.req.json<{ memberId?: string }>().catch(() => ({}))) as { memberId?: string };
    const member = body.memberId ? touch(room, body.memberId) : undefined;
    if (!member) return fail(c, 403, 'MEMBER_INVALID', '成员不存在，请重新加入房间');
    return c.json({ data: { ok: true } });
  });

  router.post('/rooms/:code/leave', async (c) => {
    const room = roomOf(c);
    if (!room) return fail(c, 404, 'ROOM_NOT_FOUND', '房间不存在或已关闭');
    const body = (await c.req.json<{ memberId?: string }>().catch(() => ({}))) as { memberId?: string };
    if (!body.memberId || !room.members.delete(body.memberId)) {
      return fail(c, 403, 'MEMBER_INVALID', '成员不存在');
    }
    if (room.members.size === 0) {
      rooms.delete(room.code);
      closeRoomSubscribers(room.code);
    } else {
      broadcast(room.code);
    }
    return c.json({ data: { ok: true } });
  });

  router.delete('/rooms/:code', async (c) => {
    const room = roomOf(c);
    if (!room) return fail(c, 404, 'ROOM_NOT_FOUND', '房间不存在或已关闭');
    const body = (await c.req.json<{ memberId?: string }>().catch(() => ({}))) as { memberId?: string };
    const member = body.memberId ? room.members.get(body.memberId) : undefined;
    if (!member?.isHost) return fail(c, 403, 'HOST_ONLY', '只有房主可以关闭房间');
    rooms.delete(room.code);
    closeRoomSubscribers(room.code);
    return c.json({ data: { ok: true } });
  });

  router.get('/rooms/:code/stream', (c) => {
    const room = roomOf(c);
    if (!room) return fail(c, 404, 'ROOM_NOT_FOUND', '房间不存在或已关闭');
    const code = room.code;
    const memberId = c.req.query('memberId');
    if (memberId) touch(room, memberId);

    const encoder = new TextEncoder();
    let cleanup = () => undefined as void;

    const stream = new ReadableStream<Uint8Array>({
      start(controller) {
        const writeRaw = (text: string) => {
          try {
            controller.enqueue(encoder.encode(text));
          } catch {
            // 下游已关闭
          }
        };
        const listener: RoomListener = (snapshot) => {
          writeRaw(`data: ${JSON.stringify({ type: 'room', room: snapshot })}\n\n`);
        };
        listener(publicRoom(room));
        const set = subscribers.get(code) ?? new Set<Subscriber>();
        const heartbeat = setInterval(() => writeRaw(': keepalive\n\n'), 15_000);
        const subscriber: Subscriber = {
          send: listener,
          close: () => {
            writeRaw(`data: ${JSON.stringify({ type: 'room-closed' })}\n\n`);
            cleanup();
            try {
              controller.close();
            } catch {
              // 已关闭
            }
          },
        };
        set.add(subscriber);
        subscribers.set(code, set);

        cleanup = () => {
          clearInterval(heartbeat);
          set.delete(subscriber);
          if (set.size === 0) subscribers.delete(code);
        };

        const abort = () => {
          cleanup();
          try {
            controller.close();
          } catch {
            // 已关闭
          }
        };
        c.req.raw.signal?.addEventListener('abort', abort, { once: true });
      },
      cancel() {
        cleanup();
      },
    });

    return new Response(stream, {
      headers: {
        'Content-Type': 'text/event-stream; charset=utf-8',
        'Cache-Control': 'no-cache',
        Connection: 'keep-alive',
        'X-Accel-Buffering': 'no',
      },
    });
  });

  // 过期清理：成员 5 分钟无心跳即移除；空房立即删除；房间上限 6 小时
  ctx.effect(() => {
    const timer = setInterval(() => {
      const now = Date.now();
      for (const [code, room] of rooms) {
        for (const [id, member] of room.members) {
          if (now - member.lastSeen > MEMBER_IDLE_MS) room.members.delete(id);
        }
        if (room.members.size === 0 || now - room.createdAt > ROOM_MAX_AGE_MS) {
          rooms.delete(code);
          closeRoomSubscribers(code);
        } else {
          broadcast(code);
        }
      }
    }, 60_000);
    timer.unref?.();
    return () => clearInterval(timer);
  }, 'novel.community: room sweeper');

  ctx.effect(() => ctx.routes.register('/api/plugins/community', router), 'novel.community: routes');
  ctx.logger.info('拼字社区 Server 面已挂载（局域网房间，内存态）');
}
