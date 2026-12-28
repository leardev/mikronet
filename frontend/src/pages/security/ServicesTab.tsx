import { useMemo, useState } from 'react';
import { Link } from 'react-router';
import { keepPreviousData, useQuery } from '@tanstack/react-query';
import { mdiCheck, mdiSwapHorizontal, mdiWeb } from '@mdi/js';
import { api, type PortForwardDto, type PublishedServiceDto, type ServiceKey } from '../../api';
import { Button, Card, EmptyState, LoadError, Notice, RowButton, SearchInput, SegmentedControl, SkeletonTable, Toggle } from '../../components/ui';
import { ClientIcon } from '../../components/ClientIcon';
import { DetailPanel } from '../../components/DetailPanel';
import { MdiIcon } from '../../components/MdiIcon';
import { Facts, MobileList, MobileListRow, MobileSortBar } from '../../components/MobileList';
import { SortableHeader } from '../../components/SortableHeader';
import { useDetailSelection, useUrlState } from '../../hooks/useUrlState';
import { useIsMobile } from '../../hooks/useIsMobile';
import { useTableSort } from '../../hooks/useTableSort';
import { compareSortValues, destinationLabel, formatBytes, formatRelative, plural } from '../../utils';
import styles from '../SecurityPage.module.css';
import { PUBLIC_MARK_HINT, clientLabel, formatDateTime, usePublicService } from './shared';

type Show = 'all' | 'unmarked';

const COLUMNS = [
  { id: 'service', label: 'Service' },
  { id: 'client', label: 'Client' },
  { id: 'visitors', label: 'Visitors' },
  { id: 'traffic', label: 'Traffic' },
  { id: 'lastUsed', label: 'Last used' },
] as const;
type SortKey = (typeof COLUMNS)[number]['id'];

const NOT_USED = 'Not in this time range';

/** Identifies a row, also for forwards of a range that nobody used yet. */
function rowId(s: PublishedServiceDto): string {
  return [s.clientIp, s.protocol, s.port ?? s.portForwards[0]?.externalPorts].join('|');
}

function serviceKey(s: PublishedServiceDto): ServiceKey | null {
  return s.protocol !== null && s.port !== null ? { client: s.clientIp, protocol: s.protocol, port: s.port } : null;
}

const hostName = (s: PublishedServiceDto) => s.clientName ?? s.clientIp;
/** One host can have the same service on several addresses. */
const hostLabel = (s: PublishedServiceDto) => clientLabel(s)!;

function serviceName(s: PublishedServiceDto): string {
  return `${s.protocol ?? 'TCP/UDP'} ${s.port ?? s.portForwards[0]?.externalPorts ?? 'all ports'}`;
}

function forwardText(f: PortForwardDto): string {
  const address = f.externalAddress?.includes(':') ? `[${f.externalAddress}]` : f.externalAddress;
  const from = f.externalPorts === null
    ? `all ports${f.externalAddress ? ` on ${f.externalAddress}` : ''}`
    : [address, f.externalPorts].filter(Boolean).join(':');
  return f.clientPorts ? `${from} → ${f.clientPorts}` : from;
}

const regionNames = new Intl.DisplayNames('en', { type: 'region', fallback: 'code' });

function countryNames(s: PublishedServiceDto): string {
  const more = s.countryCount - s.countries.length;
  return s.countries.map(c => regionNames.of(c.countryCode) ?? c.countryCode).join(', ') + (more > 0 ? ` and ${more} more` : '');
}

function countriesText(s: PublishedServiceDto): string {
  const more = s.countryCount - s.countries.length;
  return s.countries.map(c => c.countryCode).join(', ') + (more > 0 ? ` +${more}` : '');
}

const totalBytes = (s: PublishedServiceDto) => s.txBytes + s.rxBytes;

function sortValue(s: PublishedServiceDto, key: SortKey): string | number {
  switch (key) {
    case 'service': return s.port ?? 0;
    case 'client': return hostName(s).toLowerCase();
    case 'visitors': return s.visitors;
    case 'traffic': return totalBytes(s);
    case 'lastUsed': return s.lastSeenAt ? Date.parse(s.lastSeenAt) : 0;
  }
}

/** The mark of this service is being saved. */
const isSaving = (m: ReturnType<typeof usePublicService>, key: ServiceKey) =>
  m.isPending && m.variables.client === key.client && m.variables.protocol === key.protocol && m.variables.port === key.port;

export function ServicesTab({ hours, isAdmin }: { hours: number; isAdmin: boolean }) {
  const isMobile = useIsMobile();
  const [show, setShow] = useUrlState<Show>('show', 'all');
  const [selectedId] = useUrlState('service');
  const detail = useDetailSelection();
  const select = (id: string | null) => id === null ? detail.close({ service: null }) : detail.open({ service: id });
  const [expanded, setExpanded] = useState(false);
  const setPublic = usePublicService();
  const { data, isLoading, error, refetch } = useQuery({
    queryKey: ['ids', 'services', hours],
    queryFn: () => api.getPublishedServices(hours),
    placeholderData: keepPreviousData,
    refetchInterval: 60_000,
  });

  const [search, setSearch] = useUrlState('find');
  const { sortKey, sortDir, toggleSort } = useTableSort<SortKey>('traffic', 'desc', key => key === 'client' || key === 'service' ? 'asc' : 'desc');
  const services = useMemo(() => {
    const q = (search ?? '').trim().toLowerCase();
    return (data?.services ?? [])
      .filter(s => show !== 'unmarked' || !s.public)
      .filter(s => !q || [hostName(s), s.clientIp, serviceName(s), s.application, ...s.portForwards.map(f => f.comment)].some(v => v?.toLowerCase().includes(q)))
      .sort((a, b) => compareSortValues(sortValue(a, sortKey), sortValue(b, sortKey), sortDir) || hostLabel(a).localeCompare(hostLabel(b)));
  }, [data, show, search, sortKey, sortDir]);
  const unread = data?.unreadRouters ?? [];
  const header = (label: string, id: SortKey, align?: 'right') => (
    <SortableHeader label={label} sortId={id} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} align={align} />
  );
  const selected = data?.services.find(s => rowId(s) === selectedId);
  const toggle = (s: PublishedServiceDto) => select(selectedId === rowId(s) ? null : rowId(s));

  return (
    <>
      <div className={styles.filterBar}>
        <SegmentedControl
          aria-label="Services shown"
          value={show ?? 'all'}
          onChange={setShow}
          options={[{ value: 'all', label: 'All' }, { value: 'unmarked', label: 'Not marked as public' }]}
        />
        <SearchInput className={styles.searchInput} value={search ?? ''} onChange={v => setSearch(v || null)} placeholder={isMobile ? 'Search…' : 'Search services…'} aria-label="Search services" />
      </div>
      <div className={`${styles.split} ${selected ? (expanded ? styles.splitExpanded : styles.splitOpen) : ''}`}>
        <Card title="Published services">
          <p className={styles.tabIntro}>
            What the internet can reach behind your router: port forwards, and services that had visitors.
            Mark the ones that are meant to be public.{!isMobile && ` ${PUBLIC_MARK_HINT}`}
          </p>
          {unread.length > 0 && (
            <Notice tone="warning" className={styles.tabNotice}>
              The port forwards of {unread.join(', ')} haven’t been read yet, so open ports may be missing here.
            </Notice>
          )}
          {isLoading ? <SkeletonTable cols={6} rows={4} /> : error && !data ? (
            <LoadError what="published services" error={error} onRetry={() => void refetch()} />
          ) : services.length === 0 ? (
            <EmptyState
              icon={<MdiIcon path={mdiWeb} size={32} />}
              title={data!.services.length === 0 ? 'No published services' : search ? 'No services match' : 'Every service is marked as public'}
              description={data!.services.length === 0
                ? 'They appear once the router has a port forward or a host on the internet connects to a client.'
                : search ? undefined : 'New ones appear here once they get a port forward or a visitor.'}
            />
          ) : isMobile ? (
            <>
            <MobileSortBar options={COLUMNS} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} summary={plural(services.length, 'service')} />
            <MobileList label="Published services">
              {services.map(s => (
                <MobileListRow
                  key={rowId(s)}
                  onClick={() => select(rowId(s))}
                  leading={<ClientIcon mac={s.clientKey} ip={s.clientIp} hostname={s.clientName} size={18} />}
                  title={serviceName(s)}
                  titleSuffix={s.public && <PublicBadge />}
                  subtitle={<Facts items={[plural(s.visitors, 'visitor'), hostName(s), s.clientName && s.clientIp]} />}
                  value={formatBytes(totalBytes(s))}
                  subValue={s.lastSeenAt ? formatRelative(s.lastSeenAt) : undefined}
                />
              ))}
            </MobileList>
            </>
          ) : (
            <div className={styles.tableWrap}>
              <table className={styles.table}>
                <thead>
                  <tr>
                    {header('Service', 'service')}
                    {header('Client', 'client')}
                    <th>Port forward</th>
                    {header('Visitors', 'visitors', 'right')}
                    <th>Countries</th>
                    {header('Traffic', 'traffic', 'right')}
                    {header('Last used', 'lastUsed')}
                    <th>Public</th>
                  </tr>
                </thead>
                <tbody>
                  {services.map(s => {
                    const id = rowId(s);
                    const key = serviceKey(s);
                    return (
                      <tr key={id} className={selectedId === id ? styles.selectedRow : ''} onClick={() => toggle(s)}>
                        <td>
                          <div className={styles.incTitle}>
                            <RowButton aria-expanded={selectedId === id} onClick={() => toggle(s)}>{serviceName(s)}</RowButton>
                            {s.application && <span className={styles.muted}>{s.application}</span>}
                          </div>
                        </td>
                        <td className={styles.clientCell} title={hostLabel(s)}>
                          {hostName(s)}
                          {s.clientName && <div className={`mono ${styles.clientAddress}`}>{s.clientIp}</div>}
                        </td>
                        <td title={s.portForwards.map(forwardText).join(', ') || undefined}>
                          {s.portForwards.length === 0 ? '—' : forwardText(s.portForwards[0])}
                          {s.portForwards.length > 1 && <span className={styles.muted}> +{s.portForwards.length - 1}</span>}
                          {s.portForwards.some(f => f.dynamic) && <span className={styles.muted}> UPnP</span>}
                        </td>
                        <td className={styles.right}>{s.visitors.toLocaleString()}</td>
                        <td title={countryNames(s) || undefined}>{countriesText(s) || '—'}</td>
                        <td className={styles.right}>{formatBytes(totalBytes(s))}</td>
                        <td title={s.lastSeenAt ? formatDateTime(s.lastSeenAt) : undefined}>{s.lastSeenAt ? formatRelative(s.lastSeenAt) : NOT_USED}</td>
                        <td className={styles.toggleCell} onClick={e => e.stopPropagation()}>
                          {isAdmin && key ? (
                            <Toggle
                              checked={!!s.public}
                              disabled={isSaving(setPublic, key)}
                              aria-label={`${serviceName(s)} on ${hostLabel(s)} is public`}
                              onChange={isPublic => setPublic.mutate({ ...key, host: hostLabel(s), public: isPublic })}
                            />
                          ) : s.public ? <PublicBadge /> : '—'}
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
          {data?.truncated && (
            <p className={styles.tabNote}>Only the 500 busiest services are counted. Choose a shorter time range to see the others.</p>
          )}
          {!!data?.otherBytes && (
            <p className={styles.tabNote}>
              Another {formatBytes(data.otherBytes)} came from many small visitors, which are stored without their service.
            </p>
          )}
        </Card>
        {selected && (
          <ServicePanel
            service={selected}
            forwardsRead={unread.length === 0}
            hours={hours}
            isAdmin={isAdmin}
            expanded={expanded}
            onToggleExpand={() => setExpanded(e => !e)}
            onClose={() => select(null)}
          />
        )}
      </div>
    </>
  );
}

function PublicBadge() {
  return <span className={styles.publicBadge}>Public</span>;
}

function ServicePanel({ service: s, forwardsRead, hours, isAdmin, expanded, onToggleExpand, onClose }: {
  service: PublishedServiceDto;
  /** Whether the port forwards of every router are known. */
  forwardsRead: boolean;
  hours: number;
  isAdmin: boolean;
  expanded: boolean;
  onToggleExpand: () => void;
  onClose: () => void;
}) {
  const setPublic = usePublicService();
  const key = serviceKey(s);
  const { data: visitors, error, refetch } = useQuery({
    queryKey: ['ids', 'services', hours, 'visitors', key],
    queryFn: () => api.getServiceVisitors(key!, hours),
    enabled: key !== null && s.visitors > 0,
    refetchInterval: 60_000,
  });

  return (
    <DetailPanel title={<span className={styles.panelTitle}>{serviceName(s)} on {hostLabel(s)}</span>} expanded={expanded} onToggleExpand={onToggleExpand} onClose={onClose}>
      <div className={styles.panelBody}>
        <dl className={styles.facts}>
          <dt>Client</dt>
          <dd className={styles.clientValue}>
            <ClientIcon mac={s.clientKey} ip={s.clientIp} hostname={s.clientName} size={14} />
            {s.clientId !== null ? <Link to={`/clients?client=${s.clientId}`}>{hostName(s)}</Link> : hostName(s)}
            {s.clientName && <span className={`mono ${styles.muted}`}> {s.clientIp}</span>}
          </dd>
          {s.portForwards.map((f, i) => (
            <PortForwardFacts key={i} forward={f} />
          ))}
          {s.portForwards.length === 0 && (
            <>
              <dt>Port forward</dt>
              <dd>{forwardsRead ? 'None found. The client is reached at its own public address, or the forward was removed.' : 'Not read from every router yet'}</dd>
            </>
          )}
          <dt>Sent / received</dt>
          <dd>{formatBytes(s.txBytes)} / {formatBytes(s.rxBytes)}</dd>
          <dt>Last used</dt>
          <dd>{s.lastSeenAt ? formatDateTime(s.lastSeenAt) : NOT_USED}</dd>
          <dt>Public</dt>
          <dd>{s.public ? `Marked ${formatDateTime(s.public.at)}${s.public.by ? ` by ${s.public.by}` : ''}` : 'Not marked'}</dd>
        </dl>
        <div className={styles.panelActions}>
          {s.port !== null && (
            <Link to={`/connections?${new URLSearchParams({ client: s.clientIp, dstPort: String(s.port), direction: 'in', hideIdle: '0' })}`} className={styles.actionLink}>
              <MdiIcon path={mdiSwapHorizontal} size={14} /> Show live flows
            </Link>
          )}
          {isAdmin && key && (
            <Button size="small" variant="secondary" disabled={isSaving(setPublic, key)} onClick={() => setPublic.mutate({ ...key, host: hostLabel(s), public: !s.public })}>
              {s.public ? 'Remove public mark' : <><MdiIcon path={mdiCheck} size={14} /> Mark as public</>}
            </Button>
          )}
        </div>
        {isAdmin && !s.public && (
          <p className={styles.muted}>{key ? PUBLIC_MARK_HINT : 'This forward covers more than one service. Each can be marked as public once it has visitors.'}</p>
        )}
        <h4 className={styles.sectionLabel}>Top visitors</h4>
        {s.visitors === 0 ? <div className={styles.muted}>No visitors in this time range</div> : error && !visitors ? (
          <LoadError what="visitors" error={error} onRetry={() => void refetch()} />
        ) : !visitors ? <SkeletonTable cols={3} rows={4} /> : (
          <div className={styles.tableWrap}>
            <table className={styles.table}>
              <thead>
                <tr><th>Visitor</th><th>Country</th><th className={styles.right}>Traffic</th></tr>
              </thead>
              <tbody>
                {visitors.map((v, i) => (
                  <tr key={i} className={styles.staticRow}>
                    <td className={styles.wrapCell}>
                      {destinationLabel({ ...v, isInbound: true })}
                      <div className={styles.muted}>{[v.domain && v.ip, v.asn].filter(Boolean).join(' · ')}</div>
                    </td>
                    <td title={(v.countryCode && regionNames.of(v.countryCode)) || undefined}>{v.countryCode ?? '—'}</td>
                    <td className={styles.right}>{formatBytes(v.totalBytes)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </div>
    </DetailPanel>
  );
}

function PortForwardFacts({ forward: f }: { forward: PortForwardDto }) {
  return (
    <>
      <dt>Port forward</dt>
      <dd>
        <span className="mono">{forwardText(f)}</span>
        {f.deviceName && ` on ${f.deviceName}`}
        {f.sources && <div className={styles.muted}>Only open to {f.sources}</div>}
        {f.comment && <div className={styles.muted}>{f.comment}</div>}
        {f.dynamic && <div className={styles.muted}>Opened automatically, for example by UPnP</div>}
      </dd>
    </>
  );
}
