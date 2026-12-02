// ============================================================
// 发布中心 —— Web 面入口
//
// 注册：工作台面板「发布中心」+ 设置区 + Ctrl+K 命令
// 数据：全部经 ctx.api 调 /api/plugins/publish/*（自动带本地用户与项目头）
// ============================================================

import { Send } from 'lucide-react';
import type { WebPluginContext } from '@novel/core/web';
import { setApiFetch } from './api';
import { PublishPanel } from './PublishPanel';
import { PublishSettingsSection } from './SettingsSection';

export const name = 'novel.publish';
export const inject = ['projectPanels', 'commands', 'settings'];

/** 请求宿主打开指定浮窗面板（ProjectLayout 监听 nm:open-panel） */
function openPanel(): void {
  window.dispatchEvent(new CustomEvent('nm:open-panel', { detail: { key: 'publish' } }));
}

export function apply(ctx: WebPluginContext): void {
  setApiFetch(ctx.api);

  ctx.registerProjectPanel({
    key: 'publish',
    label: '发布中心',
    icon: Send,
    section: '工具',
    Component: PublishPanel,
    width: 960,
    height: 820,
  });

  ctx.registerSettingsSection({
    key: 'novel.publish.settings',
    title: '发布中心',
    description: '默认平台、笔名覆盖与各平台作者后台入口',
    icon: Send,
    category: 'plugins',
    Component: PublishSettingsSection,
  });

  ctx.registerCommand({
    id: 'novel.publish.open',
    title: '发布中心：打开',
    keywords: ['发布', '上架', '起点', '阅文', '番茄', '七猫'],
    run: openPanel,
  });

  ctx.logger.info('发布中心 Web 面已挂载');
}
