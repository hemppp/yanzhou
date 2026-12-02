import { useCallback, useEffect, useMemo, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  ClipboardCopy,
  Download,
  ExternalLink,
  FileText,
  Package,
  RefreshCw,
  Send,
  Trash2,
} from 'lucide-react';
import {
  buildPackage,
  createRecord,
  deleteRecord,
  fetchPlatforms,
  fetchPreview,
  fetchRecords,
  type PackageData,
  type PlatformInfo,
  type PreviewData,
  type PreviewIssue,
  type PublishRecord,
} from './api';
import { copyText, downloadText, formatTime, safeFileName } from './text';

const STATUS_LABEL: Record<string, string> = {
  draft: '草稿',
  revised: '修订',
  final: '定稿',
  archived: '归档',
};

function StatusBadge({ status }: { status: string }) {
  const color =
    status === 'final'
      ? 'border-emerald-500/40 text-emerald-500'
      : status === 'archived'
        ? 'border-border text-muted-foreground'
        : 'border-amber-500/40 text-amber-500';
  return (
    <span className={`rounded border px-1.5 py-0.5 text-[10px] ${color}`}>
      {STATUS_LABEL[status] ?? status}
    </span>
  );
}

function IssueRow({ issue }: { issue: PreviewIssue }) {
  const error = issue.level === 'error';
  return (
    <li className={`flex items-start gap-2 text-xs ${error ? 'text-destructive' : 'text-amber-500'}`}>
      <AlertTriangle size={13} className="mt-0.5 shrink-0" />
      <span>{issue.message}</span>
    </li>
  );
}

export function PublishPanel() {
  const [platforms, setPlatforms] = useState<PlatformInfo[]>([]);
  const [platformId, setPlatformId] = useState('qidian');
  const [preview, setPreview] = useState<PreviewData | null>(null);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [records, setRecords] = useState<PublishRecord[]>([]);
  const [pkg, setPkg] = useState<PackageData | null>(null);
  const [note, setNote] = useState('');
  const [loading, setLoading] = useState(false);
  const [building, setBuilding] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const flash = useCallback((message: string) => {
    setNotice(message);
    window.setTimeout(() => setNotice((current) => (current === message ? null : current)), 2200);
  }, []);

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const [{ platforms: list, config }, data, recordList] = await Promise.all([
        fetchPlatforms(),
        fetchPreview(),
        fetchRecords(),
      ]);
      setPlatforms(list);
      setPlatformId((current) => config.defaultPlatform || current);
      setPreview(data);
      setRecords(recordList);
      setSelected(
        new Set(
          data.chapters
            .filter((ch) => ch.status !== 'archived' && ch.charCount > 0)
            .map((ch) => ch.id),
        ),
      );
      setPkg(null);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const platform = useMemo(
    () => platforms.find((p) => p.id === platformId),
    [platforms, platformId],
  );

  const toggle = (id: string) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
    setPkg(null);
  };

  const toggleAll = (checked: boolean) => {
    if (!preview) return;
    setSelected(
      checked
        ? new Set(preview.chapters.filter((ch) => ch.status !== 'archived').map((ch) => ch.id))
        : new Set(),
    );
    setPkg(null);
  };

  const handleBuild = async () => {
    if (!platform) return;
    setBuilding(true);
    setError(null);
    try {
      const data = await buildPackage({
        platform: platform.id,
        chapterIds: [...selected],
      });
      setPkg(data);
      flash(`已生成发布包：${data.stats.chapterCount} 章 / ${data.stats.totalChars} 字`);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBuilding(false);
    }
  };

  const handleMarkPublished = async () => {
    if (!platform || selected.size === 0) return;
    try {
      await createRecord({
        platform: platform.id,
        chapterIds: [...selected],
        ...(note.trim() ? { note: note.trim() } : {}),
      });
      setNote('');
      setRecords(await fetchRecords());
      flash(`已记录 ${selected.size} 章的发布进度`);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  };

  const openConsole = () => {
    const url = pkg?.platform.consoleUrl || platform?.consoleUrl;
    if (!url) {
      setError('这个平台还没有作者后台地址，可在设置里补充');
      return;
    }
    window.open(url, '_blank', 'noopener,noreferrer');
  };

  const selectedChapters = preview?.chapters.filter((ch) => selected.has(ch.id)) ?? [];
  const selectedChars = selectedChapters.reduce((n, ch) => n + ch.charCount, 0);

  return (
    <div className="mc-modal mc-scrollbar flex h-full flex-col gap-3 overflow-y-auto p-4">
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="mc-title flex items-center gap-2">
          <Send size={18} />
          发布中心
        </h2>
        <span className="text-xs text-muted-foreground">
          {preview?.project?.name ?? '未命名作品'}
        </span>
        <div className="ml-auto flex items-center gap-2">
          <select
            className="mc-hotbar-btn px-2 py-1 text-xs"
            value={platformId}
            onChange={(e) => {
              setPlatformId(e.target.value);
              setPkg(null);
            }}
          >
            {platforms.map((p) => (
              <option key={p.id} value={p.id}>
                {p.label}
              </option>
            ))}
          </select>
          <button
            className="mc-hotbar-btn flex items-center gap-1 px-2 py-1 text-xs"
            onClick={() => void load()}
            disabled={loading}
          >
            <RefreshCw size={13} className={loading ? 'animate-spin' : ''} />
            刷新
          </button>
          <button
            className="mc-hotbar-btn flex items-center gap-1 px-2 py-1 text-xs"
            onClick={openConsole}
          >
            <ExternalLink size={13} />
            作者后台
          </button>
        </div>
      </div>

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

      <div className="grid grid-cols-4 gap-2 text-center">
        {[
          ['章节', preview?.stats.chapterCount ?? 0],
          ['总字数', preview?.stats.totalChars ?? 0],
          ['错误', preview?.stats.errorCount ?? 0],
          ['提醒', preview?.stats.warnCount ?? 0],
        ].map(([label, value]) => (
          <div key={String(label)} className="rounded border border-border/60 px-2 py-1.5">
            <div className="text-[10px] text-muted-foreground">{label}</div>
            <div className="text-sm font-medium">{value}</div>
          </div>
        ))}
      </div>

      {preview && preview.issues.length > 0 && (
        <div className="rounded border border-border/60 p-2">
          <div className="mb-1 flex items-center gap-1 text-xs font-medium">
            <AlertTriangle size={13} />
            预检
          </div>
          <ul className="space-y-1">
            {preview.issues.map((issue, index) => (
              <IssueRow key={`${issue.code}-${issue.chapterId ?? index}`} issue={issue} />
            ))}
          </ul>
        </div>
      )}

      <div className="rounded border border-border/60">
        <div className="flex items-center gap-2 border-b border-border/60 px-2 py-1.5 text-xs">
          <FileText size={13} />
          章节
          <span className="text-muted-foreground">
            已选 {selected.size} 章 / {selectedChars} 字
          </span>
          <button className="ml-auto text-xs text-muted-foreground hover:text-foreground" onClick={() => toggleAll(true)}>
            全选
          </button>
          <button className="text-xs text-muted-foreground hover:text-foreground" onClick={() => toggleAll(false)}>
            清空
          </button>
        </div>
        <div className="mc-scrollbar max-h-64 overflow-y-auto">
          {(preview?.chapters ?? []).map((ch) => (
            <div key={ch.id} className="flex items-center gap-2 border-b border-border/40 px-2 py-1.5 text-xs last:border-b-0">
              <input
                type="checkbox"
                checked={selected.has(ch.id)}
                onChange={() => toggle(ch.id)}
                disabled={ch.status === 'archived'}
              />
              <span className="w-12 shrink-0 text-muted-foreground">#{ch.order}</span>
              <span className="min-w-0 flex-1 truncate">
                {ch.label && <span className="mr-1 text-[10px] text-muted-foreground">[{ch.label}]</span>}
                {ch.title}
              </span>
              <StatusBadge status={ch.status} />
              <span className="w-14 shrink-0 text-right text-muted-foreground">{ch.charCount} 字</span>
              <button
                className="text-muted-foreground hover:text-foreground"
                title="复制本章"
                onClick={() =>
                  void copyText(`${ch.title}\n\n${ch.text}`).then(() => flash(`已复制第 ${ch.order} 章`))
                }
              >
                <ClipboardCopy size={13} />
              </button>
            </div>
          ))}
          {(!preview || preview.chapters.length === 0) && (
            <div className="px-3 py-6 text-center text-xs text-muted-foreground">还没有章节</div>
          )}
        </div>
      </div>

      <div className="flex flex-wrap items-center gap-2">
        <button
          className="mc-hotbar-btn flex items-center gap-1 px-3 py-1.5 text-xs disabled:opacity-50"
          onClick={() => void handleBuild()}
          disabled={building || selected.size === 0}
        >
          <Package size={13} />
          {building ? '生成中…' : '生成发布包'}
        </button>
        <button
          className="mc-hotbar-btn flex items-center gap-1 px-3 py-1.5 text-xs disabled:opacity-50"
          onClick={() => void handleMarkPublished()}
          disabled={selected.size === 0}
        >
          <CheckCircle2 size={13} />
          标记已发布
        </button>
        <input
          className="mc-hotbar-btn min-w-40 flex-1 px-2 py-1.5 text-xs"
          placeholder="发布备注（可选，如平台书号）"
          value={note}
          onChange={(e) => setNote(e.target.value)}
        />
      </div>

      {pkg && (
        <div className="rounded border border-border/60 p-2">
          <div className="mb-2 flex flex-wrap items-center gap-2 text-xs">
            <span className="font-medium">
              {pkg.platform.label} 发布包
            </span>
            <span className="text-muted-foreground">
              {pkg.stats.chapterCount} 章 / {pkg.stats.totalChars} 字
            </span>
            <div className="ml-auto flex flex-wrap gap-2">
              <button
                className="mc-hotbar-btn flex items-center gap-1 px-2 py-1"
                onClick={() => void copyText(pkg.bookInfo).then(() => flash('已复制发布信息'))}
              >
                <ClipboardCopy size={12} />
                发布信息
              </button>
              <button
                className="mc-hotbar-btn flex items-center gap-1 px-2 py-1"
                onClick={() => void copyText(pkg.checklist).then(() => flash('已复制发布清单'))}
              >
                <ClipboardCopy size={12} />
                清单
              </button>
              <button
                className="mc-hotbar-btn flex items-center gap-1 px-2 py-1"
                onClick={() => void copyText(pkg.fullText).then(() => flash('已复制整本正文'))}
              >
                <ClipboardCopy size={12} />
                整本
              </button>
              <button
                className="mc-hotbar-btn flex items-center gap-1 px-2 py-1"
                onClick={() =>
                  downloadText(
                    `${safeFileName(preview?.project?.name ?? '小说')}-${safeFileName(pkg.platform.label)}-发布包.txt`,
                    pkg.fullText,
                  )
                }
              >
                <Download size={12} />
                下载 TXT
              </button>
            </div>
          </div>
          <div className="mc-scrollbar max-h-48 space-y-1 overflow-y-auto">
            {pkg.chapters.map((ch) => (
              <div key={ch.id} className="flex items-center gap-2 text-xs">
                <span className="w-12 shrink-0 text-muted-foreground">#{ch.order}</span>
                <span className="min-w-0 flex-1 truncate">{ch.title}</span>
                <span className="text-muted-foreground">{ch.charCount} 字</span>
                <button
                  className="text-muted-foreground hover:text-foreground"
                  onClick={() => void copyText(`${ch.title}\n\n${ch.text}`).then(() => flash(`已复制第 ${ch.order} 章`))}
                >
                  <ClipboardCopy size={12} />
                </button>
              </div>
            ))}
          </div>
          <p className="mt-2 text-[11px] text-muted-foreground">{pkg.platform.notes}</p>
        </div>
      )}

      <div className="rounded border border-border/60">
        <div className="border-b border-border/60 px-2 py-1.5 text-xs font-medium">发布记录</div>
        <div className="mc-scrollbar max-h-40 overflow-y-auto">
          {records.map((record) => {
            const label = platforms.find((p) => p.id === record.platform)?.label ?? record.platform;
            return (
              <div key={record.id} className="flex items-center gap-2 border-b border-border/40 px-2 py-1.5 text-xs last:border-b-0">
                <span className="w-28 shrink-0 text-muted-foreground">{formatTime(record.at)}</span>
                <span className="w-24 shrink-0 truncate">{label}</span>
                <span className="min-w-0 flex-1 truncate">
                  {record.chapters.length} 章
                  {record.chapters.length > 0
                    ? `：${record.chapters.map((c) => c.title).join('、')}`
                    : ''}
                </span>
                {record.note && <span className="max-w-32 truncate text-muted-foreground">{record.note}</span>}
                <button
                  className="text-muted-foreground hover:text-destructive"
                  onClick={() =>
                    void deleteRecord(record.id).then(async () => {
                      setRecords(await fetchRecords());
                      flash('已删除记录');
                    })
                  }
                >
                  <Trash2 size={12} />
                </button>
              </div>
            );
          })}
          {records.length === 0 && (
            <div className="px-3 py-4 text-center text-xs text-muted-foreground">还没有发布记录</div>
          )}
        </div>
      </div>
    </div>
  );
}
