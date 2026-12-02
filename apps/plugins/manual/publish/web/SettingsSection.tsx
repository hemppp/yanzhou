import { useEffect, useState } from 'react';
import { Save, Send } from 'lucide-react';
import { fetchConfig, fetchPlatforms, saveConfig, type PlatformInfo, type PublishConfig } from './api';

export function PublishSettingsSection() {
  const [platforms, setPlatforms] = useState<PlatformInfo[]>([]);
  const [config, setConfig] = useState<PublishConfig>({});
  const [consoleUrls, setConsoleUrls] = useState<Record<string, string>>({});
  const [saving, setSaving] = useState(false);
  const [message, setMessage] = useState<string | null>(null);

  useEffect(() => {
    void (async () => {
      try {
        const [{ platforms: list }, cfg] = await Promise.all([fetchPlatforms(), fetchConfig()]);
        setPlatforms(list);
        setConfig(cfg);
        setConsoleUrls(cfg.consoleUrls ?? {});
      } catch (e) {
        setMessage(e instanceof Error ? e.message : String(e));
      }
    })();
  }, []);

  const handleSave = async () => {
    setSaving(true);
    setMessage(null);
    try {
      const next = await saveConfig({
        defaultPlatform: config.defaultPlatform ?? '',
        penNameOverride: config.penNameOverride ?? '',
        consoleUrls,
      });
      setConfig(next);
      setConsoleUrls(next.consoleUrls ?? {});
      setMessage('已保存');
    } catch (e) {
      setMessage(e instanceof Error ? e.message : String(e));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="space-y-4">
      <div className="flex items-center gap-2 text-sm font-medium">
        <Send size={15} />
        发布中心
      </div>

      <div className="grid gap-3 sm:grid-cols-2">
        <label className="space-y-1 text-xs">
          <span className="text-muted-foreground">默认平台</span>
          <select
            className="mc-hotbar-btn w-full px-2 py-1.5"
            value={config.defaultPlatform ?? ''}
            onChange={(e) => setConfig((c) => ({ ...c, defaultPlatform: e.target.value }))}
          >
            <option value="">（不指定）</option>
            {platforms.map((p) => (
              <option key={p.id} value={p.id}>
                {p.label}
              </option>
            ))}
          </select>
        </label>

        <label className="space-y-1 text-xs">
          <span className="text-muted-foreground">笔名覆盖（留空则用项目笔名）</span>
          <input
            className="mc-hotbar-btn w-full px-2 py-1.5"
            value={config.penNameOverride ?? ''}
            onChange={(e) => setConfig((c) => ({ ...c, penNameOverride: e.target.value }))}
            placeholder="例如：砚舟"
          />
        </label>
      </div>

      <div className="space-y-2">
        <div className="text-xs text-muted-foreground">作者后台地址覆盖（留空使用默认）</div>
        {platforms.map((p) => (
          <label key={p.id} className="grid items-center gap-2 text-xs sm:grid-cols-[8rem_1fr]">
            <span className="truncate">{p.label}</span>
            <input
              className="mc-hotbar-btn w-full px-2 py-1.5"
              value={consoleUrls[p.id] ?? ''}
              onChange={(e) =>
                setConsoleUrls((urls) => ({ ...urls, [p.id]: e.target.value }))
              }
              placeholder={p.consoleUrl || 'https://…'}
            />
          </label>
        ))}
      </div>

      <div className="flex items-center gap-3">
        <button
          className="mc-hotbar-btn flex items-center gap-1 px-3 py-1.5 text-xs disabled:opacity-50"
          onClick={() => void handleSave()}
          disabled={saving}
        >
          <Save size={13} />
          {saving ? '保存中…' : '保存'}
        </button>
        {message && <span className="text-xs text-muted-foreground">{message}</span>}
      </div>
    </div>
  );
}
