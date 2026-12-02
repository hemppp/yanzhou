// ============================================================
// 拼字社区 —— Web 面入口
//
// 注册：工作台面板「拼字房」+ 独立路由 /community + Ctrl+K 命令
// 局域网其他设备直接打开 /community，用房间码加入；只同步昵称与字数，不同步正文。
// ============================================================

import { Users } from 'lucide-react';
import type { WebPluginContext } from '@novel/core/web';
import { setApiFetch } from './api';
import { CommunityRoom } from './CommunityRoom';
import { CommunityStandalonePage } from './StandalonePage';

export const name = 'novel.community';
export const inject = ['projectPanels', 'commands', 'routes'];

function openPanel(): void {
  window.dispatchEvent(new CustomEvent('nm:open-panel', { detail: { key: 'community' } }));
}

export function apply(ctx: WebPluginContext): void {
  setApiFetch(ctx.api);

  ctx.registerProjectPanel({
    key: 'community',
    label: '拼字房',
    icon: Users,
    section: '工具',
    Component: CommunityRoom,
    width: 900,
    height: 780,
  });

  ctx.registerRoute({
    path: '/community',
    Component: CommunityStandalonePage,
  });

  ctx.registerCommand({
    id: 'novel.community.open',
    title: '拼字社区：打开拼字房',
    keywords: ['拼字', '码字', '拼字房', '社区', '房间'],
    run: openPanel,
  });

  ctx.logger.info('拼字社区 Web 面已挂载');
}
