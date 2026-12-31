import { Fragment, useMemo, useState, type FormEvent } from 'react';
import { Link } from 'react-router';
import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { mdiCheck, mdiChevronDown, mdiChevronRight, mdiPencil, mdiSwapHorizontal, mdiWeb } from '@mdi/js';
import { api, errorMessage, type PortForwardDto, type PublishedServiceDto, type ServiceKey } from '../../api';
import { Button, Card, EmptyState, Input, LoadError, Modal, Notice, RowButton, SearchInput, SegmentedControl, SkeletonTable, Toggle } from '../../components/ui';
import { ClientIcon } from '../../components/ClientIcon';
import { DetailPanel } from '../../components/DetailPanel';
import { MdiIcon } from '../../components/MdiIcon';
import { Facts, MobileList, MobileListRow, MobileSortBar } from '../../components/MobileList';
import { SortableHeader } from '../../components/SortableHeader';
import { useDetailSelection, useUrlState } from '../../hooks/useUrlState';
import { useIsMobile } from '../../hooks/useIsMobile';
import { useTableSort } from '../../hooks/useTableSort';
import { useToast } from '../../hooks/useToast';
import { compareSortValues, destinationLabel, formatBytes, formatRelative, plural } from '../../utils';
import styles from '../SecurityPage.module.css';
import { PUBLIC_MARK_HINT, clientLabel, formatDateTime, usePublicService } from './shared';

type Show = 'all' | 'unmarked';

const COLUMNS = [
  { id: 'client', label: 'Client' },
  { id: 'service', label: 'Service' },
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

/** A shared address goes by its own name, whichever client has it at the moment. */
const knownName = (s: PublishedServiceDto) => s.sharedName ?? s.clientName;
const hostName = (s: PublishedServiceDto) => knownName(s) ?? s.clientIp;
/** One host can have the same service on several addresses. */
const hostLabel = (s: PublishedServiceDto) => clientLabel({ clientName: knownName(s), clientIp: s.clientIp })!;

function serviceName(s: PublishedServiceDto): string {
  return `${s.protocol ?? 'TCP/UDP'} ${s.port ?? s.portForwards[0]?.externalPorts ?? 'all ports'}`;
}

/** The comment of a port forward that lists this very port, not a range around it. UPnP takes the text from the device that asked for it. */
function forwardComment(s: PublishedServiceDto): string | null {
  return s.portForwards.find(f => f.comment && !f.dynamic && (s.port === null || f.externalPorts === String(s.port)))?.comment ?? null;
}

/** What people call it, if anybody named it here or on the router. */
const givenName = (s: PublishedServiceDto) => s.name ?? forwardComment(s);
/** Several services can have the same name, such as those of a mail server. */
const fullName = (s: PublishedServiceDto) => [givenName(s), serviceName(s)].filter(Boolean).join(', ');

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
const lastUsed = (s: PublishedServiceDto) => s.lastSeenAt ? Date.parse(s.lastSeenAt) : 0;

/** Orders the services of one host, which have their address in the client column. */
function sortValue(s: PublishedServiceDto, key: SortKey): string | number {
  switch (key) {
    // By name, then those without one by port
    case 'service': return givenName(s) ?? `\uffff${String(s.port ?? 0).padStart(5, '0')}`;
    case 'client': return s.clientIp;
    case 'visitors': return s.visitors;
    case 'traffic': return totalBytes(s);
    case 'lastUsed': return lastUsed(s);
  }
}

interface Host {
  key: string;
  name: string;
  addresses: string[];
  services: PublishedServiceDto[];
  /** The services that match the filters, in the order of the table. */
  shown: PublishedServiceDto[];
  /** At least this many: the same visitor can use several services. */
  visitors: number;
  bytes: number;
  lastSeenAt: string | null;
}

function groupByHost(services: PublishedServiceDto[]): Host[] {
  const byHost = new Map<string, PublishedServiceDto[]>();
  for (const s of services) {
    const host = byHost.get(s.hostKey);
    if (host) host.push(s);
    else byHost.set(s.hostKey, [s]);
  }
  return [...byHost].map(([key, of]) => {
    // An address can have moved to another client
    const latest = of.reduce((a, b) => lastUsed(b) > lastUsed(a) ? b : a);
    const addresses = [...new Set(of.map(s => s.clientIp))].sort((a, b) => Number(a.includes(':')) - Number(b.includes(':')) || a.localeCompare(b));
    return {
      key,
      name: knownName(latest) ?? of.find(s => s.clientName)?.clientName ?? addresses[0],
      addresses,
      services: of,
      shown: of,
      visitors: Math.max(...of.map(s => s.visitors)),
      bytes: of.reduce((sum, s) => sum + totalBytes(s), 0),
      lastSeenAt: latest.lastSeenAt,
    };
  });
}

/** Services are sorted within their host, so its first one stands for it. */
function hostSortValue(h: Host, key: SortKey): string | number {
  switch (key) {
    case 'client': return h.name.toLowerCase();
    case 'service': return sortValue(h.shown[0], key);
    case 'visitors': return h.visitors;
    case 'traffic': return h.bytes;
    case 'lastUsed': return h.lastSeenAt ? Date.parse(h.lastSeenAt) : 0;
  }
}

const isMinimum = (h: Host) => h.services.filter(s => s.visitors > 0).length > 1;
const visitorsText = (h: Host) => `${h.visitors.toLocaleString()}${isMinimum(h) ? '+' : ''}`;
const publicCount = (h: Host) => h.services.filter(s => s.public).length;
const addressesText = (h: Host) => h.addresses[0] + (h.addresses.length > 1 ? ` +${h.addresses.length - 1}` : '');
const hostTitle = (h: Host) => h.name === h.addresses[0] ? h.addresses.join(', ') : `${h.name} (${h.addresses.join(', ')})`;
function serviceCount(h: Host): string {
  // A port that a device opened by itself must not go unnoticed in a closed host
  const upnp = h.services.filter(s => s.portForwards.some(f => f.dynamic)).length;
  const count = h.shown.length < h.services.length ? `${h.shown.length} of ${h.services.length} services` : plural(h.services.length, 'service');
  return upnp > 0 ? `${count}, ${upnp} UPnP` : count;
}
/** By port, so the text stays the same while the traffic changes. */
const serviceNames = (h: Host) =>
  [...new Set([...h.shown].sort((a, b) => (a.port ?? 0) - (b.port ?? 0)).map(s => givenName(s) ?? s.application ?? serviceName(s)))].join(', ');

/** The mark of this service is being saved. */
const isSaving = (m: ReturnType<typeof usePublicService>, key: ServiceKey) =>
  m.isPending && m.variables.client === key.client && m.variables.protocol === key.protocol && m.variables.port === key.port;

export function ServicesTab({ hours, isAdmin }: { hours: number; isAdmin: boolean }) {
  const isMobile = useIsMobile();
  const [show, setShow] = useUrlState<Show>('show', 'all');
  const [selectedId] = useUrlState('service');
  const detail = useDetailSelection();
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
  const filtering = show === 'unmarked' || !!search?.trim();
  const hosts = useMemo(() => {
    const q = (search ?? '').trim().toLowerCase();
    // By the name on its row, too: a service visited before the address moved still has the one of the old client
    const matches = (s: PublishedServiceDto, host: string) => (show !== 'unmarked' || !s.public)
      && (!q || [host, hostName(s), s.clientName, s.clientIp, s.name, serviceName(s), s.application, ...s.portForwards.map(f => f.comment)].some(v => v?.toLowerCase().includes(q)));
    return groupByHost(data?.services ?? [])
      .map(h => ({
        ...h,
        shown: h.services.filter(s => matches(s, h.name)).sort((a, b) =>
          compareSortValues(sortValue(a, sortKey), sortValue(b, sortKey), sortDir) || (a.port ?? 0) - (b.port ?? 0) || a.clientIp.localeCompare(b.clientIp)),
      }))
      .filter(h => h.shown.length > 0)
      .sort((a, b) => compareSortValues(hostSortValue(a, sortKey), hostSortValue(b, sortKey), sortDir) || hostTitle(a).localeCompare(hostTitle(b)));
  }, [data, show, search, sortKey, sortDir]);
  // Hosts the user opened or closed; the others are open when that shows what was looked for. A filter starts afresh, and
  // without it the list is as it was
  const all = useState<Record<string, boolean>>({});
  const filtered = useState<Record<string, boolean>>({});
  const [toggled, setToggled] = filtering ? filtered : all;
  const resetFiltered = () => filtered[1]({});
  const isOpen = (h: Host) => toggled[h.key] ?? (filtering || hosts.length === 1 || h.shown.some(s => rowId(s) === selectedId));
  const toggleHost = (h: Host) => setToggled(t => ({ ...t, [h.key]: !isOpen(h) }));
  const unread = data?.unreadRouters ?? [];
  const header = (label: string, id: SortKey, align?: 'right') => (
    <SortableHeader label={label} sortId={id} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} align={align} />
  );
  const selected = data?.services.find(s => rowId(s) === selectedId);
  const select = (s: PublishedServiceDto | null) => {
    // Closing the panel leaves the host open
    const host = (s ?? selected)?.hostKey;
    if (host) setToggled(t => ({ [host]: true, ...t }));
    if (s) detail.open({ service: rowId(s) });
    else detail.close({ service: null });
  };
  const toggle = (s: PublishedServiceDto) => select(selectedId === rowId(s) ? null : s);

  const serviceRow = (s: PublishedServiceDto, grouped = false) => {
    const id = rowId(s);
    const key = serviceKey(s);
    const name = givenName(s);
    return (
      <tr key={id} className={selectedId === id ? styles.selectedRow : ''} onClick={() => toggle(s)}>
        <td className={styles.clientCell} title={hostLabel(s)}>
          <div className={grouped ? styles.hostChild : styles.hostIndent}>
            {!grouped && hostName(s)}
            {(grouped || knownName(s)) && <div className={`mono ${styles.clientAddress}`}>{s.clientIp}</div>}
          </div>
        </td>
        <td className={styles.serviceCell} title={name ?? undefined}>
          <div className={styles.incTitle}>
            <RowButton aria-label={name ? fullName(s) : undefined} aria-expanded={selectedId === id} onClick={() => toggle(s)}>{name ?? serviceName(s)}</RowButton>
            {!name && s.application && <span className={styles.muted}>{s.application}</span>}
          </div>
          {name && <div className={styles.muted}>{serviceName(s)} {s.application}</div>}
        </td>
        <td title={s.portForwards.map(forwardText).join(', ') || undefined}>
          {s.portForwards.length === 0 ? '—' : forwardText(s.portForwards[0])}
          {s.portForwards.length > 1 && <span className={styles.muted}> +{s.portForwards.length - 1}</span>}
          {s.portForwards.some(f => f.dynamic) && <span className={styles.muted}> UPnP</span>}
        </td>
        <td title={countryNames(s) || undefined}>{countriesText(s) || '—'}</td>
        <td className={styles.right}>{s.visitors.toLocaleString()}</td>
        <td className={styles.right}>{formatBytes(totalBytes(s))}</td>
        <td title={s.lastSeenAt ? formatDateTime(s.lastSeenAt) : undefined}>{s.lastSeenAt ? formatRelative(s.lastSeenAt) : NOT_USED}</td>
        <td className={styles.toggleCell} onClick={e => e.stopPropagation()}>
          {isAdmin && key ? (
            <Toggle
              checked={!!s.public}
              disabled={isSaving(setPublic, key)}
              aria-label={`${fullName(s)} on ${hostLabel(s)} is public`}
              onChange={isPublic => setPublic.mutate({ ...key, host: hostLabel(s), public: isPublic })}
            />
          ) : s.public ? <PublicBadge /> : '—'}
        </td>
      </tr>
    );
  };
  const mobileRow = (s: PublishedServiceDto, grouped = false) => {
    const name = givenName(s);
    const service = [serviceName(s), s.application].filter(Boolean).join(' ');
    return (
      <MobileListRow
        key={rowId(s)}
        onClick={() => select(s)}
        leading={!grouped && <ClientIcon mac={s.clientKey} ip={s.clientIp} hostname={s.clientName} size={18} />}
        title={grouped ? name ?? serviceName(s) : hostName(s)}
        titleSuffix={s.public && <PublicBadge />}
        subtitle={<span className={styles.hostFacts}><Facts items={[!grouped && name, grouped && !name ? s.application : service, plural(s.visitors, 'visitor'), (grouped || knownName(s)) && s.clientIp]} /></span>}
        value={formatBytes(totalBytes(s))}
        subValue={s.lastSeenAt ? formatRelative(s.lastSeenAt) : undefined}
      />
    );
  };

  return (
    <>
      <div className={styles.filterBar}>
        <SegmentedControl
          aria-label="Services shown"
          value={show ?? 'all'}
          onChange={v => { setShow(v); resetFiltered(); }}
          options={[{ value: 'all', label: 'All' }, { value: 'unmarked', label: 'Not marked as public' }]}
        />
        <SearchInput className={styles.searchInput} value={search ?? ''} onChange={v => { setSearch(v || null); resetFiltered(); }} placeholder={isMobile ? 'Search…' : 'Search services…'} aria-label="Search services" />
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
          ) : hosts.length === 0 ? (
            <EmptyState
              icon={<MdiIcon path={mdiWeb} size={32} />}
              title={data!.services.length === 0 ? 'No published services' : search ? 'No services match' : 'Every service is marked as public'}
              description={data!.services.length === 0
                ? 'They appear once the router has a port forward or a host on the internet connects to a client.'
                : search ? undefined : 'New ones appear here once they get a port forward or a visitor.'}
            />
          ) : isMobile ? (
            <>
            <MobileSortBar options={COLUMNS} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} summary={plural(hosts.length, 'host')} />
            <MobileList label="Published services">
              {hosts.map(h => h.services.length === 1 ? mobileRow(h.services[0]) : (
                <MobileListRow
                  key={h.key}
                  onClick={() => toggleHost(h)}
                  active={isOpen(h)}
                  leading={<ClientIcon mac={h.services[0].clientKey} ip={h.addresses[0]} hostname={h.name} size={18} />}
                  title={h.name}
                  subtitle={<span className={styles.hostFacts}><Facts items={[serviceCount(h), `${publicCount(h)} public`, isMinimum(h) ? `${visitorsText(h)} visitors` : plural(h.visitors, 'visitor'), h.name !== h.addresses[0] && addressesText(h)]} /></span>}
                  value={formatBytes(h.bytes)}
                  subValue={h.lastSeenAt ? formatRelative(h.lastSeenAt) : undefined}
                  trailing={<MdiIcon path={isOpen(h) ? mdiChevronDown : mdiChevronRight} size={16} />}
                >
                  {isOpen(h) && <MobileList label={`Services of ${h.name}`} className={styles.hostList}>{h.shown.map(s => mobileRow(s, true))}</MobileList>}
                </MobileListRow>
              ))}
            </MobileList>
            </>
          ) : (
            <div className={styles.tableWrap}>
              <table className={styles.table}>
                <thead>
                  <tr>
                    {header('Client', 'client')}
                    {header('Service', 'service')}
                    <th>Port forward</th>
                    <th>Countries</th>
                    {header('Visitors', 'visitors', 'right')}
                    {header('Traffic', 'traffic', 'right')}
                    {header('Last used', 'lastUsed')}
                    <th>Public</th>
                  </tr>
                </thead>
                <tbody>
                  {hosts.map(h => h.services.length === 1 ? serviceRow(h.services[0]) : (
                    <Fragment key={h.key}>
                      <tr onClick={() => toggleHost(h)}>
                        <td className={styles.clientCell} title={hostTitle(h)}>
                          <div className={styles.hostName}>
                            <MdiIcon path={isOpen(h) ? mdiChevronDown : mdiChevronRight} size={16} />
                            <RowButton aria-label={hostTitle(h)} aria-expanded={isOpen(h)} onClick={() => toggleHost(h)}>{h.name}</RowButton>
                          </div>
                          {h.name !== h.addresses[0] && <div className={`mono ${styles.clientAddress} ${styles.hostIndent}`}>{addressesText(h)}</div>}
                        </td>
                        <td colSpan={3} className={styles.hostServices} title={serviceNames(h)}>
                          {serviceCount(h)} <span className={styles.muted}>{serviceNames(h)}</span>
                        </td>
                        <td className={styles.right}>{visitorsText(h)}</td>
                        <td className={styles.right}>{formatBytes(h.bytes)}</td>
                        <td title={h.lastSeenAt ? formatDateTime(h.lastSeenAt) : undefined}>{h.lastSeenAt ? formatRelative(h.lastSeenAt) : NOT_USED}</td>
                        <td>{publicCount(h)} of {h.services.length}</td>
                      </tr>
                      {isOpen(h) && h.shown.map(s => serviceRow(s, true))}
                    </Fragment>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          {hosts.some(isMinimum) && (
            <p className={styles.tabNote}>A + after the number of visitors means at least that many: the same visitor can use several services of a host.</p>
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
  const [naming, setNaming] = useState(false);
  const name = givenName(s);
  const key = serviceKey(s);
  const client = s.clientName ?? (s.sharedName ? <span className="mono">{s.clientKey}</span> : s.clientIp);
  const { data: visitors, error, refetch } = useQuery({
    queryKey: ['ids', 'services', hours, 'visitors', key],
    queryFn: () => api.getServiceVisitors(key!, hours),
    enabled: key !== null && s.visitors > 0,
    refetchInterval: 60_000,
  });

  return (
    <DetailPanel title={<span className={styles.panelTitle}>{fullName(s)} on {hostLabel(s)}</span>} expanded={expanded} onToggleExpand={onToggleExpand} onClose={onClose}>
      <div className={styles.panelBody}>
        <dl className={styles.facts}>
          {name && (
            <>
              <dt>Service</dt>
              <dd>{name}<div className={styles.muted}>{serviceName(s)} {s.application}</div></dd>
            </>
          )}
          {s.sharedName && (
            <>
              <dt>Shared address</dt>
              <dd>{s.sharedName} <span className={`mono ${styles.muted}`}>{s.clientIp}</span></dd>
            </>
          )}
          <dt>{s.sharedName ? 'Last client' : 'Client'}</dt>
          {s.sharedName && s.clientKey === s.clientIp ? <dd>Not known</dd> : (
            <dd className={styles.clientValue}>
              <ClientIcon mac={s.clientKey} ip={s.clientIp} hostname={s.clientName} size={14} />
              {s.clientId !== null ? <Link to={`/clients?client=${s.clientId}`}>{client}</Link> : client}
              {s.clientName && !s.sharedName && <span className={`mono ${styles.muted}`}> {s.clientIp}</span>}
            </dd>
          )}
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
          {isAdmin && s.port !== null && (
            <Button size="small" variant="secondary" onClick={() => setNaming(true)}>
              <MdiIcon path={mdiPencil} size={14} /> {name ? 'Change name' : 'Add name'}
            </Button>
          )}
        </div>
        {isAdmin && !s.public && (
          <p className={styles.muted}>{key ? PUBLIC_MARK_HINT : 'This forward covers more than one service. Each can be named or marked as public once it has visitors.'}</p>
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
      {naming && s.port !== null && <ServiceNameModal key={rowId(s)} service={s} port={s.port} onClose={() => setNaming(false)} />}
    </DetailPanel>
  );
}

function ServiceNameModal({ service: s, port, onClose }: { service: PublishedServiceDto; port: number; onClose: () => void }) {
  const queryClient = useQueryClient();
  const toast = useToast();
  const [value, setValue] = useState(s.name ?? '');
  const name = value.trim();
  const comment = forwardComment(s);
  const mut = useMutation({
    mutationFn: () => api.setServiceName({ client: s.clientIp, port, name }),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['ids', 'services'] });
      toast.success(name ? 'Service name saved' : 'Service name removed');
      onClose();
    },
  });
  const canSave = name !== (s.name ?? '') && !mut.isPending;

  function submit(e: FormEvent) {
    e.preventDefault();
    if (canSave) mut.mutate();
  }

  return (
    <Modal
      open
      onClose={onClose}
      title={givenName(s) ? 'Change service name' : 'Add service name'}
      footer={<>
        <Button variant="secondary" onClick={onClose}>Cancel</Button>
        <Button type="submit" form="service-name" disabled={!canSave}>{mut.isPending ? 'Saving…' : 'Save'}</Button>
      </>}
    >
      <form id="service-name" className={styles.muteForm} onSubmit={submit} noValidate>
        <Input label="Name" value={value} maxLength={100} placeholder="e.g. Web shop"
          error={mut.error ? errorMessage(mut.error) : undefined}
          hint={`For port ${port} on ${hostLabel(s)}, over TCP and UDP.${comment ? ` Without a name, the comment of the port forward is shown: “${comment}”.` : s.name ? ' Leave it empty to remove the name.' : ''}`}
          onChange={e => { setValue(e.target.value); if (mut.isError) mut.reset(); }} />
      </form>
    </Modal>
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
