import { useState, useMemo, useEffect } from 'react';
import { useQuery, useMutation, useQueryClient, keepPreviousData } from '@tanstack/react-query';
import { api, type ClientDto, type ClientUpdateDto } from '../api';
import { Card, EmptyState, Button, SourceBadge, SkeletonTable, Skeleton, SearchInput, Tabs, Select, LiveNumber } from '../components/ui';
import { DeviceIcon, ALL_ICONS, effectiveIcon } from '../components/DeviceIcon';
import { formatBytes, formatBitsPerSec, formatUptime, buildFaviconDomains, formatShare } from '../utils';
import { MdiIcon } from '../components/MdiIcon';
import { mdiAccountMultiple, mdiArrowDown, mdiArrowUp, mdiEthernet, mdiWifi, mdiClock, mdiPulse, mdiEarth, mdiHistory } from '@mdi/js';
import { AppIcon, FaviconImg, VendorIcon, AsnIcon } from '../components/AppIcons';
import { TimeRangeSelector, formatTimeRange, ExternalTrafficToggle, useExternalOnly, useTimeRange, pollIntervalFor } from '../components/TimeRangeSelector';
import { DetailPanel } from '../components/DetailPanel';
import { useResizableColumns } from '../hooks/useResizableColumns';
import { SortableHeader } from '../components/SortableHeader';
import { ClientTrafficGraph } from '../components/ClientTrafficGraph';
import { ClientTimeline, formatWindow, type TimeWindow } from '../components/ClientTimeline';
import { ExportButton } from '../components/ExportButton';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { useUrlState, useUrlNumberState, useSetUrlState } from '../hooks/useUrlState';
import { getDomainCategory } from '../domainCategories';
import styles from './ClientsPage.module.css';

/** Live-updating relative time — ticks every second for recent, slows for older timestamps */
function LiveTimeAgo({ dateStr }: { dateStr: string }) {
  const [, setTick] = useState(0);
  useEffect(() => {
    const ms = Date.now() - new Date(dateStr).getTime();
    // Tick every 1s for <60s, every 10s for <10m, every 30s for <1h, every 60s otherwise
    const interval = ms < 60_000 ? 1_000 : ms < 600_000 ? 10_000 : ms < 3_600_000 ? 30_000 : 60_000;
    const id = setInterval(() => setTick(t => t + 1), interval);
    return () => clearInterval(id);
  }, [dateStr]);
  return <>{timeAgo(dateStr)}</>;
}



/** Display source: for WiFi clients from "Multiple" sources, show "UniFi" since WiFi data comes from UniFi. */
function displaySource(c: ClientDto): string {
  if (c.source === 'Multiple' && c.isWired === false) return 'UniFi';
  return c.source;
}

type SortKey = 'name' | 'ipAddress' | 'vendor' | 'connection' | 'rxRate' | 'txRate' | 'activity' | 'total';
type SortDir = 'asc' | 'desc';

/** Numeric columns start sorted highest-first when newly selected. */
const NUMERIC_SORT_KEYS = new Set<SortKey>(['rxRate', 'txRate', 'activity', 'total']);

/** Last 5 chars of MAC: "bc:22" */
function macSuffix(mac: string): string {
  return mac.length >= 5 ? mac.slice(-5) : mac;
}

function macTail(mac: string, length = 10): string {
  return mac.length > length ? mac.slice(-length) : mac;
}

type DetailTab = 'overview' | 'traffic' | 'destinations' | 'sessions';

/** Format a duration from firstSeen to lastSeen as a human-readable string */
function formatConnectionDuration(firstSeen: string, lastSeen: string): string {
  const ms = new Date(lastSeen).getTime() - new Date(firstSeen).getTime();
  if (ms < 0) return '—';
  const seconds = Math.floor(ms / 1000);
  const d = Math.floor(seconds / 86400);
  const h = Math.floor((seconds % 86400) / 3600);
  const m = Math.floor((seconds % 3600) / 60);
  if (d > 0) return `${d}d ${h}h ${m}m`;
  if (h > 0) return `${h}h ${m}m`;
  return `${m}m`;
}

/** Format a timestamp as relative time ago */
function timeAgo(dateStr: string): string {
  const ms = Date.now() - new Date(dateStr).getTime();
  if (ms < 0) return 'just now';
  const seconds = Math.floor(ms / 1000);
  if (seconds < 60) return `${seconds}s ago`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours}h ${minutes % 60}m ago`;
  const days = Math.floor(hours / 24);
  return `${days}d ${hours % 24}h ago`;
}

/** Derive WiFi experience label from signal (dBm) */
function getExperience(signal: number | null): string | null {
  if (signal === null) return null;
  if (signal > -50) return 'Excellent';
  if (signal > -65) return 'Good';
  if (signal > -75) return 'Fair';
  return 'Poor';
}

/** Format WiFi technology + streams: "WiFi 4, 1x1" */
function formatWifiTech(tech: string | null): string | null {
  if (!tech) return null;
  const map: Record<string, string> = {
    wifi4: 'WiFi 4', wifi5: 'WiFi 5', wifi6: 'WiFi 6',
    wifi6e: 'WiFi 6E', wifi7: 'WiFi 7',
  };
  return map[tech.toLowerCase()] ?? tech;
}

/** Format channel info: "1 (2.4 GHz)" or "44 (5 GHz)" */
function formatChannel(ch: number | null): string | null {
  if (ch === null) return null;
  let band = '2.4 GHz';
  if (ch >= 32 && ch <= 177) band = '5 GHz';
  else if (ch > 177) band = '6 GHz';
  return `${ch} (${band})`;
}

function formatPortLabel(port: number | null, protocol: string | null): string | null {
  if (port === null || port <= 0) return null;
  const normalizedProtocol = protocol?.toLowerCase();
  if (normalizedProtocol === 'icmp' || normalizedProtocol === 'icmpv6') return null;
  return `${port}`;
}

function getPortBadgeClass(protocol: string | null): string {
  const normalizedProtocol = protocol?.toLowerCase();
  if (normalizedProtocol?.includes('tcp') && normalizedProtocol.includes('udp')) return styles.portBadgeMixed;
  if (normalizedProtocol === 'tcp') return styles.portBadgeTcp;
  if (normalizedProtocol === 'udp') return styles.portBadgeUdp;
  return styles.portBadgeNeutral;
}

function formatProtocolLabel(protocol: string | null): string | null {
  if (!protocol) return null;
  const normalizedProtocol = protocol.trim().toLowerCase();
  if (!normalizedProtocol) return null;
  if (normalizedProtocol.includes('tcp') && normalizedProtocol.includes('udp')) return 'TCP/UDP';
  return normalizedProtocol.toUpperCase();
}

/** True when any wireless indicator is present; null isWired without WiFi metadata → wired. */
const PRIVATE_MAC_HINT = 'Randomized / private MAC address — the device hides its manufacturer';

function VendorLabel({ client }: { client: ClientDto }) {
  if (client.macVendor) {
    return (
      <span className={styles.vendorInner}>
        <VendorIcon vendor={client.macVendor} size={14} />
        {client.macVendor}
      </span>
    );
  }
  if (client.isRandomizedMac) {
    return <span className={styles.vendorPrivate} title={PRIVATE_MAC_HINT}>Private address</span>;
  }
  return <>—</>;
}

function isWirelessClient(c: ClientDto): boolean {
  return c.isWired === false ||
    (c.isWired !== true && (
      c.wifiTechnology != null ||
      c.wifiChannel != null ||
      c.rssi != null ||
      c.signal != null
    ));
}

function getConnectionLabel(c: ClientDto): string {
  if (c.interface) return c.interface;
  if (isWirelessClient(c)) return 'WiFi';
  if (c.linkSpeedMbps) return `${c.linkSpeedMbps} Mbps`;
  return 'Wired';
}

/** Convert an IPv4 string to a 32-bit integer for numeric sorting. Returns 0 for null/IPv6. */
function ipToNum(ip: string | null | undefined): number {
  if (!ip) return 0;
  const parts = ip.split('.');
  if (parts.length !== 4) return 0;
  return parts.reduce((acc, p) => (acc * 256) + (parseInt(p, 10) || 0), 0);
}

function getSortValue(c: ClientDto, key: SortKey): string | number {
  switch (key) {
    case 'name': return (c.displayName || c.hostname || c.macAddress).toLowerCase();
    case 'ipAddress': return ipToNum(c.ipAddress);
    case 'vendor': return (c.macVendor ?? (c.isRandomizedMac ? 'private address' : '')).toLowerCase();
    case 'connection': return getConnectionLabel(c);
    case 'rxRate': return c.rxRate;
    case 'txRate': return c.txRate;
    case 'activity': return c.txRate + c.rxRate;
    case 'total': return c.txBytes + c.rxBytes;
    default: return 0;
  }
}

export function ClientsPage() {
  const queryClient = useQueryClient();
  const [search, setSearch] = useState('');
  const [sourceFilter, setSourceFilter] = useState<string>('');
  const [selectedClientId] = useUrlNumberState('client');
  const setUrlState = useSetUrlState();
  // Selecting a different client resets the detail panel back to its first tab.
  const selectClient = (id: number | null) => setUrlState({ client: id === null ? null : String(id), tab: null });
  const [detailExpanded, setDetailExpanded] = useState(false);
  const [sortKey, setSortKey] = useState<SortKey>('name');
  const [sortDir, setSortDir] = useState<SortDir>('asc');
  const [hours, setHours] = useTimeRange();
  const [externalOnly, setExternalOnly] = useExternalOnly();

  const { data: clients, isLoading } = useQuery({
    queryKey: ['clients', search, sourceFilter],
    queryFn: () => api.getClients(search || undefined, sourceFilter || undefined),
    refetchInterval: 5_000,
  });

  const sorted = useMemo(() => {
    if (!clients) return [];
    // eslint-disable-next-line react-hooks/purity
    const cutoff = Date.now() - hours * 3600_000;
    return [...clients]
      .filter(c => c.isConnected || new Date(c.lastSeenAt).getTime() >= cutoff)
      .sort((a, b) => {
        const av = getSortValue(a, sortKey);
        const bv = getSortValue(b, sortKey);
        let cmp = 0;
        if (typeof av === 'number' && typeof bv === 'number') cmp = av - bv;
        else cmp = String(av).localeCompare(String(bv));
        return sortDir === 'asc' ? cmp : -cmp;
      });
  }, [clients, sortKey, sortDir, hours]);

  // Always derive selectedClient from fresh query data so the detail panel stays up-to-date
  const selectedClient = useMemo(() => {
    if (selectedClientId === null || !clients) return null;
    return clients.find(c => c.id === selectedClientId) ?? null;
  }, [clients, selectedClientId]);

  function toggleSort(key: SortKey) {
    if (sortKey === key) setSortDir(d => d === 'asc' ? 'desc' : 'asc');
    else { setSortKey(key); setSortDir(NUMERIC_SORT_KEYS.has(key) ? 'desc' : 'asc'); }
  }

  const { widths: colWidths, startResize, activeCol } = useResizableColumns('clients-cols', [200, 120, 110, 130, 90, 90, 90, 90]);

  return (
    <div className={styles.page}>
      <PageHeader title="Clients" icon={mdiAccountMultiple} subtitle="Devices seen on the network">
        <SearchInput
          className={styles.searchInput}
          placeholder="Search by IP, MAC, name, or vendor..."
          value={search}
          onChange={setSearch}
        />
        <Select
          size="small"
          className={styles.filterSelect}
          value={sourceFilter}
          onChange={(e) => setSourceFilter(e.target.value)}
        >
          <option value="">All Sources</option>
          <option value="Mikrotik">Mikrotik</option>
          <option value="UniFi">UniFi</option>
          <option value="Multiple">Multiple</option>
        </Select>
        <ExternalTrafficToggle value={externalOnly} onChange={setExternalOnly} />
        <TimeRangeSelector value={hours} onChange={setHours} />
        <ExportButton csvUrl={api.exportClientsCsv()} jsonUrl={api.exportClientsJson()} />
        <RefreshButton queryKeys={['clients', 'client-traffic', 'client-sessions', 'client-timeline']} />
      </PageHeader>

      {sorted.length > 0 && (
        <div className={styles.stats}>
          <div className={styles.statItem}>
            <span className={styles.statValue}>{sorted.length}</span>
            <span className={styles.statLabel}>Total</span>
          </div>
          <div className={styles.statItem}>
            <span className={`${styles.statValue} ${styles.onlineStat}`}><LiveNumber value={sorted.filter(c => c.isConnected).length} /></span>
            <span className={styles.statLabel}>Online</span>
          </div>
          <div className={styles.statItem}>
            <span className={styles.statValue}>{sorted.filter(c => !isWirelessClient(c)).length}</span>
            <span className={styles.statLabel}>Wired</span>
          </div>
          <div className={styles.statItem}>
            <span className={styles.statValue}>{sorted.filter(isWirelessClient).length}</span>
            <span className={styles.statLabel}>Wireless</span>
          </div>
          <div className={styles.statItem}>
            <span className={styles.statValue}>
              <LiveNumber value={sorted.reduce((sum, c) => sum + c.txRate + c.rxRate, 0)} format={formatBitsPerSec} />
            </span>
            <span className={styles.statLabel}>Total Activity</span>
          </div>
        </div>
      )}

      <div className={`${styles.splitLayout} ${detailExpanded ? styles.splitExpanded : ''}`}>
        <div className={styles.splitMain}>
          <Card>
            {isLoading ? (
              <SkeletonTable cols={8} rows={10} />
            ) : sorted.length === 0 ? (
              <EmptyState icon={<MdiIcon path={mdiAccountMultiple} size={24} />} title="No clients" description="Clients will appear once devices are connected and polled." />
            ) : (
              <div className={styles.tableWrap}>
                <table className={styles.table} style={{ width: colWidths.reduce((a, b) => a + b, 0), minWidth: '100%' }}>
                  <colgroup>
                    {colWidths.map((w, i) => <col key={i} style={{ width: w }} />)}
                  </colgroup>
                  <thead>
                    <tr>
                      <SortableHeader label="Name" sortId="name" colIndex={0} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                      <SortableHeader label="Vendor" sortId="vendor" colIndex={1} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                      <SortableHeader label="Connection" sortId="connection" colIndex={2} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                      <SortableHeader label="IP Address" sortId="ipAddress" colIndex={3} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                      <SortableHeader label="Activity" sortId="activity" align="right" colIndex={4} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                      <SortableHeader label="Total" sortId="total" align="right" colIndex={5} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                      <SortableHeader label="Download" sortId="rxRate" align="right" colIndex={6} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                      <SortableHeader label="Upload" sortId="txRate" align="right" colIndex={7} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                    </tr>
                  </thead>
                  <tbody>
                    {sorted.map((c) => (
                      <ClientRow
                        key={c.id}
                        client={c}
                        active={selectedClientId === c.id}
                        onClick={() => selectClient(selectedClientId === c.id ? null : c.id)}
                      />
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </Card>
        </div>

        {selectedClient && (
          <div className={styles.splitSide}>
            <ClientDetailPanel
              key={selectedClient.id}
              client={selectedClient}
              hours={hours}
              externalOnly={externalOnly}
              expanded={detailExpanded}
              onToggleExpand={() => setDetailExpanded(e => !e)}
              onClose={() => { selectClient(null); setDetailExpanded(false); }}
              onSaved={() => {
                selectClient(null);
                setDetailExpanded(false);
                queryClient.invalidateQueries({ queryKey: ['clients'] });
              }}
            />
          </div>
        )}
      </div>
    </div>
  );
}

function TrafficServiceCardSkeletons({ count }: { count: number }) {
  return (
    <div className={styles.trafficServiceGrid}>
      {Array.from({ length: count }, (_, i) => (
        <div key={i} className={styles.trafficServiceCard}>
          <div className={styles.trafficServiceHeader}>
            <div className={styles.trafficServiceIdentity}>
              <Skeleton width={16} height={16} />
              <div className={styles.trafficServiceTitleWrap}>
                <Skeleton width={90} height={12} />
                <Skeleton width={70} height={9} style={{ marginTop: 4 }} />
              </div>
            </div>
            <div className={styles.trafficServiceStats}>
              <Skeleton width={52} height={12} />
            </div>
          </div>
          <div className={styles.destListCompact}>
            {Array.from({ length: 2 }, (_, j) => (
              <div key={j} className={styles.destRowCompact}>
                <Skeleton width="55%" height={11} />
                <Skeleton width={70} height={11} />
              </div>
            ))}
          </div>
        </div>
      ))}
    </div>
  );
}

function DestCardSkeletons({ count }: { count: number }) {
  return (
    <div className={styles.destCards}>
      {Array.from({ length: count }, (_, i) => (
        <div key={i} className={styles.destCard}>
          <div className={styles.destCardHeader}>
            <Skeleton width={16} height={16} />
            <Skeleton width={16} height={16} />
            <div className={styles.destCardName}>
              <Skeleton width="70%" height={12} />
              <Skeleton width="45%" height={9} style={{ marginTop: 4 }} />
            </div>
            <Skeleton width={52} height={12} />
          </div>
          <div className={styles.destCardBar}>
            <Skeleton width="100%" height={4} />
          </div>
          <div className={styles.destCardMetaRow}>
            <Skeleton width={64} height={14} />
            <Skeleton width={80} height={14} />
          </div>
        </div>
      ))}
    </div>
  );
}

function ClientDetailPanel({ client, onClose, onSaved, hours, externalOnly, expanded, onToggleExpand }: { client: ClientDto; onClose: () => void; onSaved: () => void; hours: number; externalOnly: boolean; expanded: boolean; onToggleExpand: () => void }) {
  const name = client.displayName || client.hostname || client.macAddress;
  const macTailValue = macTail(client.macAddress);
  const [editName, setEditName] = useState(client.displayName ?? '');
  const [editIcon, setEditIcon] = useState(effectiveIcon(client));
  const [activeTab, setActiveTab] = useUrlState<DetailTab>('tab', 'overview');

  const updateMut = useMutation({
    mutationFn: (dto: ClientUpdateDto) => api.updateClient(client.id, dto),
    onSuccess: onSaved,
  });

  // Window picked on the timeline; it belongs to the range it was picked in, so changing the range returns to live
  const [picked, setPicked] = useState<{ hours: number; window: TimeWindow } | null>(null);
  const timeWindow = picked?.hours === hours ? picked.window : null;
  const rangeLabel = timeWindow ? formatWindow(timeWindow, hours) : formatTimeRange(hours);

  const { data: trafficData, isLoading: trafficLoading } = useQuery({
    queryKey: ['client-traffic', client.id, hours, externalOnly, timeWindow?.from, timeWindow?.to],
    queryFn: () => api.getClientTraffic(client.id, hours, externalOnly, timeWindow),
    // A window that has fully passed won't change any more
    refetchInterval: () => (timeWindow && timeWindow.to <= Date.now() ? false : pollIntervalFor(hours)),
    placeholderData: keepPreviousData,
  });

  const { data: sessions } = useQuery({
    queryKey: ['client-sessions', client.id],
    queryFn: () => api.getClientSessions(client.id, 50),
    refetchInterval: 5000,
  });

  const portBreakdown = useMemo(() => {
    const ports = new Map<string, { port: number; protocol: string | null; totalBytes: number; rxBytes: number; txBytes: number }>();
    for (const dest of trafficData?.topDestinations ?? []) {
      if (dest.port === null) continue;
      const key = `${dest.port}:${dest.protocol ?? ''}`;
      const entry = ports.get(key) ?? { port: dest.port, protocol: dest.protocol, totalBytes: 0, rxBytes: 0, txBytes: 0 };
      entry.totalBytes += dest.totalBytes;
      entry.rxBytes += dest.rxBytes;
      entry.txBytes += dest.txBytes;
      ports.set(key, entry);
    }
    return [...ports.values()].sort((a, b) => b.totalBytes - a.totalBytes).slice(0, 8);
  }, [trafficData]);

  const activeSessionsCount = useMemo(() => sessions?.filter(s => !s.disconnectedAt).length ?? 0, [sessions]);

  return (
    <DetailPanel
      expanded={expanded}
      onToggleExpand={onToggleExpand}
      onClose={onClose}
    >

      <div className={styles.detailHeader}>
        <span className={`${styles.statusDot} ${client.isConnected ? styles.online : styles.offline}`} />
        <DeviceIcon icon={effectiveIcon(client)} size={24} />
        <div className={styles.detailHeaderInfo}>
          <span className={styles.detailHeaderName} title={name}>{name}</span>
          <span className={styles.detailHeaderMac} title={client.macAddress}>{macTailValue}</span>
        </div>
      </div>

      {/* Status badge */}
      <div className={styles.connectionStatus}>
        <span className={`${styles.statusBadge} ${client.isConnected ? styles.statusOnline : styles.statusOffline}`}>
          {client.isConnected ? 'Connected' : 'Disconnected'}
        </span>
        <span className={styles.lastSeenText}>
          {client.isConnected ? 'Active now' : <>Last seen <LiveTimeAgo dateStr={client.lastSeenAt} /></>}
        </span>
      </div>

      {/* Tabs */}
      <div className={styles.detailTabs}>
        <Tabs
          size="small"
          value={activeTab}
          onChange={setActiveTab}
          items={[
            { id: 'overview', label: 'Overview', icon: mdiPulse },
            { id: 'traffic', label: 'Traffic', icon: mdiEarth },
            { id: 'destinations', label: 'Details', icon: mdiClock },
            { id: 'sessions', label: 'Sessions', icon: mdiHistory },
          ]}
        />
      </div>

      {/* Overview Tab */}
      {activeTab === 'overview' && (
        <>
          <div className={styles.identityStrip}>
            <div className={styles.identityCard}>
              <span className={styles.identityLabel}>Identifier</span>
              <span className={`${styles.identityValuePrimary} mono`} title={client.macAddress}>{macTailValue}</span>
            </div>
            <div className={styles.identityCard}>
              <span className={styles.identityLabel}>Hostname</span>
              <span className={styles.identityValueMuted} title={client.hostname ?? '—'}>{client.hostname ?? '—'}</span>
            </div>
            <div className={styles.identityCard}>
              <span className={styles.identityLabel}>Address</span>
              <span className={`${styles.identityValueMuted} mono`} title={client.ipAddress ?? '—'}>{client.ipAddress ?? '—'}</span>
            </div>
          </div>

          <div className={styles.summaryStrip}>
            <div className={styles.summaryCard}>
              <span className={styles.summaryLabel}>Download</span>
              <span className={`${styles.summaryValue} ${styles.download}`}><LiveNumber value={client.rxRate} format={formatBitsPerSec} /></span>
            </div>
            <div className={styles.summaryCard}>
              <span className={styles.summaryLabel}>Upload</span>
              <span className={`${styles.summaryValue} ${styles.upload}`}><LiveNumber value={client.txRate} format={formatBitsPerSec} /></span>
            </div>
            <div className={styles.summaryCard}>
              <span className={styles.summaryLabel}>Total Usage</span>
              <span className={styles.summaryValue}><LiveNumber value={client.txBytes + client.rxBytes} format={formatBytes} /></span>
            </div>
            <div className={styles.summaryCard}>
              <span className={styles.summaryLabel}>Known Duration</span>
              <span className={styles.summaryValue}>{formatConnectionDuration(client.firstSeenAt, client.lastSeenAt)}</span>
            </div>
          </div>

          <div className={styles.detailSection}>
            <div className={styles.detailGrid}>
              <div className={styles.detailGridItem}>
                <span className={styles.detailGridLabel}>Full MAC Address</span>
                <span className={`${styles.detailGridValue} mono`} title={client.macAddress}>{client.macAddress}</span>
              </div>
              {client.ipv6Address && (() => {
                const addrs = client.ipv6Address!.split(',');
                return addrs.map((addr, i) => (
                  <div key={i} className={styles.detailGridItem}>
                    <span className={styles.detailGridLabel}>{i === 0 ? `IPv6 Address${addrs.length > 1 ? 'es' : ''}` : ''}</span>
                    <span className={`${styles.detailGridValue} mono`}>{addr}</span>
                  </div>
                ));
              })()}
              <div className={styles.detailGridItem}>
                <span className={styles.detailGridLabel}>Vendor</span>
                <span className={styles.detailGridValue}>
                  <VendorLabel client={client} />
                </span>
              </div>
              {client.dhcpVendorClass && (
                <div className={styles.detailGridItem}>
                  <span className={styles.detailGridLabel}>DHCP Class</span>
                  <span className={`${styles.detailGridValue} mono`}>{client.dhcpVendorClass}</span>
                </div>
              )}
              <div className={styles.detailGridItem}>
                <span className={styles.detailGridLabel}>Source</span>
                <SourceBadge source={displaySource(client)} />
              </div>
              <div className={styles.detailGridItem}>
                <span className={styles.detailGridLabel}>Connection</span>
                <span className={styles.detailGridValue}>{getConnectionLabel(client)}</span>
              </div>
              {isWirelessClient(client) && (
                <>
                  {client.wifiTechnology && (
                    <div className={styles.detailGridItem}>
                      <span className={styles.detailGridLabel}>WiFi</span>
                      <span className={styles.detailGridValue}>{formatWifiTech(client.wifiTechnology)}</span>
                    </div>
                  )}
                  {client.wifiChannel !== null && (
                    <div className={styles.detailGridItem}>
                      <span className={styles.detailGridLabel}>Channel</span>
                      <span className={styles.detailGridValue}>{formatChannel(client.wifiChannel)}</span>
                    </div>
                  )}
                  {client.signal !== null && (
                    <div className={styles.detailGridItem}>
                      <span className={styles.detailGridLabel}>Experience</span>
                      <span className={`${styles.detailGridValue} ${styles.experience} ${styles[`exp${getExperience(client.signal)}`]}`}>
                        {getExperience(client.signal)}
                      </span>
                    </div>
                  )}
                </>
              )}
              {client.uptimeSeconds != null && client.uptimeSeconds > 0 && (
                <div className={styles.detailGridItem}>
                  <span className={styles.detailGridLabel}>Uptime</span>
                  <span className={styles.detailGridValue}>{formatUptime(client.uptimeSeconds)}</span>
                </div>
              )}
              <div className={styles.detailGridItem}>
                <span className={styles.detailGridLabel}>First Seen</span>
                <span className={styles.detailGridValue}>{new Date(client.firstSeenAt).toLocaleString()}</span>
              </div>
              <div className={styles.detailGridItem}>
                <span className={styles.detailGridLabel}>Last Seen</span>
                <span className={styles.detailGridValue}>{new Date(client.lastSeenAt).toLocaleString()}</span>
              </div>
              <div className={styles.detailGridItem}>
                <span className={styles.detailGridLabel}>Known Duration</span>
                <span className={styles.detailGridValue}>{formatConnectionDuration(client.firstSeenAt, client.lastSeenAt)}</span>
              </div>
            </div>
          </div>

          {/* Live bandwidth */}
          <div className={styles.detailSection}>
            <div className={styles.detailSectionTitle}>Live Bandwidth</div>
            <div className={styles.detailBandwidth}>
              <div className={styles.bandwidthItem}>
                <span className={styles.bandwidthLabel}>Download</span>
                <span className={`${styles.bandwidthValue} ${styles.download}`}>
                  <MdiIcon path={mdiArrowDown} size={12} />
                  <LiveNumber value={client.rxRate} format={formatBitsPerSec} />
                </span>
              </div>
              <div className={styles.bandwidthItem}>
                <span className={styles.bandwidthLabel}>Upload</span>
                <span className={`${styles.bandwidthValue} ${styles.upload}`}>
                  <MdiIcon path={mdiArrowUp} size={12} />
                  <LiveNumber value={client.txRate} format={formatBitsPerSec} />
                </span>
              </div>
            </div>
          </div>

          {/* Throughput graph */}
          <ClientTrafficGraph clientId={client.id} />

          {(client.txBytes + client.rxBytes) > 0 && (
            <div className={styles.detailSection}>
              <div className={styles.detailSectionTitle}>Total Usage</div>
              <div className={styles.usageBar}>
                <div className={styles.usageItem}>
                  <span className={styles.usageLabel}>Total</span>
                  <span className={styles.usageValue}>{formatBytes(client.txBytes + client.rxBytes)}</span>
                </div>
                <div className={styles.usageItem}>
                  <span className={styles.usageLabel}>Downloaded</span>
                  <span className={`${styles.usageValue} ${styles.download}`}>
                    <MdiIcon path={mdiArrowDown} size={11} />{formatBytes(client.rxBytes)}
                  </span>
                </div>
                <div className={styles.usageItem}>
                  <span className={styles.usageLabel}>Uploaded</span>
                  <span className={`${styles.usageValue} ${styles.upload}`}>
                    <MdiIcon path={mdiArrowUp} size={11} />{formatBytes(client.txBytes)}
                  </span>
                </div>
              </div>
            </div>
          )}

          <div className={styles.detailSectionEdit}>
            <div className={styles.editSectionTitle}>Edit</div>
            <div className={styles.editField}>
              <label className={styles.editLabel}>Display Name</label>
              <input
                className={styles.editInput}
                value={editName}
                onChange={(e) => setEditName(e.target.value)}
                placeholder={client.hostname ?? client.macAddress}
              />
            </div>
            <div className={styles.editField}>
              <label className={styles.editLabel}>Icon</label>
              <div className={styles.iconGrid}>
                {ALL_ICONS.map((ic) => (
                  <button
                    key={ic}
                    type="button"
                    className={`${styles.iconOption} ${editIcon === ic ? styles.iconSelected : ''}`}
                    onClick={() => setEditIcon(ic)}
                    title={ic}
                  >
                    <DeviceIcon icon={ic} size={18} />
                  </button>
                ))}
              </div>
            </div>
            <Button
              onClick={() => updateMut.mutate({ displayName: editName || undefined, icon: editIcon })}
              disabled={updateMut.isPending}
            >
              {updateMut.isPending ? 'Saving...' : 'Save'}
            </Button>
          </div>
        </>
      )}

      {(activeTab === 'traffic' || activeTab === 'destinations') && (
        <ClientTimeline
          clientId={client.id}
          hours={hours}
          externalOnly={externalOnly}
          sessions={sessions}
          selection={timeWindow}
          onSelect={(w) => setPicked(w ? { hours, window: w } : null)}
        />
      )}

      {/* Traffic Tab */}
      {activeTab === 'traffic' && (
        <>
          {trafficLoading ? (
            <div className={styles.detailSection}>
              <div className={styles.detailSectionTitle}>
                <Skeleton width={160} height={12} />
              </div>
              <TrafficServiceCardSkeletons count={4} />
            </div>
          ) : trafficData && trafficData.applications.length > 0 ? (
            <div className={styles.detailSection}>
              <div className={styles.detailSectionTitle}>
                Applications ({rangeLabel})
                {' — '}
                <span className={styles.download}><MdiIcon path={mdiArrowDown} size={9} />{formatBytes(trafficData.totalRxBytes)}</span>
                {' '}
                <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={9} />{formatBytes(trafficData.totalTxBytes)}</span>
              </div>
              <div className={styles.trafficServiceGrid}>
                {trafficData.applications.map((a) => {
                  const primaryCategory = a.topDestinations
                    ?.map(dest => dest.domain ? getDomainCategory(dest.domain) : null)
                    .find(Boolean) ?? null;

                  return (
                    <div key={a.application} className={styles.trafficServiceCard}>
                      <div className={styles.trafficServiceHeader}>
                        <div className={styles.trafficServiceIdentity}>
                          <AppIcon name={a.application} size={16} />
                          <div className={styles.trafficServiceTitleWrap}>
                            <span className={styles.trafficServiceTitle}>{a.application}</span>
                            <div className={styles.trafficServiceMetaRow}>
                              <span className={styles.trafficServiceMeta}>{formatShare(a.percentage, a.totalBytes)} of traffic</span>
                              {primaryCategory && (
                                <span
                                  className={styles.trafficServiceCategory}
                                  style={{ borderColor: `${primaryCategory.color}55`, color: primaryCategory.color }}
                                >
                                  {primaryCategory.name}
                                </span>
                              )}
                            </div>
                          </div>
                        </div>
                        <div className={styles.trafficServiceStats}>
                          <span className={styles.trafficServiceTotal}>{formatBytes(a.totalBytes)}</span>
                          <div className={styles.detailItemStats}>
                            <span className={styles.download}><MdiIcon path={mdiArrowDown} size={10} />{formatBytes(a.rxBytes)}</span>
                            <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={10} />{formatBytes(a.txBytes)}</span>
                          </div>
                        </div>
                      </div>

                      <div className={styles.trafficShareBar} aria-hidden="true">
                        <div
                          className={styles.trafficShareFill}
                          style={{ width: `${Math.max(a.percentage, a.totalBytes > 0 ? 1 : 0)}%`, background: primaryCategory?.color }}
                        />
                      </div>

                      {a.topDestinations && a.topDestinations.length > 0 && (
                        <div className={styles.destListCompact}>
                          {a.topDestinations.slice(0, 4).map((d, i) => {
                            const domain = d.domain;
                            const faviconDomains = buildFaviconDomains(domain, d.asn);
                            const portLabel = formatPortLabel(d.port, d.protocol);
                            const protocolLabel = formatProtocolLabel(d.protocol);
                            return (
                              <div key={i} className={styles.destRowCompact}>
                                <div className={styles.destRowInfo}>
                                  {faviconDomains.length > 0 && (
                                    <FaviconImg
                                      domain={faviconDomains[0]}
                                      fallbackDomains={faviconDomains.slice(1)}
                                      size={14}
                                    />
                                  )}
                                  <span className={styles.destRowDomain} title={domain || d.ip || 'Unknown'}>{domain || d.ip || 'Unknown'}</span>
                                  <span className={styles.destRowTotal}>{formatBytes(d.rxBytes + d.txBytes)}</span>
                                </div>
                                <div className={styles.destRowDetail}>
                                  {protocolLabel && <span className={`${styles.protocolBadge} ${getPortBadgeClass(d.protocol)}`}>{protocolLabel}</span>}
                                  {portLabel && <span className={`${styles.portBadge} ${getPortBadgeClass(d.protocol)}`}>{portLabel}</span>}
                                  {d.ip && domain && <span className={styles.destRowIpInline} title={d.ip}>{d.ip}</span>}
                                  <span className={styles.destRowBytes}>
                                    <span className={styles.download}>↓{formatBytes(d.rxBytes)}</span>
                                    <span className={styles.upload}>↑{formatBytes(d.txBytes)}</span>
                                  </span>
                                </div>
                              </div>
                            );
                          })}
                        </div>
                      )}

                      {(a.topDestinations?.length ?? 0) > 4 && (
                        <div className={styles.trafficServiceFooter}>
                          <span className={styles.trafficServiceHint}>
                            +{a.topDestinations!.length - 4} more destination{a.topDestinations!.length - 4 === 1 ? '' : 's'}
                          </span>
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            </div>
          ) : (
            <div className={styles.emptyTab}>
              <MdiIcon path={mdiEarth} size={20} className={styles.emptyTabIcon} />
              <span>No traffic data for {rangeLabel}</span>
            </div>
          )}
        </>
      )}

      {/* Destinations Tab */}
      {activeTab === 'destinations' && (
        <>
          {trafficLoading ? (
            <div className={styles.detailSection}>
              <div className={styles.detailSectionTitle}>
                <Skeleton width={180} height={12} />
              </div>
              <DestCardSkeletons count={5} />
            </div>
          ) : trafficData && trafficData.topDestinations && trafficData.topDestinations.length > 0 ? (
            <div className={styles.detailSection}>
              <div className={styles.detailSectionTitle}>
                Top Destinations ({rangeLabel})
                {' — '}
                <span className={styles.download}><MdiIcon path={mdiArrowDown} size={9} />{formatBytes(trafficData.totalRxBytes)}</span>
                {' '}
                <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={9} />{formatBytes(trafficData.totalTxBytes)}</span>
              </div>
              {portBreakdown.length > 0 && (
                <div className={styles.portSummary}>
                  <div className={styles.portSummaryTitle}>Ports</div>
                  <div className={styles.portSummaryList}>
                    {portBreakdown.map((port) => (
                      <div key={`${port.port}:${port.protocol ?? ''}`} className={styles.portSummaryItem}>
                        {formatProtocolLabel(port.protocol) && (
                          <span className={`${styles.protocolBadge} ${getPortBadgeClass(port.protocol)}`}>
                            {formatProtocolLabel(port.protocol)}
                          </span>
                        )}
                        <span className={`${styles.portBadge} ${getPortBadgeClass(port.protocol)}`}>{formatPortLabel(port.port, port.protocol)}</span>
                        <span className={styles.portSummaryBytes}>{formatBytes(port.totalBytes)}</span>
                      </div>
                    ))}
                  </div>
                </div>
              )}
              <div className={styles.destCards}>
                {trafficData.topDestinations.map((d, i) => {
                  const domain = d.domain;
                  const category = domain ? getDomainCategory(domain) : null;
                  const faviconDomains = buildFaviconDomains(domain, d.asn);
                  const total = d.rxBytes + d.txBytes;
                  const maxTotal = trafficData.topDestinations[0].rxBytes + trafficData.topDestinations[0].txBytes;
                  const pct = maxTotal > 0 ? (total / maxTotal) * 100 : 0;
                  const rxPct = total > 0 ? (d.rxBytes / total) * 100 : 50;
                  const portLabel = formatPortLabel(d.port, d.protocol);
                  const protocolLabel = formatProtocolLabel(d.protocol);
                  return (
                    <div key={i} className={styles.destCard}>
                      <div className={styles.destCardHeader}>
                        <span className={styles.destCardRank}>#{i + 1}</span>
                        {faviconDomains.length > 0 && (
                          <FaviconImg
                            domain={faviconDomains[0]}
                            fallbackDomains={faviconDomains.slice(1)}
                            size={16}
                          />
                        )}
                        <div className={styles.destCardName}>
                          <div className={styles.destCardTitleRow}>
                            <span className={styles.destCardDomain} title={domain || d.ip || 'Unknown'}>
                              {domain || d.ip || 'Unknown'}
                            </span>
                          </div>
                          {d.ip && (
                            <span className={`${styles.destCardIp} mono`} title={d.ip}>{d.ip}</span>
                          )}
                        </div>
                        <span className={styles.destCardTotal}>{formatBytes(total)}</span>
                      </div>
                      <div className={styles.destCardBar}>
                        <div className={styles.destCardBarTrack}>
                          <div
                            className={styles.destCardBarRx}
                            style={{ width: `${pct * (rxPct / 100)}%` }}
                          />
                          <div
                            className={styles.destCardBarTx}
                            style={{ width: `${pct * ((100 - rxPct) / 100)}%` }}
                          />
                        </div>
                      </div>
                      <div className={styles.destCardMetaRow}>
                        <span className={styles.destMetaChip}>Rank #{i + 1}</span>
                        {category && (
                          <span className={styles.destMetaChip} style={{ borderColor: `${category.color}55`, color: category.color }}>
                            {category.name}
                          </span>
                        )}
                        {protocolLabel && <span className={`${styles.protocolBadge} ${getPortBadgeClass(d.protocol)}`}>{protocolLabel}</span>}
                        {portLabel && <span className={`${styles.portBadge} ${getPortBadgeClass(d.protocol)}`}>Port {portLabel}</span>}
                        {d.asn && <span className={styles.destMetaChip} title={d.asn}><AsnIcon asName={d.asn} size={11} />{d.asn}</span>}
                      </div>
                      <div className={styles.destCardStats}>
                        <span className={styles.download}><MdiIcon path={mdiArrowDown} size={10} />{formatBytes(d.rxBytes)}</span>
                        <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={10} />{formatBytes(d.txBytes)}</span>
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          ) : (
            <div className={styles.emptyTab}>
              <MdiIcon path={mdiClock} size={20} className={styles.emptyTabIcon} />
              <span>No destination data for {rangeLabel}</span>
            </div>
          )}
        </>
      )}

      {/* Sessions Tab */}
      {activeTab === 'sessions' && (
        <>
          {sessions && sessions.length > 0 ? (
            <div className={styles.detailSection}>
              <div className={styles.detailSectionTitle}>
                Connection History
                {' — '}
                <span className={styles.sessionSummaryText}>{activeSessionsCount} active / {sessions.length} total</span>
              </div>
              <div className={styles.sessionList}>
                {sessions.map((s, i) => {
                  // Sessions are newest first: the next one is the session before this
                  const earlierHost = sessions[i + 1]?.hostname;
                  const machineChanged = !!s.hostname && !!earlierHost && s.hostname.toLowerCase() !== earlierHost.toLowerCase();
                  const duration = s.disconnectedAt
                    ? formatConnectionDuration(s.connectedAt, s.disconnectedAt)
                    : formatConnectionDuration(s.connectedAt, new Date().toISOString());
                  const isActive = !s.disconnectedAt;
                  return (
                    <div key={s.id} className={styles.sessionItem}>
                      <div className={styles.sessionHeader}>
                        <div className={styles.sessionHeaderLeft}>
                          <span className={`${styles.sessionDot} ${isActive ? styles.online : styles.offline}`} />
                          <span className={styles.sessionTime}>
                            {new Date(s.connectedAt).toLocaleString()}
                          </span>
                        </div>
                        <span className={styles.sessionDuration}>{duration}</span>
                      </div>
                      <div className={styles.sessionMetaGrid}>
                        <div className={styles.sessionMetaItem}>
                          <span className={styles.sessionMetaLabel}>IP Address</span>
                          <span className={`${styles.sessionMetaValue} mono`}>{s.ipAddress ?? '—'}</span>
                        </div>
                        <div className={styles.sessionMetaItem}>
                          <span className={styles.sessionMetaLabel}>Interface</span>
                          <span className={styles.sessionMetaValue}>{s.interface ?? '—'}</span>
                        </div>
                        <div className={styles.sessionMetaItem}>
                          <span className={styles.sessionMetaLabel}>Signal</span>
                          <span className={styles.sessionMetaValue}>{s.signal != null ? `${s.signal} dBm` : '—'}</span>
                        </div>
                        <div className={styles.sessionMetaItem}>
                          <span className={styles.sessionMetaLabel}>Hostname</span>
                          <span className={styles.sessionMetaValue} title={machineChanged ? `Different machine than the session before (${earlierHost})` : undefined}>
                            {s.hostname ?? '—'}{machineChanged && <span className={styles.sessionMachineChanged}> · new machine</span>}
                          </span>
                        </div>
                      </div>
                      {(s.txBytes > 0 || s.rxBytes > 0) && (
                        <div className={styles.sessionTraffic}>
                          <span className={styles.download}><MdiIcon path={mdiArrowDown} size={10} />{formatBytes(s.rxBytes)}</span>
                          <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={10} />{formatBytes(s.txBytes)}</span>
                          <span className={styles.sessionTotal}>{formatBytes(s.txBytes + s.rxBytes)}</span>
                        </div>
                      )}
                      <div className={styles.sessionFooter}>
                        {s.disconnectedAt ? (
                          <span className={styles.sessionDisconnect}>
                            Disconnected {new Date(s.disconnectedAt).toLocaleString()}
                          </span>
                        ) : (
                          <span className={styles.sessionDisconnect}>Still connected</span>
                        )}
                        <span className={styles.sessionKnownDuration}>Known for {duration}</span>
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          ) : (
            <div className={styles.emptyTab}>
              <MdiIcon path={mdiHistory} size={20} className={styles.emptyTabIcon} />
              <span>No session history yet</span>
            </div>
          )}
        </>
      )}
    </DetailPanel>
  );
}

function ClientRow({ client: c, active, onClick }: { client: ClientDto; active: boolean; onClick: () => void }) {
  const name = c.displayName || c.hostname || c.macAddress;
  const suffix = macSuffix(c.macAddress);
  const connectionLabel = getConnectionLabel(c);

  return (
    <tr className={`${styles.clickableRow} ${active ? styles.activeRow : ''}`} onClick={onClick}>
      <td className={styles.nameCell}>
        <span className={`${styles.statusDot} ${styles.nameDot} ${c.isConnected ? styles.online : styles.offline}`} />
        <DeviceIcon icon={effectiveIcon(c)} size={16} className={styles.nameIcon} />
        <span className={styles.clientName} title={name}>{name}</span>
        {' '}
        <span className={styles.macSuffix}>{suffix}</span>
      </td>
      <td className={styles.vendorCell} title={c.macVendor ?? (c.isRandomizedMac ? PRIVATE_MAC_HINT : '')}>
        <VendorLabel client={c} />
      </td>
      <td className={styles.connectionCell}>
        <span className={styles.connectionIcon}>
          {c.isWired === false ? <MdiIcon path={mdiWifi} size={12} /> : <MdiIcon path={mdiEthernet} size={12} />}
        </span>
        {connectionLabel}
      </td>
      <td className={`${styles.ipCell} mono`}>
        <div className={styles.ipCellContent}>
          <span className={styles.ipCellText}>{c.ipAddress ?? '—'}</span>
          {c.ipv6Address && (() => {
            const addrs = c.ipv6Address!.split(',');
            return <span className={styles.ipv6Badge} title={addrs.join('\n')}>+{addrs.length} IP</span>;
          })()}
        </div>
      </td>
      <td className={`${styles.bandwidthCell} mono`}>
        <LiveNumber value={c.txRate + c.rxRate} format={formatBitsPerSec} />
      </td>
      <td className={`${styles.bandwidthCell} mono`}>
        {(c.txBytes + c.rxBytes) > 0 ? <LiveNumber value={c.txBytes + c.rxBytes} format={formatBytes} /> : '—'}
      </td>
      <td className={`${styles.bandwidthCell} mono`}>
        <span className={styles.download}>
          <MdiIcon path={mdiArrowDown} size={11} />
          <LiveNumber value={c.rxRate} format={formatBitsPerSec} />
        </span>
      </td>
      <td className={`${styles.bandwidthCell} mono`}>
        <span className={styles.upload}>
          <MdiIcon path={mdiArrowUp} size={11} />
          <LiveNumber value={c.txRate} format={formatBitsPerSec} />
        </span>
      </td>
    </tr>
  );
}
