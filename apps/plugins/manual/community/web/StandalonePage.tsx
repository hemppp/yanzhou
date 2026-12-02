import { CommunityRoom } from './CommunityRoom';

/** 独立入口 /community：局域网其他设备可直接打开，无需进入项目 */
export function CommunityStandalonePage() {
  return (
    <div className="min-h-screen bg-background p-4 text-foreground">
      <div className="mx-auto h-[calc(100vh-2rem)] max-w-3xl overflow-hidden rounded-lg border border-border/60 bg-card">
        <CommunityRoom />
      </div>
    </div>
  );
}
