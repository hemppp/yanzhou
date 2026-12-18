import { describe, expect, it } from 'vitest';
import { countDiffChanges, diffInline, diffParagraphs } from '../ai/textDiff';

describe('textDiff（双页修改对比）', () => {
  it('相同文本没有增删', () => {
    const blocks = diffParagraphs('第一段。\n第二段。', '第一段。\n第二段。');
    expect(blocks).toHaveLength(2);
    expect(countDiffChanges(blocks)).toEqual({ added: 0, removed: 0 });
  });

  it('段内改字：左页标删除、右页标新增', () => {
    const { left, right } = diffInline('他慢慢地走过来。', '他快步走过来。');
    expect(left.map((s) => s.text).join('')).toBe('他慢慢地走过来。');
    expect(right.map((s) => s.text).join('')).toBe('他快步走过来。');
    expect(left.filter((s) => s.kind === 'del').map((s) => s.text).join('')).toBe('慢慢地');
    expect(right.filter((s) => s.kind === 'ins').map((s) => s.text).join('')).toBe('快步');
  });

  it('新增段落是仅增块，删除段落是仅删块', () => {
    const added = diffParagraphs('第一段。', '第一段。\n新增段落。');
    expect(added).toHaveLength(2);
    expect(added[1]!.left).toHaveLength(0);
    expect(added[1]!.right[0]!.kind).toBe('ins');
    expect(countDiffChanges(added)).toEqual({ added: '新增段落。'.length, removed: 0 });

    const removed = diffParagraphs('第一段。\n删掉的段落。', '第一段。');
    expect(removed).toHaveLength(2);
    expect(removed[1]!.right).toHaveLength(0);
    expect(removed[1]!.left[0]!.kind).toBe('del');
    expect(countDiffChanges(removed)).toEqual({ added: 0, removed: '删掉的段落。'.length });
  });

  it('追加模式：原稿为前缀，新增部分高亮', () => {
    const original = '第一段。\n第二段。';
    const finalText = `${original}\n第三段。`;
    const blocks = diffParagraphs(original, finalText);
    const stats = countDiffChanges(blocks);
    expect(stats).toEqual({ added: '第三段。'.length, removed: 0 });
    expect(blocks).toHaveLength(3);
  });

  it('空原稿：全部算新增', () => {
    const blocks = diffParagraphs('', '全新的一章。');
    expect(countDiffChanges(blocks)).toEqual({ added: '全新的一章。'.length, removed: 0 });
  });
});
