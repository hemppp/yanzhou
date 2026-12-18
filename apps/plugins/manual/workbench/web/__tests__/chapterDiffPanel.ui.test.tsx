// 章节「修改对比」：快照读写 + 内嵌分屏改动对照面板（逐行对齐 / 改动位置高亮 / 上一处下一处）的渲染冒烟。
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { ChapterDiffPanel } from '../editor/ChapterDiffPanel';
import {
  clearChapterDiffSnapshot,
  readChapterDiffSnapshot,
  saveChapterDiffSnapshot,
} from '../editor/chapterDiffSnapshot';

afterEach(() => {
  cleanup();
  clearChapterDiffSnapshot('c1');
});

function sideText(container: HTMLElement, side: 'before' | 'after'): string {
  return [...container.querySelectorAll(`[data-diff-side="${side}"]`)]
    .map((el) => el.textContent)
    .join('\n');
}

describe('chapterDiffSnapshot 本地存储', () => {
  it('保存后可读回，覆盖为最近一次', () => {
    saveChapterDiffSnapshot('c1', '雨是入夜后开始的。', '雨是入夜后开始的。\n他快步走进巷子。');
    const first = readChapterDiffSnapshot('c1');
    expect(first?.before).toBe('雨是入夜后开始的。');
    expect(first?.after).toContain('快步');
    expect(first?.at).toBeGreaterThan(0);

    saveChapterDiffSnapshot('c1', 'A', 'B');
    expect(readChapterDiffSnapshot('c1')?.before).toBe('A');
  });

  it('没有 / 损坏 / 形状不符时返回 null，不抛', () => {
    expect(readChapterDiffSnapshot('missing')).toBeNull();
    localStorage.setItem('nm:chapter-diff:c1', '{bad json');
    expect(readChapterDiffSnapshot('c1')).toBeNull();
    localStorage.setItem('nm:chapter-diff:c1', JSON.stringify({ before: 1 }));
    expect(readChapterDiffSnapshot('c1')).toBeNull();
  });
});

describe('ChapterDiffDialog 分屏改动对照', () => {
  it('没有快照时给出说明', () => {
    render(
      <ChapterDiffPanel
        chapterId="c1"
        chapterTitle="夜雨"
        chapterOrder={1}
        currentContent="<p>雨是入夜后开始的。</p>"
        onClose={vi.fn()}
      />,
    );
    expect(screen.getByRole('region', { name: '章节修改对比' })).toBeTruthy();
    expect(screen.getByText(/还没有可对比的修改记录/)).toBeTruthy();
  });

  it('有快照时左栏修改前、右栏当前正文，并高亮增删字与改动位置', () => {
    saveChapterDiffSnapshot(
      'c1',
      '雨是入夜后开始的。\n他慢慢地走进巷子。\n夜色更深了。',
      '雨是入夜后开始的。\n他快步走进巷子。\n夜色更深了。',
    );
    const { container } = render(
      <ChapterDiffPanel
        chapterId="c1"
        chapterTitle="夜雨"
        chapterOrder={1}
        currentContent="<p>雨是入夜后开始的。</p><p>他快步走进巷子。</p><p>夜色更深了。</p>"
        onClose={vi.fn()}
      />,
    );
    const before = sideText(container, 'before');
    const after = sideText(container, 'after');
    expect(before).toContain('慢慢地');
    expect(after).toContain('快步');

    // 字级高亮：删除的字有删除线，新增的字有绿底
    const deleted = [...container.querySelectorAll('[data-diff-side="before"] span')].find(
      (s) => s.textContent === '慢慢地',
    );
    expect(deleted?.getAttribute('style')).toContain('line-through');
    const inserted = [...container.querySelectorAll('[data-diff-side="after"] span')].find(
      (s) => s.textContent === '快步',
    );
    expect(inserted?.getAttribute('style')).toContain('state-done');

    // 统计与改动处数
    const dialog = screen.getByRole('region', { name: '章节修改对比' });
    expect(dialog.textContent).toContain('当前正文');
    expect(dialog.textContent).toContain('−3 字');
    expect(dialog.textContent).toContain('+2 字');
    expect(dialog.textContent).toContain('共 1 处改动');
    expect(dialog.textContent).toContain('1 / 1');

    // 改动位置高亮：该行两侧分别着色 + 左侧徽标
    const row = container.querySelector<HTMLElement>('[data-change-index="1"]');
    expect(row).toBeTruthy();
    const leftCell = row!.querySelector<HTMLElement>('[data-diff-side="before"]')!;
    const rightCell = row!.querySelector<HTMLElement>('[data-diff-side="after"]')!;
    expect(leftCell.getAttribute('style')).toContain('destructive');
    expect(rightCell.getAttribute('style')).toContain('state-done');
  });

  it('逐行对齐：新增段落只在右栏占一行，左栏用占位文字补齐', () => {
    saveChapterDiffSnapshot('c1', '甲。\n乙。', '甲。\n新增段。\n乙。');
    const { container } = render(
      <ChapterDiffPanel
        chapterId="c1"
        chapterTitle="夜雨"
        chapterOrder={1}
        currentContent="<p>甲。</p><p>新增段。</p><p>乙。</p>"
        onClose={vi.fn()}
      />,
    );
    const leftCells = [...container.querySelectorAll('[data-diff-side="before"]')];
    const rightCells = [...container.querySelectorAll('[data-diff-side="after"]')];
    // 三行对齐：相同 / 新增 / 相同
    expect(leftCells.length).toBe(3);
    expect(rightCells.length).toBe(3);
    const row = container.querySelector<HTMLElement>('[data-change-index="1"]')!;
    expect(row.querySelector('[data-diff-side="before"]')?.textContent).toBe('（此处新增）');
    expect(row.querySelector('[data-diff-side="after"]')?.textContent).toContain('新增段。');
    const rightCell = row.querySelector<HTMLElement>('[data-diff-side="after"]')!;
    expect(rightCell.getAttribute('style')).toContain('state-done');
  });

  it('上一处 / 下一处可切换定位并高亮当前改动', () => {
    saveChapterDiffSnapshot('c1', '甲。\n乙。\n丙。', '甲改。\n乙。\n丙改。');
    const { container } = render(
      <ChapterDiffPanel
        chapterId="c1"
        chapterTitle="夜雨"
        chapterOrder={1}
        currentContent="<p>甲改。</p><p>乙。</p><p>丙改。</p>"
        onClose={vi.fn()}
      />,
    );
    expect(screen.getByLabelText('当前改动序号').textContent).toBe('1 / 2');
    expect(container.querySelector<HTMLElement>('[data-change-index="1"]')?.getAttribute('style')).toContain('primary');
    fireEvent.click(screen.getByLabelText('下一处改动'));
    expect(screen.getByLabelText('当前改动序号').textContent).toBe('2 / 2');
    expect(container.querySelector<HTMLElement>('[data-change-index="2"]')?.getAttribute('style')).toContain('primary');
    fireEvent.click(screen.getByLabelText('上一处改动'));
    expect(screen.getByLabelText('当前改动序号').textContent).toBe('1 / 2');
  });

  it('右栏取当前正文：确认后又手动改动的部分也会体现', () => {
    saveChapterDiffSnapshot('c1', '旧句子。', '新句子。');
    const { container } = render(
      <ChapterDiffPanel
        chapterId="c1"
        chapterTitle="夜雨"
        chapterOrder={1}
        currentContent="<p>又改过的句子。</p>"
        onClose={vi.fn()}
      />,
    );
    expect(sideText(container, 'after')).toContain('又改过的句子');
  });
});
