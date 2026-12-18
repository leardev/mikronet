import { Link, useNavigate } from 'react-router';
import { mdiCheckCircle, mdiChevronRight } from '@mdi/js';
import type { DeviceDto, InsightTab, Issue } from '../../../api';
import { Button, Card, Notice, Skeleton, formatDeviceType } from '../../ui';
import { MdiIcon } from '../../MdiIcon';
import { formatBytes, formatUptime, formatPercent } from '../../../utils';
import {
  AREA_LABEL, connectionState, errorCopy, formatDate, formatDateTime, isRouterOs, issueTarget, severityText, STATE_META,
} from '../deviceInsights';
import { DetailGrid, Fingerprint, LiveTimeAgo, StateBadge, useIsAdmin } from '../shared';
import styles from '../device.module.css';
import ov from './OverviewTab.module.css';

const AREA_ROWS: { tab: InsightTab; label: string; noun: (n: number) => string }[] = [
  { tab: 'health', label: 'Health', noun: n => `${n} sensor${n === 1 ? '' : 's'}` },
  { tab: 'ports', label: 'Ports', noun: n => `${n} interface${n === 1 ? '' : 's'}` },
  { tab: 'vpn', label: 'VPN', noun: n => `${n} peer${n === 1 ? '' : 's'} and sessions` },
  { tab: 'routing', label: 'Routing', noun: n => `${n} BGP session${n === 1 ? '' : 's'} and OSPF neighbors` },
  { tab: 'queues', label: 'Queues', noun: n => `${n} queue${n === 1 ? '' : 's'}` },
  { tab: 'firewall', label: 'Firewall', noun: n => `${n} filter rule${n === 1 ? '' : 's'}` },
];

function areaStatusText(d: DeviceDto, tab: InsightTab, issues: Issue[]): string {
  const a = d.areas[tab];
  const n = d.areaCounts?.[tab] ?? 0;
  const row = AREA_ROWS.find(r => r.tab === tab)!;
  switch (a) {
    case 'not_configured': return tab === 'health' ? 'No hardware sensors' : 'Not configured on this router';
    case 'not_collected': return 'Not collected for switches';
    case 'unsupported': return `Not available for ${formatDeviceType(d.deviceType)}`;
    case 'waiting': return 'Waiting for first reading';
    case 'unavailable': return 'Couldn\'t read';
    default: {
      const tabIssues = issues.filter(i => i.tab === tab);
      const crit = tabIssues.filter(i => i.severity === 'critical').length;
      const warn = tabIssues.length - crit;
      const parts = [crit && `${crit} critical`, warn && `${warn} warning${warn === 1 ? '' : 's'}`].filter(Boolean);
      return `${parts.length ? `${parts.join(', ')} · ` : ''}${row.noun(n)}`;
    }
  }
}

export function OverviewTab({ device: d, issues: loadedIssues, onReviewCert }: {
  device: DeviceDto;
  /** Undefined while the list is loading — not the same as "no issues" */
  issues: Issue[] | undefined;
  onReviewCert: () => void;
}) {
  const isAdmin = useIsAdmin();
  const issues = loadedIssues ?? [];
  const issuesLoading = loadedIssues === undefined && d.insightsState === 'ok';
  const navigate = useNavigate();
  const routerOs = isRouterOs(d.deviceType);
  const conn = connectionState(d);
  const memory = d.memoryUsed != null && d.memoryTotal ? `${formatBytes(d.memoryUsed)} / ${formatBytes(d.memoryTotal)}` : '—';

  return (
    <div className={ov.grid}>
      {routerOs ? (
        <Card title={issuesLoading ? 'Issues' : `Issues (${d.insightsState === 'ok' ? issues.length : 0})`}>
          {issuesLoading ? (
            <Skeleton height={36} />
          ) : d.insightsState === 'stale' ? (
            <p className={styles.secondary}>Issues aren't checked while the device is offline or its data is out of date.</p>
          ) : issues.length === 0 ? (
            <p className={ov.noIssues}><MdiIcon path={mdiCheckCircle} size={16} /> No issues</p>
          ) : (
            <div className={styles.list}>
              {issues.map(i => {
                const target = issueTarget(i, 'overview');
                const body = (
                  <>
                    <StateBadge state={i.severity} iconOnly />
                    <span className={styles.listMain}>
                      <span className={styles.listTitle}>{AREA_LABEL[i.area]} · {i.title}</span>
                      <span className={styles.listMeta}>{severityText(i.severity)} · since {formatDateTime(i.since)}</span>
                    </span>
                  </>
                );
                // Network issues are about this page: nothing to open, unless clients can be shown
                return target ? (
                  <Link key={i.id} to={target.to} className={styles.listRow}>
                    {body}
                    <span className={styles.listEnd}>{target.label} <MdiIcon path={mdiChevronRight} size={14} /></span>
                  </Link>
                ) : <div key={i.id} className={styles.listRow}>{body}</div>;
              })}
            </div>
          )}
        </Card>
      ) : (
        <Card title="Insights">
          <p className={styles.secondary}>MikroNet reads health, ports, VPN, routing, queues and firewall counters from RouterOS devices only.</p>
        </Card>
      )}

      <Card title="Device">
        <DetailGrid items={[
          ['Host', <span className="mono">{d.host || '—'}</span>],
          ['Port', d.port || '—'],
          ['Type', formatDeviceType(d.deviceType)],
          ['Serial', d.serialNumber ?? '—'],
          ['MAC', <span className="mono">{d.macAddress ?? '—'}</span>],
          ['Uptime', formatUptime(d.uptimeSeconds)],
          ['CPU', formatPercent(d.cpuUsage)],
          ['Memory', memory],
          ['Last seen', d.lastSeenAt ? <LiveTimeAgo iso={d.lastSeenAt} /> : '—'],
          ['Polling', d.pollingIntervalSeconds ? `every ${d.pollingIntervalSeconds} s` : '—'],
        ]} />
      </Card>

      {routerOs && (
        <div className={ov.wide}>
          <Card title="Connection">
            <ConnectionDetails device={d} isAdmin={isAdmin} onReviewCert={onReviewCert} onEdit={(tls) => navigate(`/devices?edit=${d.id}${tls ? '&tls=1' : ''}`)} conn={conn} />
          </Card>
        </div>
      )}

      {routerOs && (
        <div className={ov.wide}>
          <Card title="Collected data">
            {d.deviceType === 'RouterOsSwitch' && (
              <Notice tone="info" className={ov.switchNotice} actions={isAdmin ? <Button variant="secondary" size="small" onClick={() => navigate(`/devices?edit=${d.id}`)}>Edit device</Button> : undefined}>
                VPN, routing, queues and firewall aren't collected for devices added as Switch. Change Mode to Router in the device settings to collect them.
              </Notice>
            )}
            <table className={`${styles.table} ${ov.areas}`} aria-label="Collected data">
              <thead>
                <tr><th>Area</th><th>Status</th><th className={styles.hideMobile}>Updated</th></tr>
              </thead>
              <tbody>
                {AREA_ROWS.map(r => (
                  <tr key={r.tab}>
                    <td><Link to={`/devices/${d.id}?tab=${r.tab}`} className={styles.nameLink}>{r.label}</Link></td>
                    <td className={ov.statusCell}>
                      {areaStatusText(d, r.tab, issues)}
                      <span className={`${styles.phoneOnly} ${styles.muted} ${styles.small}`}> · {d.areaUpdatedAt?.[r.tab] ? <LiveTimeAgo iso={d.areaUpdatedAt[r.tab]} /> : '—'}</span>
                    </td>
                    <td className={`${styles.hideMobile} ${styles.secondary}`}>{d.areaUpdatedAt?.[r.tab] ? <LiveTimeAgo iso={d.areaUpdatedAt[r.tab]} /> : '—'}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </Card>
        </div>
      )}
    </div>
  );
}

function ConnectionDetails({ device: d, isAdmin, conn, onReviewCert, onEdit }: {
  device: DeviceDto;
  isAdmin: boolean;
  conn: ReturnType<typeof connectionState>;
  onReviewCert: () => void;
  onEdit: (tls: boolean) => void;
}) {
  if (conn === 'plaintext') {
    return (
      <Notice
        tone="warning"
        title="Unencrypted connection"
        actions={isAdmin ? <Button size="small" onClick={() => onEdit(true)}>Switch to encrypted</Button> : undefined}
      >
        MikroNet talks to this router over the plain API (port {d.port}). The password and all data cross the network unencrypted.
      </Notice>
    );
  }
  if (conn === 'cert_changed') {
    return (
      <Notice
        tone="error"
        title="Certificate changed: polling stopped"
        actions={isAdmin ? <Button size="small" onClick={onReviewCert}>Review certificate</Button> : undefined}
      >
        This router presented a different certificate than the one MikroNet trusts. No data is collected until an administrator reviews it.
        {!isAdmin && ' Ask an administrator to review the new certificate.'}
      </Notice>
    );
  }
  if (conn === 'tls_error') {
    const c = errorCopy(d.lastErrorKind, { host: d.host, port: d.port, useTls: true });
    return (
      <Notice tone="error" title={c.title} actions={isAdmin ? <Button variant="secondary" size="small" onClick={() => onEdit(false)}>Edit connection</Button> : undefined}>
        {c.body}
      </Notice>
    );
  }
  const m = STATE_META.normal;
  return (
    <div className={ov.conn}>
      <div className={ov.connLine}>
        <MdiIcon path={m.icon} size={16} className={ov.connIcon} />
        {conn === 'tls_ca' ? (
          <span>Encrypted (API-SSL){d.tlsVersion ? ` · ${d.tlsVersion}` : ''} · verified with your CA certificate</span>
        ) : d.tlsFingerprint ? (
          <span>Encrypted (API-SSL){d.tlsVersion ? ` · ${d.tlsVersion}` : ''} · Certificate pinned {formatDate(d.tlsPinnedAt)}{d.tlsPinnedBy === 'user' ? ' (confirmed)' : ''}</span>
        ) : (
          <span>Encrypted (API-SSL) · pinned on first connection</span>
        )}
      </div>
      {d.tlsPinnedBy === 'auto' && d.tlsFingerprint && (
        <p className={styles.secondary}>Pinned automatically on first connection, {formatDate(d.tlsPinnedAt)}. Compare it with the router to be sure: <code>/certificate print detail</code></p>
      )}
      {d.tlsFingerprint && <Fingerprint hex={d.tlsFingerprint} />}
      {isAdmin && <div><Button variant="secondary" size="small" onClick={() => onEdit(false)}>Edit connection</Button></div>}
    </div>
  );
}
