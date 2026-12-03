/* eslint-disable react-refresh/only-export-components */
import { useQuery } from '@tanstack/react-query';
import { Link } from 'react-router';
import { ReferenceLine } from 'recharts';
import { api, type ConfigChange, type ConfigChangeSet } from '../api';
import { StatusBadge, type BadgeVariant } from './ui';
import { pollIntervalFor } from './TimeRangeSelector';
import { formatDateTime } from './device/deviceInsights';
import styles from './ConfigChanges.module.css';

const KIND: Record<ConfigChange['kind'], { label: string; variant: BadgeVariant }> = {
  added: { label: 'Added', variant: 'success' },
  removed: { label: 'Removed', variant: 'error' },
  changed: { label: 'Changed', variant: 'info' },
  moved: { label: 'Moved', variant: 'muted' },
};

/** Change sets, newest first, each with what was added, removed and changed. */
export function ConfigChangeList({ sets, showDevice }: { sets: ConfigChangeSet[]; showDevice?: boolean }) {
  return (
    <ul className={styles.sets}>
      {sets.map(s => (
        <li key={s.id} className={styles.set}>
          <div className={styles.setHead}>
            {showDevice && <Link to={`/devices/${s.deviceId}?tab=changes`}>{s.deviceName}</Link>}
            <span className={styles.when}>Between {formatDateTime(s.after)} and {formatDateTime(s.detectedAt)}</span>
          </div>
          <ul className={styles.changes}>
            {s.changes.map((c, i) => (
              <li key={i}>
                <details>
                  <summary className={styles.summary}>
                    <StatusBadge status={KIND[c.kind].label} variant={KIND[c.kind].variant} />
                    <span className={styles.menu}>{c.menu}</span>
                    <span className={styles.item}>{c.item}</span>
                  </summary>
                  {c.fields.length > 0 && (
                    <dl className={styles.fields}>
                      {c.fields.map(f => (
                        <div key={f.name} className={styles.field}>
                          <dt>{f.name}</dt>
                          <dd className="mono">
                            {f.from !== null && <del>{f.from}</del>}
                            {f.from !== null && f.to !== null && ' → '}
                            {f.to !== null && <ins>{f.to}</ins>}
                          </dd>
                        </div>
                      ))}
                    </dl>
                  )}
                </details>
              </li>
            ))}
          </ul>
          {s.changeCount > s.changes.length && <p className={styles.when}>and {s.changeCount - s.changes.length} more</p>}
        </li>
      ))}
    </ul>
  );
}

/** Dashed vertical lines where the router configuration changed, for charts with a numeric time axis. */
export function useConfigChangeMarkers(hours: number) {
  const { data } = useQuery({
    queryKey: ['config-changes', hours],
    queryFn: () => api.getConfigChanges(hours),
    refetchInterval: Math.max(60_000, pollIntervalFor(hours)),
  });
  return (data ?? []).map(s => (
    <ReferenceLine
      key={`config-${s.id}`}
      x={Date.parse(s.detectedAt)}
      stroke="var(--color-warning)"
      strokeDasharray="2 3"
      ifOverflow="hidden"
    />
  ));
}

/** Explains the dashed lines; nothing while there are none. */
export function ConfigMarkerLegend({ count }: { count: number }) {
  if (count === 0) return null;
  return (
    <span className={styles.legend}>
      <span className={styles.legendLine} aria-hidden="true" />
      Router configuration changed
    </span>
  );
}
