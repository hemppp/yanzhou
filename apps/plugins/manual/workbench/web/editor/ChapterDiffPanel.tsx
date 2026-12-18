// ============================================================
// 章节「修改对比」内嵌分屏 —— 直接把当前正文区域分成左右两半对照：
// 左半「修改前」（AI 写入前快照） vs 右半「修改后」（当前正文）
// ------------------------------------------------------------
// 入口在章节标题行的元信息行（EditorPage）。点「修改对比」后不是另开弹窗/独立面板，
// 而是编辑区原地分成左右两半（沿用正文的字体字号与留白），再点一次、按 Esc 或
// 「退出对照」回到正文编辑器。
//
// ## 分屏对齐（改动位置一一对应）
// 按 diffParagraphs 的对齐块**逐行渲染**：一行 = 一个对齐块，左右两栏共用同一
// 滚动容器，同一处改动在左右两栏处于同一水平位置；一侧没有内容的行用占位文字补齐。
//
// ## 改动位置高亮
// 每处改动有行号徽标 + 对应侧底色与左侧色条（删除=红、新增=绿、替换=左红右绿），
// 顶部显示「共 N 处改动」和「上一处 / 下一处」跳转，当前定位到的改动有描边。
//
// 右页取**当前正文**而非快照里的 after：确认后作者若又手动改了几句，
// 这里看到的仍是「修改前 → 现在」的完整差异，不会停在旧版本。
// 没有快照时给出说明，而不是空白页或报错。
// ============================================================

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { CSSProperties } from 'react';
import { ChevronDown, ChevronUp } from 'lucide-react';
import { htmlToText } from '@novel-plugins/data-core/editor/entityDetector';
import { countDiffChanges, diffParagraphs } from '../ai/textDiff';
import type { DiffSegment } from '../ai/textDiff';
import { DiffSegments } from '../ai/DiffSegments';
import { readChapterDiffSnapshot } from './chapterDiffSnapshot';

type RowKind = 'equal' | 'change' | 'del' | 'ins';

interface DiffRow {
  kind: RowKind;
  /** 第几处改动（从 1 开始）；未改动行为 0 */
  changeNo: number;
  left: DiffSegment[];
  right: DiffSegment[];
}

const DEL_COLOR = 'hsl(var(--destructive))';
const INS_COLOR = 'hsl(var(--state-done, 142 71% 45%))';
const MUTED = 'hsl(var(--ink-pale))';

/** 与正文一致的阅读字体 / 字号，让对照看起来就是「正文分成两半」 */
const BODY_TEXT_STYLE: CSSProperties = {
  fontFamily: 'var(--yz-font-reading, "Noto Serif SC", serif)',
  fontSize: 'clamp(15px, 1.6vw, 17px)',
  lineHeight: 1.9,
  color: 'hsl(var(--ink))',
};

/** 改动位置的行号徽标颜色 */
function markerColor(kind: RowKind): string {
  if (kind === 'del') return DEL_COLOR;
  if (kind === 'ins') return INS_COLOR;
  return 'hsl(var(--primary))';
}

/** 单元格底色 + 左侧色条：命中改动的一侧高亮，另一侧空占位用浅灰底 */
function cellStyle(kind: RowKind, side: 'left' | 'right'): CSSProperties | undefined {
  if (kind === 'equal') return undefined;
  const isDel = side === 'left' && (kind === 'del' || kind === 'change');
  const isIns = side === 'right' && (kind === 'ins' || kind === 'change');
  if (isDel) {
    return {
      background: 'hsl(var(--destructive) / 0.07)',
      boxShadow: 'inset 3px 0 0 hsl(var(--destructive) / 0.65)',
    };
  }
  if (isIns) {
    return {
      background: 'hsl(var(--state-done, 142 71% 45%) / 0.09)',
      boxShadow: 'inset 3px 0 0 hsl(var(--state-done, 142 71% 45%) / 0.7)',
    };
  }
  return { background: 'hsl(var(--muted) / 0.25)' };
}

export function ChapterDiffPanel({
  chapterId,
  currentContent,
  onClose,
}: {
  chapterId: string;
  /** 当前章节正文（HTML） */
  currentContent: string;
  onClose: () => void;
}) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onClose]);

  const snapshot = useMemo(() => readChapterDiffSnapshot(chapterId), [chapterId]);
  const beforeText = snapshot?.before ?? '';
  const afterText = useMemo(
    () => htmlToText(currentContent ?? '').replace(/\r\n?/g, '\n').trim(),
    [currentContent],
  );
  const diffBlocks = useMemo(
    () => (snapshot ? diffParagraphs(beforeText, afterText) : []),
    [snapshot, beforeText, afterText],
  );
  const diffStats = useMemo(() => countDiffChanges(diffBlocks), [diffBlocks]);
  const rows = useMemo<DiffRow[]>(() => {
    let changeNo = 0;
    return diffBlocks.map((block) => {
      const changed = block.kind !== 'equal';
      if (changed) changeNo += 1;
      return {
        kind: block.kind,
        changeNo: changed ? changeNo : 0,
        left: block.left,
        right: block.right,
      };
    });
  }, [diffBlocks]);
  const changeCount = useMemo(() => rows.filter((r) => r.changeNo > 0).length, [rows]);

  const [activeChange, setActiveChange] = useState(0);
  const scrollRef = useRef<HTMLDivElement | null>(null);

  /** 跳到第 index 处改动（0 基，循环）；滚动容器内居中定位 */
  const goToChange = useCallback((index: number) => {
    if (changeCount === 0) return;
    const bounded = ((index % changeCount) + changeCount) % changeCount;
    setActiveChange(bounded);
    const container = scrollRef.current;
    if (!container) return;
    const el = container.querySelector<HTMLElement>(`[data-change-index="${bounded + 1}"]`);
    if (!el) return;
    const top = el.offsetTop - container.clientHeight / 2 + el.offsetHeight / 2 - 16;
    if (typeof container.scrollTo === 'function') {
      container.scrollTo({ top: Math.max(0, top), behavior: 'smooth' });
    }
  }, [changeCount]);

  if (!snapshot) {
    return (
      <section
        aria-label="章节修改对比"
        className="flex h-full min-h-0 flex-col items-center justify-center gap-3 px-4 pt-1 text-center text-xs leading-7"
        style={{ color: MUTED }}
      >
        <div>
          本章还没有可对比的修改记录。
          <br />
          AI 通过对话确认替换或追加正文后，会自动保留修改前的内容，再点「修改对比」就能看到左右对照。
        </div>
        <button
          type="button"
          onClick={onClose}
          aria-label="返回正文"
          className="rounded-chip border px-3 py-1 text-xs transition-colors"
          style={{ borderColor: 'hsl(var(--border))', color: 'hsl(var(--foreground))' }}
        >
          返回正文
        </button>
      </section>
    );
  }

  return (
    <section aria-label="章节修改对比" className="flex h-full min-h-0 flex-col pt-1">
      {/* 轻量统计行：字数 / 增删 / 改动处数 + 逐处跳转 + 退出对照（无卡片、无标题栏） */}
      <div
        className="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-1 pb-2 text-xs"
        style={{ color: MUTED }}
      >
        <span className="mc-num">
          修改前 <b style={{ color: 'hsl(var(--ink))' }}>{beforeText.length}</b> 字
          {' → '}
          修改后 <b style={{ color: 'hsl(var(--ink))' }}>{afterText.length}</b> 字
        </span>
        {diffStats.removed > 0 && (
          <span className="mc-num" style={{ color: DEL_COLOR }}>−{diffStats.removed} 字</span>
        )}
        {diffStats.added > 0 && (
          <span className="mc-num" style={{ color: INS_COLOR }}>+{diffStats.added} 字</span>
        )}
        {changeCount > 0 && (
          <span className="mc-num">
            共 <b style={{ color: 'hsl(var(--ink))' }}>{changeCount}</b> 处改动
          </span>
        )}
        <span className="ml-auto flex items-center gap-1">
          {changeCount > 0 && (
            <>
              <button
                type="button"
                aria-label="上一处改动"
                onClick={() => goToChange(activeChange <= 0 ? changeCount - 1 : activeChange - 1)}
                className="inline-flex items-center gap-0.5 rounded-chip px-1.5 py-0.5 text-xs transition-colors hover:bg-muted"
                style={{ color: 'hsl(var(--foreground))' }}
              >
                <ChevronUp size={11} aria-hidden="true" />
                <span>上一处</span>
              </button>
              <span className="mc-num tabular-nums" aria-label="当前改动序号">
                {Math.min(activeChange + 1, changeCount)} / {changeCount}
              </span>
              <button
                type="button"
                aria-label="下一处改动"
                onClick={() => goToChange(activeChange + 1 >= changeCount ? 0 : activeChange + 1)}
                className="inline-flex items-center gap-0.5 rounded-chip px-1.5 py-0.5 text-xs transition-colors hover:bg-muted"
                style={{ color: 'hsl(var(--foreground))' }}
              >
                <span>下一处</span>
                <ChevronDown size={11} aria-hidden="true" />
              </button>
            </>
          )}
          <button
            type="button"
            onClick={onClose}
            aria-label="返回正文"
            className="ml-1 rounded-chip px-1.5 py-0.5 text-xs transition-colors hover:bg-muted"
            style={{ color: MUTED }}
          >
            退出对照
          </button>
        </span>
      </div>

      {/* 分屏改动对照：同一滚动容器 + 逐行对齐，改动位置高亮 */}
      <div ref={scrollRef} className="mc-scrollbar relative min-h-0 flex-1 overflow-y-auto">
        <div
          className="sticky top-0 z-10 grid text-xs"
          style={{
            gridTemplateColumns: '22px minmax(0,1fr) minmax(0,1fr)',
            background: 'hsl(var(--background) / 0.88)',
            backdropFilter: 'blur(6px)',
            color: MUTED,
            borderBottom: '1px solid hsl(var(--border))',
          }}
        >
          <div aria-hidden="true" />
          <div className="flex items-center justify-between gap-2 px-3 py-1.5">
            <span className="font-medium">修改前</span>
            <span className="mc-num">{beforeText.length} 字</span>
          </div>
          <div
            className="flex items-center justify-between gap-2 border-l px-3 py-1.5"
            style={{ borderColor: 'hsl(var(--border))' }}
          >
            <span className="font-medium">
              修改后<span style={{ fontWeight: 400 }}>（当前正文）</span>
            </span>
            <span className="mc-num">{afterText.length} 字</span>
          </div>
        </div>

        {rows.length === 0 ? (
          <div className="px-4 py-10 text-center text-xs" style={{ color: MUTED }}>
            （修改前后均为空）
          </div>
        ) : (
          rows.map((row, i) => {
            const changed = row.changeNo > 0;
            const active = changed && row.changeNo - 1 === activeChange;
            return (
              <div
                key={i}
                data-change-index={changed ? row.changeNo : undefined}
                data-change-kind={changed ? row.kind : undefined}
                className="grid"
                style={{
                  gridTemplateColumns: '22px minmax(0,1fr) minmax(0,1fr)',
                  outline: active ? '1px solid hsl(var(--primary) / 0.5)' : undefined,
                  outlineOffset: active ? '-1px' : undefined,
                }}
              >
                {/* 改动位置徽标 */}
                <div
                  className="mc-num flex items-start justify-center pt-3 text-[10px] font-semibold"
                  style={{ color: changed ? markerColor(row.kind) : 'transparent' }}
                  title={changed ? `第 ${row.changeNo} 处改动` : undefined}
                  aria-hidden={!changed}
                >
                  {changed ? row.changeNo : ''}
                </div>
                {/* 左半：修改前 */}
                <div
                  data-diff-side="before"
                  className="min-w-0 whitespace-pre-wrap break-words px-3 py-2"
                  style={{ ...BODY_TEXT_STYLE, ...cellStyle(row.kind, 'left') }}
                >
                  {row.left.length > 0 ? (
                    <DiffSegments segments={row.left} />
                  ) : (
                    <span style={{ color: MUTED }}>（此处新增）</span>
                  )}
                </div>
                {/* 右半：修改后（当前正文） */}
                <div
                  data-diff-side="after"
                  className="min-w-0 whitespace-pre-wrap break-words border-l px-3 py-2"
                  style={{
                    ...BODY_TEXT_STYLE,
                    borderColor: 'hsl(var(--border))',
                    ...cellStyle(row.kind, 'right'),
                  }}
                >
                  {row.right.length > 0 ? (
                    <DiffSegments segments={row.right} />
                  ) : (
                    <span style={{ color: MUTED }}>（此处删除）</span>
                  )}
                </div>
              </div>
            );
          })
        )}
      </div>

      {changeCount === 0 && (
        <div className="shrink-0 pt-2 text-xs" style={{ color: MUTED }}>
          修改前后正文一致。
        </div>
      )}
    </section>
  );
}
