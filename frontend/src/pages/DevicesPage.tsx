import { useMemo, useState } from 'react';
import { Link, useNavigate } from 'react-router';
import { useQuery } from '@tanstack/react-query';
import { mdiServerNetwork, mdiMagnify, mdiCloseCircle, mdiAlert, mdiLockOpenVariant, mdiPencil, mdiDelete } from '@mdi/js';
import { api, type DeviceDto } from '../api';
import { Card, Button, IconButton, EmptyState, SearchInput, FilterChip, SkeletonTable, StatusBadge, DeviceTypeIcon } from '../components/ui';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { SortableHeader } from '../components/SortableHeader';
import { MdiIcon } from '../components/MdiIcon';
import { useUrlState } from '../hooks/useUrlState';
import { formatPercent, formatUptime, compareSortValues } from '../utils';
import {
  CONNECTION_META, SEVERITY_RANK, connectionState, issuesCell, isRouterOs,
} from '../components/device/deviceInsights';
import { useIsAdmin } from '../components/device/shared';
import { ConnectionCell, IssuesCell } from '../components/device/DeviceCells';
import { DeviceManagementProvider, useDeviceManagement } from '../components/device/DeviceManagement';
import { useIsMobile } from '../hooks/useIsMobile';
import { MobileList, MobileListRow, MobileSortBar, Facts } from '../components/MobileList';
import styles from '../components/device/device.module.css';

type SortKey = 'status' | 'name' | 'issues' | 'connection' | 'host' | 'model' | 'firmware' | 'cpu' | 'uptime';
type Filter = 'all' | 'issues' | 'unencrypted' | 'offline';

function sortValue(d: DeviceDto, key: SortKey): string | number {
  switch (key) {
    case 'status': return d.status;
    case 'name': return d.name.toLowerCase();
    case 'issues': return SEVERITY_RANK[issuesCell(d)] * 100 - Math.min(99, d.issues.count);
    case 'connection': return CONNECTION_META[connectionState(d)].sort;
    case 'host': return d.host;
    case 'model': return (d.model ?? '').toLowerCase();
    case 'firmware': return d.firmwareVersion ?? '';
    case 'cpu': return d.cpuUsage ?? -1;
    case 'uptime': return d.uptimeSeconds ?? -1;
  }
}

const isUnencrypted = (d: DeviceDto) => isRouterOs(d.deviceType) && ['plaintext', 'cert_changed', 'tls_error'].includes(connectionState(d));
const hasIssues = (d: DeviceDto) => d.issues.worst !== null && d.insightsState === 'ok';

const MOBILE_SORT_OPTIONS: readonly { id: SortKey; label: string }[] = [
  { id: 'issues', label: 'Issues' },
  { id: 'name', label: 'Name' },
  { id: 'status', label: 'Status' },
  { id: 'connection', label: 'Connection' },
  { id: 'host', label: 'IP' },
  { id: 'cpu', label: 'CPU' },
  { id: 'uptime', label: 'Uptime' },
];

/** Devices with their issues and connection security; admins also add, edit and delete them here. */
export function DevicesPage() {
  const isAdmin = useIsAdmin();
  return isAdmin ? <DeviceManagementProvider><DevicesView /></DeviceManagementProvider> : <DevicesView />;
}

function DevicesView() {
  const manage = useDeviceManagement();
  const isMobile = useIsMobile();
  const navigate = useNavigate();
  const { data: devices, isLoading, error, refetch } = useQuery({ queryKey: ['devices'], queryFn: api.getDevices, refetchInterval: 5_000 });
  const [filter, setFilter] = useUrlState<Filter>('filter', 'all');
  const [search, setSearch] = useState('');
  const [sortKey, setSortKey] = useState<SortKey>('issues');
  const [sortDir, setSortDir] = useState<'asc' | 'desc'>('asc');

  const counts = useMemo(() => ({
    all: devices?.length ?? 0,
    issues: devices?.filter(hasIssues).length ?? 0,
    unencrypted: devices?.filter(isUnencrypted).length ?? 0,
    offline: devices?.filter(d => d.status !== 'Online').length ?? 0,
  }), [devices]);

  const rows = useMemo(() => {
    if (!devices) return [];
    const q = search.trim().toLowerCase();
    return devices
      .filter(d => filter === 'issues' ? hasIssues(d) : filter === 'unencrypted' ? isUnencrypted(d) : filter === 'offline' ? d.status !== 'Online' : true)
      .filter(d => !q || [d.name, d.host, d.model ?? '', d.firmwareVersion ?? ''].some(v => v.toLowerCase().includes(q)))
      .sort((a, b) => compareSortValues(sortValue(a, sortKey), sortValue(b, sortKey), sortDir) || a.name.localeCompare(b.name));
  }, [devices, filter, search, sortKey, sortDir]);

  function toggleSort(key: SortKey) {
    if (sortKey === key) setSortDir(d => (d === 'asc' ? 'desc' : 'asc'));
    else { setSortKey(key); setSortDir('asc'); }
  }

  const header = (label: string, id: SortKey, className?: string, align?: 'right') => (
    <SortableHeader label={label} sortId={id} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} className={className} align={align} />
  );

  const activeFilter = filter ?? 'all';

  return (
    <div className={styles.page}>
      <PageHeader title="Devices" icon={mdiServerNetwork} subtitle="Devices, issues and connection security">
        <SearchInput value={search} onChange={setSearch} placeholder="Search devices…" aria-label="Search devices" />
        <RefreshButton queryKeys={['devices']} />
        {manage?.addButton}
      </PageHeader>

      {manage?.notices}

      {devices && devices.length > 0 && (
        <div className={styles.chips} role="group" aria-label="Filter devices">
          <FilterChip active={activeFilter === 'all'} onClick={() => setFilter('all')}>All {counts.all}</FilterChip>
          {counts.issues > 0 && (
            <FilterChip active={activeFilter === 'issues'} onClick={() => setFilter('issues')}><MdiIcon path={mdiAlert} size={12} /> Has issues {counts.issues}</FilterChip>
          )}
          {counts.unencrypted > 0 && (
            <FilterChip active={activeFilter === 'unencrypted'} onClick={() => setFilter('unencrypted')}><MdiIcon path={mdiLockOpenVariant} size={12} /> Unencrypted {counts.unencrypted}</FilterChip>
          )}
          {activeFilter === 'offline' && <FilterChip active onClick={() => setFilter('offline')}>Offline {counts.offline}</FilterChip>}
        </div>
      )}

      <Card>
        {isLoading ? (
          <SkeletonTable cols={9} rows={4} />
        ) : error && !devices ? (
          <EmptyState icon={<MdiIcon path={mdiCloseCircle} size={24} />} title="Couldn't load devices" description={error instanceof Error ? error.message : undefined}>
            <Button variant="secondary" size="small" onClick={() => refetch()}>Try again</Button>
          </EmptyState>
        ) : !devices || devices.length === 0 ? (
          <EmptyState icon={<MdiIcon path={mdiServerNetwork} size={24} />} title="No devices yet" description="Add a RouterOS, SwitchOS or TP-Link device, or connect a UniFi controller.">
            {manage?.addButton}
          </EmptyState>
        ) : rows.length === 0 ? (
          <EmptyState icon={<MdiIcon path={mdiMagnify} size={24} />} title="No devices match" description="Try another search or filter.">
            <Button variant="secondary" size="small" onClick={() => { setSearch(''); setFilter('all'); }}>Show all</Button>
          </EmptyState>
        ) : isMobile ? (
          <>
            <MobileSortBar summary={`${rows.length} devices`} options={MOBILE_SORT_OPTIONS} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} />
            <MobileList label="Devices">
              {rows.map(d => (
                <MobileListRow
                  key={d.id}
                  onClick={d.source !== 'UniFi' ? () => navigate(`/devices/${d.id}`) : undefined}
                  leading={<>
                    <span className={`${styles.statusDot} ${styles[`dot${d.status}`] ?? ''}`} aria-hidden="true" />
                    <span className="sr-only">{d.status}, </span>
                    <DeviceTypeIcon deviceType={d.deviceType} size={20} />
                  </>}
                  title={d.name}
                  subtitle={<Facts items={[d.host, d.model, d.firmwareVersion, d.uptimeSeconds != null ? `up ${formatUptime(d.uptimeSeconds)}` : null]} />}
                  value={<IssuesCell device={d} iconOnly />}
                  subValue={<ConnectionCell device={d} />}
                />
              ))}
            </MobileList>
          </>
        ) : (
          <div className={styles.tableWrap}>
            <table className={styles.table} aria-label="Devices">
              <thead>
                <tr>
                  {header('Status', 'status', styles.hideMobile)}
                  {header('Name', 'name')}
                  {header('Issues', 'issues', styles.colIssues)}
                  {header('Connection', 'connection', styles.colConn)}
                  {header('IP', 'host', styles.hideMobile)}
                  {header('Model', 'model', `${styles.hideMobile} ${styles.hideTablet}`)}
                  {header('Firmware', 'firmware', `${styles.hideMobile} ${styles.hideTablet}`)}
                  {header('CPU', 'cpu', `${styles.hideMobile} ${styles.hideTablet}`, 'right')}
                  {header('Uptime', 'uptime', styles.hideMobile)}
                  {manage && <th className={styles.colActions}><span className="sr-only">Actions</span></th>}
                </tr>
              </thead>
              <tbody>
                {rows.map(d => {
                  const linkable = d.source !== 'UniFi';
                  return (
                    <tr key={d.id} className={linkable ? styles.clickRow : undefined} onClick={linkable ? () => navigate(`/devices/${d.id}`) : undefined}>
                      <td className={styles.hideMobile}><StatusBadge status={d.status} /></td>
                      <td>
                        <span className={styles.nameCell}>
                          <span className={`${styles.statusDot} ${styles[`dot${d.status}`] ?? ''} ${styles.phoneOnly}`} aria-hidden="true" />
                          <span className="sr-only">{d.status}, </span>
                          <DeviceTypeIcon deviceType={d.deviceType} size={14} />
                          {linkable
                            ? <Link to={`/devices/${d.id}`} onClick={e => e.stopPropagation()} title={d.name}>{d.name}</Link>
                            : <span title={d.name}>{d.name}</span>}
                        </span>
                      </td>
                      <td><span className={styles.hideMobile}><IssuesCell device={d} /></span><span className={styles.phoneOnly}><IssuesCell device={d} iconOnly /></span></td>
                      <td>
                        {manage && connectionState(d) === 'cert_changed' ? (
                          // Polling stays stopped until an admin reviews the new certificate
                          <button type="button" className={styles.connButton} onClick={e => { e.stopPropagation(); manage.reviewCertificate(d); }} aria-label={`Cert changed: review certificate for ${d.name}`}>
                            <ConnectionCell device={d} />
                          </button>
                        ) : <><span className={styles.hideMobile}><ConnectionCell device={d} /></span><span className={styles.phoneOnly}><ConnectionCell device={d} iconOnly /></span></>}
                      </td>
                      <td className={`mono ${styles.hideMobile}`}>{d.host || '—'}</td>
                      <td className={`${styles.hideMobile} ${styles.hideTablet}`} title={d.model ?? ''}>{d.model ?? '—'}</td>
                      <td className={`${styles.hideMobile} ${styles.hideTablet}`}>{d.firmwareVersion ?? '—'}</td>
                      <td className={`${styles.right} ${styles.hideMobile} ${styles.hideTablet}`}>{formatPercent(d.cpuUsage)}</td>
                      <td className={styles.hideMobile}>{formatUptime(d.uptimeSeconds)}</td>
                      {manage && (
                        <td className={styles.colActions} onClick={e => e.stopPropagation()}>
                          {linkable && (
                            <span className={styles.rowActions}>
                              <IconButton icon={mdiPencil} label={`Edit ${d.name}`} onClick={() => manage.openEdit(d)} />
                              <IconButton icon={mdiDelete} label={`Delete ${d.name}`} danger onClick={() => manage.remove(d)} />
                            </span>
                          )}
                        </td>
                      )}
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </Card>

      {manage?.unifiCard}
    </div>
  );
}
