import { useEffect, useState } from 'react';
import { useWorkspace } from '@/context/WorkspaceContext';
import { isLocalDesktopOrigin } from '@/lib/lanApi';
import { ActivityLogSheet } from './ActivityLogSheet';
import { CommitReviewSheet } from './CommitReviewSheet';
import { ProjectBuildSheet } from './ProjectBuildSheet';
import { QuotaOverviewSheet } from './QuotaOverviewSheet';
import { RecallQuickSheet } from './RecallQuickSheet';
import { SchedulesSheet } from './SchedulesSheet';

export type AppPanel = 'schedules' | 'activity' | 'brain' | 'recall' | 'quota' | 'build' | 'reviews';

const EVENT = 'onebrain:open-panel';

/** Open a group panel from anywhere (title bar, sidebar, shortcuts). */
export function openAppPanel(panel: AppPanel) {
  window.dispatchEvent(new CustomEvent<AppPanel>(EVENT, { detail: panel }));
}

/** Renders whichever group panel was asked for, for the current group. */
export function AppPanels() {
  const { activeSessionId } = useWorkspace();
  const [panel, setPanel] = useState<AppPanel | null>(null);

  useEffect(() => {
    // 'brain' is a page; the app shell opens it, this host shows modal sheets.
    const open = (event: Event) => {
      const next = (event as CustomEvent<AppPanel>).detail;
      if (next !== 'brain') setPanel(next);
    };
    window.addEventListener(EVENT, open);
    return () => window.removeEventListener(EVENT, open);
  }, []);

  // Esc closes the panel, as in any desktop app.
  useEffect(() => {
    if (!panel) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setPanel(null);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [panel]);

  if (!panel || !activeSessionId) return null;
  const close = () => setPanel(null);
  if (panel === 'schedules') return <SchedulesSheet key={activeSessionId} sessionId={activeSessionId} onClose={close} />;
  if (panel === 'activity') return <ActivityLogSheet sessionId={activeSessionId} onClose={close} />;
  if (panel === 'quota') return <QuotaOverviewSheet sessionId={activeSessionId} onClose={close} />;
  if (panel === 'reviews') return <CommitReviewSheet key={activeSessionId} sessionId={activeSessionId} onClose={close} />;
  // Packaging runs a command on the Mac, so paired devices do not get it.
  if (panel === 'build') return isLocalDesktopOrigin() ? <ProjectBuildSheet sessionId={activeSessionId} onClose={close} /> : null;
  return (
    <RecallQuickSheet
      sessionId={activeSessionId}
      onClose={close}
      onOpenFullBrain={() => openAppPanel('brain')}
    />
  );
}
