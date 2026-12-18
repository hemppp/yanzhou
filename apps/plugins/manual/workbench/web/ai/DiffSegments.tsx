// 双页对比里的单段渲染：删除（左页）红底删除线，新增（右页）绿底。
// 提案确认框（ChapterProposalDialog）与章节「修改对比」弹窗（ChapterDiffDialog）共用。
import type { DiffSegment } from './textDiff';

export function DiffSegments({ segments }: { segments: DiffSegment[] }) {
  return (
    <>
      {segments.map((seg, i) => {
        if (seg.kind === 'equal') return <span key={i}>{seg.text}</span>;
        if (seg.kind === 'del') {
          return (
            <span
              key={i}
              style={{
                background: 'hsl(var(--destructive) / 0.16)',
                color: 'hsl(var(--destructive))',
                textDecoration: 'line-through',
                textDecorationColor: 'hsl(var(--destructive) / 0.55)',
                borderRadius: 3,
              }}
            >
              {seg.text}
            </span>
          );
        }
        return (
          <span
            key={i}
            style={{
              background: 'hsl(var(--state-done, 142 71% 45%) / 0.22)',
              borderRadius: 3,
              boxShadow: 'inset 0 -1px 0 hsl(var(--state-done, 142 71% 45%) / 0.5)',
            }}
          >
            {seg.text}
          </span>
        );
      })}
    </>
  );
}
