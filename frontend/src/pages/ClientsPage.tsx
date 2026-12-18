import { useState, useMemo } from 'react';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { api, type ClientDto } from '../api';
import { Card, StatCard, EmptyState, SkeletonStatRow, SkeletonTable, SearchInput, Select, LiveNumber, LoadError } from '../components/ui';
import { formatBitsPerSec, compareSortValues } from '../utils';
import { MdiIcon } from '../components/MdiIcon';
import { mdiAccountMultiple } from '@mdi/js';
import { TimeRangeSelector, ExternalTrafficToggle, useExternalOnly, useTimeRange } from '../components/TimeRangeSelector';
import { useResizableColumns } from '../hooks/useResizableColumns';
import { SortableHeader } from '../components/SortableHeader';
import { ExportButton } from '../components/ExportButton';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { LivePauseButton } from '../components/LivePauseButton';
import { useLivePaused } from '../hooks/useLivePause';
import { useUrlNumberState, useUrlState, useDetailSelection } from '../hooks/useUrlState';
import { useIsMobile } from '../hooks/useIsMobile';
import { useTableSort } from '../hooks/useTableSort';
import { MobileList, MobileSortBar, MobileFilters } from '../components/MobileList';
import styles from './ClientsPage.module.css';
import { ClientDetailPanel } from './clients/ClientDetailPanel';
import { ClientListRow, ClientRow } from './clients/ClientRows';
import { type SortKey, isWirelessClient, getConnectionLabel } from './clients/clientFormat';

/** Numeric columns start sorted highest-first when newly selected. */
const NUMERIC_SORT_KEYS = new Set<SortKey>(['rxRate', 'txRate', 'activity', 'total']);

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
  // Kept in the URL, so a duplicate IP address issue can link to the clients using the address
  const [searchParam, setSearch] = useUrlState('q');
  const search = searchParam ?? '';
  const [sourceFilter, setSourceFilter] = useState<string>('');
  const [selectedClientId] = useUrlNumberState('client');
  const detail = useDetailSelection();
  const isMobile = useIsMobile();
  // Selecting a different client resets the detail panel back to its first tab.
  const selectClient = (id: number | null) => {
    if (id === null) detail.close({ client: null, tab: null });
    else detail.open({ client: String(id), tab: null });
  };
  const [detailExpanded, setDetailExpanded] = useState(false);
  const { sortKey, sortDir, toggleSort } = useTableSort<SortKey>('name', 'asc', key => (NUMERIC_SORT_KEYS.has(key) ? 'desc' : 'asc'));
  const [hours, setHours] = useTimeRange();
  const [externalOnly, setExternalOnly] = useExternalOnly();
  const paused = useLivePaused();

  const { data: clients, isLoading, error, refetch } = useQuery({
    queryKey: ['clients', search, sourceFilter],
    queryFn: () => api.getClients(search || undefined, sourceFilter || undefined),
    refetchInterval: paused ? false : 5_000,
    refetchOnWindowFocus: !paused,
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
        return compareSortValues(av, bv, sortDir);
      });
  }, [clients, sortKey, sortDir, hours]);

  // Always derive selectedClient from fresh query data so the detail panel stays up-to-date
  const selectedClient = useMemo(() => {
    if (selectedClientId === null || !clients) return null;
    return clients.find(c => c.id === selectedClientId) ?? null;
  }, [clients, selectedClientId]);

  const { widths: colWidths, startResize, activeCol } = useResizableColumns('clients-cols', [200, 120, 110, 130, 90, 90, 90, 90]);
  // With the detail panel open the table is narrower: vendor, activity and total give way (the panel shows them)
  const hiddenCols = useMemo(() => new Set<number>(selectedClient && !detailExpanded ? [1, 4, 5] : []), [selectedClient, detailExpanded]);

  return (
    <div className={styles.page}>
      <PageHeader title="Clients" icon={mdiAccountMultiple} subtitle="Devices seen on the network">
        <SearchInput
          className={styles.searchInput}
          placeholder="Search by IP, MAC, name, or vendor..."
          value={search}
          onChange={setSearch}
        />
        <MobileFilters count={sourceFilter ? 1 : 0} onReset={() => setSourceFilter('')}>
          <Select
            size="small"
            label={isMobile ? 'Source' : undefined}
            className={styles.filterSelect}
            value={sourceFilter}
            onChange={(e) => setSourceFilter(e.target.value)}
          >
            <option value="">All Sources</option>
            <option value="Mikrotik">Mikrotik</option>
            <option value="UniFi">UniFi</option>
            <option value="Multiple">Multiple</option>
          </Select>
        </MobileFilters>
        <ExternalTrafficToggle value={externalOnly} onChange={setExternalOnly} />
        <TimeRangeSelector value={hours} onChange={setHours} />
        <ExportButton csvUrl={api.exportClientsCsv()} jsonUrl={api.exportClientsJson()} />
        <LivePauseButton paused={paused} queryKeys={['clients']} />
        <RefreshButton queryKeys={['clients', 'client-traffic', 'client-sessions', 'client-timeline']} />
      </PageHeader>

      {isLoading && <SkeletonStatRow count={5} className={`${styles.stats} stat-strip`} />}
      {sorted.length > 0 && (
        <div className={`${styles.stats} stat-strip`}>
          <StatCard label="Total" value={sorted.length} />
          <StatCard label="Online" value={<span className={styles.onlineStat}><LiveNumber value={sorted.filter(c => c.isConnected).length} /></span>} />
          <StatCard label="Wired" value={sorted.filter(c => !isWirelessClient(c)).length} />
          <StatCard label="Wireless" value={sorted.filter(isWirelessClient).length} />
          <StatCard label="Total activity" value={<LiveNumber value={sorted.reduce((sum, c) => sum + c.txRate + c.rxRate, 0)} format={formatBitsPerSec} />} />
        </div>
      )}

      <div className={`${styles.splitLayout} ${detailExpanded ? styles.splitExpanded : ''}`}>
        <div className={styles.splitMain}>
          <Card>
            {isLoading ? (
              <SkeletonTable cols={8} rows={10} />
            ) : error && !clients ? (
              <LoadError what="clients" error={error} onRetry={() => void refetch()} />
            ) : sorted.length === 0 ? (
              <EmptyState icon={<MdiIcon path={mdiAccountMultiple} size={24} />} title="No clients" description="Clients will appear once devices are connected and polled." />
            ) : isMobile ? (
              <>
                <MobileSortBar
                  summary={`${sorted.length} clients`}
                  options={CLIENT_SORT_OPTIONS}
                  sortKey={sortKey}
                  sortDir={sortDir}
                  onToggleSort={toggleSort}
                />
                <MobileList label="Clients">
                  {sorted.map((c) => (
                    <ClientListRow key={c.id} client={c} sortKey={sortKey} onClick={() => selectClient(c.id)} />
                  ))}
                </MobileList>
              </>
            ) : (
              <div className={styles.tableWrap}>
                <table className={styles.table} style={{ width: colWidths.reduce((a, b, i) => a + (hiddenCols.has(i) ? 0 : b), 0), minWidth: '100%' }}>
                  <colgroup>
                    {colWidths.map((w, i) => hiddenCols.has(i) ? null : <col key={i} style={{ width: w }} />)}
                  </colgroup>
                  <thead>
                    <tr>
                      <SortableHeader label="Name" sortId="name" colIndex={0} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                      {!hiddenCols.has(1) && <SortableHeader label="Vendor" sortId="vendor" colIndex={1} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />}
                      <SortableHeader label="Connection" sortId="connection" colIndex={2} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                      <SortableHeader label="IP Address" sortId="ipAddress" colIndex={3} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                      {!hiddenCols.has(4) && <SortableHeader label="Activity" sortId="activity" align="right" colIndex={4} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />}
                      {!hiddenCols.has(5) && <SortableHeader label="Total" sortId="total" align="right" colIndex={5} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />}
                      <SortableHeader label="Download" sortId="rxRate" align="right" colIndex={6} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                      <SortableHeader label="Upload" sortId="txRate" align="right" colIndex={7} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                    </tr>
                  </thead>
                  <tbody>
                    {sorted.map((c) => (
                      <ClientRow
                        key={c.id}
                        client={c}
                        hiddenCols={hiddenCols}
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

const CLIENT_SORT_OPTIONS: readonly { id: SortKey; label: string }[] = [
  { id: 'name', label: 'Name' },
  { id: 'activity', label: 'Activity' },
  { id: 'rxRate', label: 'Download' },
  { id: 'txRate', label: 'Upload' },
  { id: 'total', label: 'Total' },
  { id: 'ipAddress', label: 'IP address' },
  { id: 'vendor', label: 'Vendor' },
  { id: 'connection', label: 'Connection' },
];
