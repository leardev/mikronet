import { useQueryClient } from '@tanstack/react-query';
import { mdiPause, mdiPlay } from '@mdi/js';
import { MdiIcon } from './MdiIcon';
import { Button } from './ui';
import { OverflowMenuItem, OverflowPortal } from './HeaderOverflow';
import { setLivePaused } from '../hooks/useLivePause';

/** Pauses and resumes a page's live updates. Resuming catches up at once. */
export function LivePauseButton({ paused, queryKeys }: { paused: boolean; queryKeys: string[] }) {
  const queryClient = useQueryClient();

  if (paused) {
    // Stays visible on mobile instead of hiding in the menu: a frozen page has to say so
    return (
      <Button
        size="small"
        title="Live updates are paused"
        onClick={() => {
          setLivePaused(false);
          for (const key of queryKeys) void queryClient.invalidateQueries({ queryKey: [key] });
        }}
      >
        <MdiIcon path={mdiPlay} size={14} /> Resume updates
      </Button>
    );
  }
  return (
    <OverflowPortal
      menu={<OverflowMenuItem icon={mdiPause} label="Pause updates" onClick={() => setLivePaused(true)} />}
      inline={
        <Button variant="secondary" size="small" title="Stop live updates while you read" onClick={() => setLivePaused(true)}>
          <MdiIcon path={mdiPause} size={14} /> Pause
        </Button>
      }
    />
  );
}
