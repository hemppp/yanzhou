import { useEffect, useMemo, useRef, useState } from 'react';
import { Check, Clock3, Copy, LogOut, Plus, RefreshCw, Users, X } from 'lucide-react';
import { useChapterStore } from '@novel-plugins/data-core/stores';
import {
  closeRoom,
  createRoom,
  fetchNetwork,
  getRoom,
  joinRoom,
  leaveRoom,
  pingRoom,
  reportProgress,
  type NetworkInfo,
  type RoomInfo,
} from './api';
import { openRoomStream } from './sse';

const NICKNAME_KEY = 'nm.community.nickname';
const identityKey = (code: string) => `nm.community.room.${code}`;

interface Identity {
  memberId: string;
  nickname: string;
}

function readIdentity(code: string): Identity | null {
  try {
    const raw = localStorage.getItem(identityKey(code));
    return raw ? (JSON.parse(raw) as Identity) : null;
  } catch {
    return null;
  }
}

function saveIdentity(code: string, identity: Identity): void {
  try {
    localStorage.setItem(identityKey(code), JSON.stringify(identity));
  } catch {
    // 隐私模式忽略
  }
}

function clearIdentity(code: string): void {
  try {
    localStorage.removeItem(identityKey(code));
  } catch {
    // ignore
  }
}

async function copy(text: string): Promise<void> {
  if (navigator.clipboard?.writeText) await navigator.clipboard.writeText(text);
}

function formatClock(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const m = String(Math.floor(total / 60)).padStart(2, '0');
  const s = String(total % 60).padStart(2, '0');
  return `${m}:${s}`;
}

function RoomView({
  room,
  memberId,
  network,
  onLeave,
  onClose,
}: {
  room: RoomInfo;
  memberId: string;
  network: NetworkInfo | null;
  onLeave: () => void;
  onClose: () => void;
}) {
  const [now, setNow] = useState(Date.now());
  const [manualWords, setManualWords] = useState('');
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const totalWords = useChapterStore((s) => s.chapters.reduce((n, c) => n + (c.wordCount ?? 0), 0));
  const totalRef = useRef(totalWords);
  totalRef.current = totalWords;
  const baselineRef = useRef(totalWords);
  const sentRef = useRef(0);
  const me = room.members.find((m) => m.id === memberId);

  useEffect(() => {
    baselineRef.current = totalRef.current;
    sentRef.current = 0;
  }, [room.code, memberId]);

  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, []);

  useEffect(() => {
    const timer = setInterval(() => {
      const delta = Math.max(0, totalRef.current - baselineRef.current);
      if (delta !== sentRef.current) {
        sentRef.current = delta;
        void reportProgress(room.code, memberId, delta).catch((e) => {
          setError(e instanceof Error ? e.message : String(e));
        });
      }
    }, 5000);
    const ping = setInterval(() => {
      void pingRoom(room.code, memberId).catch(() => undefined);
    }, 30_000);
    return () => {
      clearInterval(timer);
      clearInterval(ping);
    };
  }, [room.code, memberId]);

  const flash = (message: string) => {
    setNotice(message);
    window.setTimeout(() => setNotice((current) => (current === message ? null : current)), 1800);
  };

  const elapsed = now - room.createdAt;
  const remaining = room.durationMin > 0 ? room.durationMin * 60_000 - elapsed : null;
  const maxWords = Math.max(room.targetWords, ...room.members.map((m) => m.words), 1);

  return (
    <div className="flex h-full flex-col gap-3 overflow-y-auto p-4 mc-scrollbar">
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="mc-title flex items-center gap-2">
          <Users size={18} />
          {room.name}
        </h2>
        <span className="rounded border border-border px-2 py-0.5 font-mono text-sm">{room.code}</span>
        <button
          className="mc-hotbar-btn flex items-center gap-1 px-2 py-1 text-xs"
          onClick={() => void copy(room.code).then(() => flash('房间码已复制'))}
        >
          <Copy size={12} />
          房间码
        </button>
        {network?.joinUrls[0] && (
          <button
            className="mc-hotbar-btn flex items-center gap-1 px-2 py-1 text-xs"
            onClick={() => void copy(network.joinUrls[0]!).then(() => flash('邀请链接已复制'))}
          >
            <Copy size={12} />
            邀请链接
          </button>
        )}
        <div className="ml-auto flex items-center gap-2 text-sm">
          <Clock3 size={15} />
          {remaining === null ? (
            <span>{formatClock(elapsed)}</span>
          ) : remaining >= 0 ? (
            <span>{formatClock(remaining)}</span>
          ) : (
            <span className="text-amber-500">已超时 {formatClock(-remaining)}</span>
          )}
        </div>
      </div>

      {network && !network.lanAccessible && (
        <div className="rounded border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-xs text-amber-500">
          当前服务只绑定 127.0.0.1，其他设备无法加入。局域网拼字需要以
          <code className="mx-1">HOST=0.0.0.0</code>
          启动服务（桌面端默认仅本机）。
        </div>
      )}
      {network?.lanAccessible && network.joinUrls.length > 0 && (
        <div className="rounded border border-border/60 px-3 py-2 text-xs text-muted-foreground">
          其他设备打开：{network.joinUrls.join(' 或 ')}，输入房间码 {room.code}
        </div>
      )}

      {error && (
        <div className="rounded border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive">
          {error}
        </div>
      )}
      {notice && (
        <div className="rounded border border-emerald-500/40 bg-emerald-500/10 px-3 py-2 text-xs text-emerald-500">
          {notice}
        </div>
      )}

      <div className="rounded border border-border/60">
        <div className="flex items-center justify-between border-b border-border/60 px-3 py-1.5 text-xs">
          <span>房间成员（{room.members.length}）</span>
          <span className="text-muted-foreground">
            目标 {room.targetWords > 0 ? `${room.targetWords} 字` : '不设'}
          </span>
        </div>
        <div className="divide-y divide-border/40">
          {room.members.map((member) => {
            const percent = Math.min(100, Math.round((member.words / maxWords) * 100));
            return (
              <div key={member.id} className="px-3 py-2">
                <div className="flex items-center gap-2 text-xs">
                  <span className="min-w-0 flex-1 truncate">
                    {member.nickname}
                    {member.isHost && <span className="ml-1 text-[10px] text-muted-foreground">（房主）</span>}
                    {member.id === memberId && <span className="ml-1 text-[10px] text-muted-foreground">（我）</span>}
                  </span>
                  <span className="w-20 text-right">{member.words} 字</span>
                </div>
                <div className="mt-1 h-1.5 overflow-hidden rounded bg-border/40">
                  <div className="h-full rounded bg-primary" style={{ width: `${percent}%` }} />
                </div>
              </div>
            );
          })}
        </div>
      </div>

      <div className="flex flex-wrap items-center gap-2 text-xs">
        <span className="text-muted-foreground">
          本次已写 {Math.max(0, totalWords - baselineRef.current)} 字（自动每 5 秒上报）
        </span>
        <input
          className="mc-hotbar-btn w-28 px-2 py-1 text-xs"
          placeholder="手动字数"
          value={manualWords}
          onChange={(e) => setManualWords(e.target.value.replace(/[^\d]/g, ''))}
        />
        <button
          className="mc-hotbar-btn flex items-center gap-1 px-2 py-1 text-xs disabled:opacity-50"
          disabled={!manualWords || !me}
          onClick={() => {
            const words = Number(manualWords);
            if (!Number.isFinite(words)) return;
            void reportProgress(room.code, memberId, words)
              .then(() => {
                setManualWords('');
                flash('已上报字数');
              })
              .catch((e) => setError(e instanceof Error ? e.message : String(e)));
          }}
        >
          <Plus size={12} />
          上报
        </button>
        <button
          className="mc-hotbar-btn flex items-center gap-1 px-2 py-1 text-xs"
          onClick={() => void getRoom(room.code, memberId).then(() => flash('已刷新'))}
        >
          <RefreshCw size={12} />
          刷新
        </button>
      </div>

      <div className="mt-auto flex flex-wrap gap-2 pt-2">
        <button className="mc-hotbar-btn flex items-center gap-1 px-3 py-1.5 text-xs" onClick={onLeave}>
          <LogOut size={13} />
          离开房间
        </button>
        {me?.isHost && (
          <button
            className="mc-hotbar-btn flex items-center gap-1 px-3 py-1.5 text-xs text-destructive"
            onClick={onClose}
          >
            <X size={13} />
            关闭房间
          </button>
        )}
      </div>
    </div>
  );
}

export function CommunityRoom() {
  const [network, setNetwork] = useState<NetworkInfo | null>(null);
  const [room, setRoom] = useState<RoomInfo | null>(null);
  const [memberId, setMemberId] = useState<string | null>(null);
  const [nickname, setNickname] = useState('');
  const [roomName, setRoomName] = useState('');
  const [targetWords, setTargetWords] = useState('2000');
  const [durationMin, setDurationMin] = useState('60');
  const [joinCode, setJoinCode] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    try {
      setNickname(localStorage.getItem(NICKNAME_KEY) ?? '');
    } catch {
      // ignore
    }
    void fetchNetwork()
      .then(setNetwork)
      .catch(() => undefined);
    const code = new URLSearchParams(window.location.search).get('code');
    if (code) setJoinCode(code.toUpperCase());
  }, []);

  // 恢复上次身份（同一房间）
  useEffect(() => {
    const code = joinCode.trim().toUpperCase();
    if (!code || room) return;
    const identity = readIdentity(code);
    if (!identity) return;
    void getRoom(code, identity.memberId)
      .then((next) => {
        if (next.members.some((m) => m.id === identity.memberId)) {
          setRoom(next);
          setMemberId(identity.memberId);
        } else {
          clearIdentity(code);
        }
      })
      .catch(() => clearIdentity(code));
  }, [joinCode, room]);

  // SSE：房间内实时同步（断线最多重连 5 次，退避 3 秒）
  useEffect(() => {
    if (!room || !memberId) return;
    const code = room.code;
    let disposed = false;
    let attempts = 0;
    let retry: number | undefined;
    let close: () => void = () => undefined;

    const connect = () => {
      close = openRoomStream(
        code,
        memberId,
        (next) => {
          attempts = 0;
          if (!next.members.some((m) => m.id === memberId)) {
            clearIdentity(next.code);
            setRoom(null);
            setMemberId(null);
            setError('你已被移出房间（长时间无心跳）');
            return;
          }
          setRoom(next);
        },
        (err) => {
          if (disposed) return;
          attempts += 1;
          if (attempts > 5) {
            setError(err instanceof Error ? err.message : String(err));
            return;
          }
          setError('实时连接断开，正在重连…');
          retry = window.setTimeout(connect, 3000);
        },
        () => {
          if (disposed) return;
          clearIdentity(code);
          setRoom(null);
          setMemberId(null);
          setError('房间已关闭');
        },
      );
    };

    connect();
    return () => {
      disposed = true;
      if (retry !== undefined) window.clearTimeout(retry);
      close();
    };
  }, [room?.code, memberId]);

  const rememberNickname = (value: string) => {
    setNickname(value);
    try {
      localStorage.setItem(NICKNAME_KEY, value);
    } catch {
      // ignore
    }
  };

  const enter = (nextRoom: RoomInfo, id: string) => {
    setRoom(nextRoom);
    setMemberId(id);
    saveIdentity(nextRoom.code, { memberId: id, nickname });
    setError(null);
  };

  const handleCreate = async () => {
    if (!nickname.trim()) {
      setError('先填一个昵称');
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const result = await createRoom({
        nickname: nickname.trim(),
        roomName: roomName.trim(),
        targetWords: Number(targetWords) || 0,
        durationMin: Number(durationMin) || 0,
      });
      enter(result.room, result.memberId);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleJoin = async () => {
    const code = joinCode.trim().toUpperCase();
    if (!code) {
      setError('请输入房间码');
      return;
    }
    if (!nickname.trim()) {
      setError('先填一个昵称');
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const result = await joinRoom(code, nickname.trim());
      enter(result.room, result.memberId);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleLeave = async () => {
    if (!room || !memberId) return;
    const code = room.code;
    setRoom(null);
    setMemberId(null);
    clearIdentity(code);
    try {
      await leaveRoom(code, memberId);
    } catch {
      // 离开失败不影响本地退出
    }
  };

  const handleClose = async () => {
    if (!room || !memberId) return;
    const code = room.code;
    try {
      await closeRoom(code, memberId);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      return;
    }
    clearIdentity(code);
    setRoom(null);
    setMemberId(null);
  };

  const joinUrls = useMemo(() => network?.joinUrls ?? [], [network]);

  if (room && memberId) {
    return (
      <RoomView
        room={room}
        memberId={memberId}
        network={network}
        onLeave={() => void handleLeave()}
        onClose={() => void handleClose()}
      />
    );
  }

  return (
    <div className="mc-modal mc-scrollbar flex h-full flex-col gap-4 overflow-y-auto p-4">
      <h2 className="mc-title flex items-center gap-2">
        <Users size={18} />
        拼字社区
      </h2>

      {error && (
        <div className="rounded border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive">
          {error}
        </div>
      )}

      <label className="space-y-1 text-xs">
        <span className="text-muted-foreground">昵称</span>
        <input
          className="mc-hotbar-btn w-full px-2 py-1.5"
          value={nickname}
          maxLength={24}
          onChange={(e) => rememberNickname(e.target.value)}
          placeholder="拼字时显示的名字"
        />
      </label>

      <div className="grid gap-4 md:grid-cols-2">
        <div className="space-y-2 rounded border border-border/60 p-3">
          <div className="text-sm font-medium">创建房间</div>
          <input
            className="mc-hotbar-btn w-full px-2 py-1.5 text-xs"
            value={roomName}
            maxLength={40}
            onChange={(e) => setRoomName(e.target.value)}
            placeholder="房间名（可选）"
          />
          <div className="grid grid-cols-2 gap-2">
            <label className="space-y-1 text-xs">
              <span className="text-muted-foreground">目标字数</span>
              <input
                className="mc-hotbar-btn w-full px-2 py-1.5"
                value={targetWords}
                onChange={(e) => setTargetWords(e.target.value.replace(/[^\d]/g, ''))}
              />
            </label>
            <label className="space-y-1 text-xs">
              <span className="text-muted-foreground">时长（分钟）</span>
              <input
                className="mc-hotbar-btn w-full px-2 py-1.5"
                value={durationMin}
                onChange={(e) => setDurationMin(e.target.value.replace(/[^\d]/g, ''))}
              />
            </label>
          </div>
          <button
            className="mc-hotbar-btn flex w-full items-center justify-center gap-1 px-3 py-1.5 text-xs disabled:opacity-50"
            onClick={() => void handleCreate()}
            disabled={busy}
          >
            <Plus size={13} />
            开房
          </button>
        </div>

        <div className="space-y-2 rounded border border-border/60 p-3">
          <div className="text-sm font-medium">加入房间</div>
          <input
            className="mc-hotbar-btn w-full px-2 py-1.5 text-center font-mono text-lg tracking-widest"
            value={joinCode}
            maxLength={6}
            onChange={(e) => setJoinCode(e.target.value.toUpperCase().replace(/[^A-Z0-9]/g, ''))}
            placeholder="房间码"
          />
          <button
            className="mc-hotbar-btn flex w-full items-center justify-center gap-1 px-3 py-1.5 text-xs disabled:opacity-50"
            onClick={() => void handleJoin()}
            disabled={busy}
          >
            <Check size={13} />
            加入
          </button>
        </div>
      </div>

      {joinUrls.length > 0 && (
        <div className="rounded border border-border/60 px-3 py-2 text-xs text-muted-foreground">
          局域网入口：{joinUrls.join(' 或 ')}
          {!network?.lanAccessible && '（当前服务未绑定 0.0.0.0，其他设备暂时无法访问）'}
        </div>
      )}
    </div>
  );
}
