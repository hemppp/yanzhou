// 章节修改提案确认框：双页修改对比（原稿 / 修改稿）+ 编辑切换 的渲染冒烟。
import { describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { ChapterProposalDialog, type ChapterProposal } from '../ai/ChapterProposalDialog';
import {
  clearChapterDiffSnapshot,
  readChapterDiffSnapshot,
} from '../editor/chapterDiffSnapshot';

const PROPOSAL: ChapterProposal = {
  chapterId: 'c1',
  chapterTitle: '夜雨',
  chapterOrder: 1,
  mode: 'replace',
  content: '雨是入夜后开始的。\n他快步走进巷子。',
  reason: '更紧凑',
  currentChars: 18,
  nextChars: 16,
};

const BASE_HTML = '<p>雨是入夜后开始的。</p><p>他慢慢地走进巷子。</p>';

describe('ChapterProposalDialog 双页修改对比', () => {
  it('左页原稿、右页修改稿，并高亮增删字', () => {
    const { container } = render(
      <ChapterProposalDialog
        proposal={PROPOSAL}
        baseContent={BASE_HTML}
        onClose={vi.fn()}
        onApplied={vi.fn()}
      />,
    );
    expect(screen.getByLabelText('原稿')).toBeTruthy();
    expect(screen.getByLabelText('修改稿')).toBeTruthy();
    const left = screen.getByLabelText('原稿');
    const right = screen.getByLabelText('修改稿');
    expect(left.textContent).toContain('慢慢地');
    expect(right.textContent).toContain('快步');
    // 左页删除的字有删除线，右页新增的字有绿底
    const deleted = [...left.querySelectorAll('span')].find((s) => s.textContent === '慢慢地');
    expect(deleted?.getAttribute('style')).toContain('line-through');
    const inserted = [...right.querySelectorAll('span')].find((s) => s.textContent === '快步');
    expect(inserted?.getAttribute('style')).toContain('state-done');
    // 统计：−3 字 / +2 字
    expect(left.textContent).toContain('−3 字');
    expect(right.textContent).toContain('+2 字');
    expect(container.textContent).toContain('更紧凑');
  });

  it('追加模式：右页显示追加后的全文', () => {
    render(
      <ChapterProposalDialog
        proposal={{ ...PROPOSAL, mode: 'append', content: '第三段。' }}
        baseContent={BASE_HTML}
        onClose={vi.fn()}
        onApplied={vi.fn()}
      />,
    );
    const right = screen.getByLabelText('修改稿');
    expect(right.textContent).toContain('雨是入夜后开始的。');
    expect(right.textContent).toContain('第三段。');
    expect(right.textContent).toContain('追加后全文');
  });

  it('确认替换时记录「修改前」快照，供标题行「修改对比」回看', async () => {
    clearChapterDiffSnapshot('c1');
    render(
      <ChapterProposalDialog
        proposal={PROPOSAL}
        baseContent={BASE_HTML}
        onClose={vi.fn()}
        onApplied={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByText('确认替换'));
    await waitFor(() => {
      const snap = readChapterDiffSnapshot('c1');
      expect(snap?.before).toContain('慢慢地');
      expect(snap?.after).toContain('快步');
    }, { timeout: 3000 });
    clearChapterDiffSnapshot('c1');
  });

  it('切到编辑可改提案正文，改动会反映到对比里', () => {
    render(
      <ChapterProposalDialog
        proposal={PROPOSAL}
        baseContent={BASE_HTML}
        onClose={vi.fn()}
        onApplied={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByText('编辑'));
    const textarea = screen.getByLabelText('提案正文') as HTMLTextAreaElement;
    expect(textarea.value).toBe(PROPOSAL.content);
    fireEvent.change(textarea, { target: { value: '雨是入夜后开始的。\n他冲进巷子。' } });
    fireEvent.click(screen.getByText('对比'));
    const right = screen.getByLabelText('修改稿');
    expect(right.textContent).toContain('冲进');
  });
});
