import { useMemo, useState } from 'react';
import { Link } from 'react-router';
import { useQuery } from '@tanstack/react-query';
import { mdiCheckCircle, mdiChevronRight } from '@mdi/js';
import { api } from '../api';
import { Card, FilterChip, SkeletonChart } from './ui';
import { MdiIcon } from './MdiIcon';
import { AREA_CATEGORY, issueTarget, severityText } from './device/deviceInsights';
import { StateBadge, formatAgo } from './device/shared';
import styles from './device/device.module.css';
import own from './DeviceIssuesCard.module.css';

type Category = 'All' | 'Hardware' | 'Ports' | 'VPN' | 'Routing' | 'Network';
const CATEGORIES: Category[] = ['All', 'Hardware', 'Ports', 'VPN', 'Routing', 'Network'];

/** Every open issue of the RouterOS fleet in one card, worst and newest first (§2.11). */
export function DeviceIssuesCard() {
  const { data, isLoading, error } = useQuery({ queryKey: ['issues'], queryFn: api.getFleetIssues, refetchInterval: 30_000 });
  const [cat, setCat] = useState<Category>('All');
  const [showAll, setShowAll] = useState(false);

  const counts = useMemo(() => {
    const c: Record<Category, number> = { All: 0, Hardware: 0, Ports: 0, VPN: 0, Routing: 0, Network: 0 };
    for (const i of data?.issues ?? []) { c.All++; c[AREA_CATEGORY[i.area]]++; }
    return c;
  }, [data]);

  if (isLoading) return <Card title="Device Issues"><SkeletonChart height={120} /></Card>;
  if (error && !data) return <Card title="Device Issues"><p className={styles.secondary}>Couldn't load device issues.</p></Card>;
  if (!data || data.routerOsDevices === 0) return null;

  const list = data.issues.filter(i => cat === 'All' || AREA_CATEGORY[i.area] === cat);
  const shown = showAll ? list : list.slice(0, 5);

  return (
    <Card title="Device Issues" actions={<span className={own.count}>{data.routerOsDevices} RouterOS devices</span>}>
      {data.issues.length === 0 ? (
        <p className={own.allClear}><MdiIcon path={mdiCheckCircle} size={16} /> No issues on {data.routerOsDevices} RouterOS devices.</p>
      ) : <>
        <div className={styles.chips} role="group" aria-label="Filter issues">
          {CATEGORIES.filter(c => c === 'All' || counts[c] > 0).map(c => (
            <FilterChip key={c} active={cat === c} onClick={() => { setCat(c); setShowAll(false); }}>{c} {counts[c]}</FilterChip>
          ))}
        </div>
        <div className={`${styles.list} ${own.list}`}>
          {shown.map(i => (
            <Link key={i.id} to={issueTarget(i).to} className={styles.listRow}>
              <StateBadge state={i.severity} iconOnly />
              <span className={styles.listMain}>
                <span className={own.rowTop}>
                  <span className={own.device}>{i.deviceName}</span>
                  <span className={own.title}>{AREA_CATEGORY[i.area]} · {i.title}</span>
                </span>
                <span className={`${styles.listMeta} ${styles.phoneOnly}`}>{severityText(i.severity)} · {formatAgo(i.since).replace(' ago', '')}</span>
              </span>
              <span className={styles.listEnd}>
                <span className={styles.hideMobile}>{severityText(i.severity)} · {formatAgo(i.since).replace(' ago', '')}</span>
                <MdiIcon path={mdiChevronRight} size={14} />
              </span>
            </Link>
          ))}
        </div>
        {!showAll && list.length > 5 && (
          <div className={own.more}><button type="button" className={styles.linkButton} onClick={() => setShowAll(true)}>Show all {list.length} issues</button></div>
        )}
      </>}
      {data.offlineNotChecked > 0 && (
        <p className={own.footer}>
          <Link to="/devices?filter=offline">{data.offlineNotChecked} offline device{data.offlineNotChecked === 1 ? '' : 's'} not checked.</Link>
        </p>
      )}
    </Card>
  );
}
