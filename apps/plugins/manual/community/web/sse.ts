// 拼字社区 —— SSE 客户端（fetch + ReadableStream，带鉴权头）
import { pluginFetch, type RoomInfo } from './api';

export function openRoomStream(
  code: string,
  memberId: string,
  onRoom: (room: RoomInfo) => void,
  onError?: (err: unknown) => void,
  onClosed?: () => void,
): () => void {
  const controller = new AbortController();
  let closed = false;

  void (async () => {
    try {
      const res = await pluginFetch(
        `/api/plugins/community/rooms/${encodeURIComponent(code)}/stream?memberId=${encodeURIComponent(memberId)}`,
        {
          headers: { Accept: 'text/event-stream' },
          signal: controller.signal,
        },
      );
      if (!res.ok || !res.body) throw new Error(`实时连接失败（${res.status}）`);
      const reader = res.body.getReader();
      const decoder = new TextDecoder();
      let buffer = '';
      while (!closed) {
        const { value, done } = await reader.read();
        if (done) break;
        buffer += decoder.decode(value, { stream: true });
        let index = buffer.indexOf('\n\n');
        while (index >= 0) {
          const frame = buffer.slice(0, index);
          buffer = buffer.slice(index + 2);
          for (const line of frame.split('\n')) {
            if (!line.startsWith('data:')) continue;
            const data = line.slice(5).trim();
            if (!data) continue;
            try {
              const event = JSON.parse(data) as { type?: string; room?: RoomInfo };
              if (event.type === 'room-closed') {
                closed = true;
                onClosed?.();
                controller.abort();
                return;
              }
              if (event.type === 'room' && event.room) onRoom(event.room);
            } catch {
              // 脏帧丢弃
            }
          }
          index = buffer.indexOf('\n\n');
        }
      }
    } catch (e) {
      if (!closed) onError?.(e);
    }
  })();

  return () => {
    closed = true;
    controller.abort();
  };
}
