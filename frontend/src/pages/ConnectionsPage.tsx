import { useCallback, useMemo, useRef, useState } from 'react';
import { useQuery, keepPreviousData } from '@tanstack/react-query';
import { api, type ActiveConnectionDto } from '../api';
import { Card, EmptyState, SkeletonTable } from '../components/ui';
import { MdiIcon } from '../components/MdiIcon';
import { mdiSwapHorizontal, mdiMagnify, mdiArrowDown, mdiArrowUp, mdiRouter } from '@mdi/js';
import { AppIcon, FaviconImg } from '../components/AppIcons';
import { DeviceIcon } from '../components/DeviceIcon';
import { formatBytes, formatBitsPerSec, buildFaviconDomains } from '../utils';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { SortableHeader } from '../components/SortableHeader';
import { useResizableColumns } from '../hooks/useResizableColumns';
import { useUrlState } from '../hooks/useUrlState';
import styles from './ConnectionsPage.module.css';

type SortKey = 'client' | 'destination' | 'application' | 'protocol' | 'port' | 'sourcePort' | 'asn' | 'connections' | 'rxBytes' | 'txBytes' | 'totalBytes' | 'rate';
type SortDir = 'asc' | 'desc';

const REFRESH_MS = 5_000;

/** How long a connection may stay idle before it drops off the list. */
const IDLE_LIMITS = [
    { label: '5s', value: '5' },
    { label: '15s', value: '15' },
    { label: '1m', value: '60' },
    { label: '5m', value: '300' },
    { label: 'Keep all', value: '0' },
];
const DEFAULT_IDLE_LIMIT = '5';

// Client, destination and ASN share any width left over on wide screens
const FLEX_COLUMNS = [0, 1, 6];

function formatSeconds(seconds: number | null): string {
    if (seconds === null || seconds < 0) return '—';
    if (seconds < 60) return `${Math.round(seconds)}s`;
    if (seconds < 3600) return `${Math.floor(seconds / 60)}m ${Math.round(seconds % 60)}s`;
    if (seconds < 86400) return `${Math.floor(seconds / 3600)}h ${Math.floor((seconds % 3600) / 60)}m`;
    return `${Math.floor(seconds / 86400)}d ${Math.floor((seconds % 86400) / 3600)}h`;
}

function clientLabel(c: ActiveConnectionDto): string {
    return c.clientName ?? c.clientIp;
}

function destinationLabel(c: ActiveConnectionDto): string {
    return c.domain ?? c.peerIp;
}

function getSortValue(c: ActiveConnectionDto, key: SortKey): string | number {
    switch (key) {
        case 'client': return clientLabel(c).toLowerCase();
        case 'destination': return destinationLabel(c).toLowerCase();
        case 'application': return c.application.toLowerCase();
        case 'protocol': return c.protocol.toLowerCase();
        case 'port': return c.port ?? -1;
        case 'sourcePort': return c.sourcePort ?? -1;
        case 'asn': return (c.asName ?? '').toLowerCase();
        case 'connections': return c.connectionCount;
        case 'rxBytes': return c.rxBytes;
        case 'txBytes': return c.txBytes;
        case 'totalBytes': return c.totalBytes;
        case 'rate': return c.txRate + c.rxRate;
        default: return 0;
    }
}

export function ConnectionsPage() {
    const [sortKey, setSortKey] = useState<SortKey>('totalBytes');
    const [sortDir, setSortDir] = useState<SortDir>('desc');
    const [clientFilter, setClientFilter] = useUrlState('client');
    const [protocolFilter, setProtocolFilter] = useUrlState('protocol');
    const [portFilter, setPortFilter] = useUrlState('port');
    const [asnFilter, setAsnFilter] = useUrlState('asn');
    const [idleLimit, setIdleLimit] = useUrlState('idle', DEFAULT_IDLE_LIMIT);

    const { data, isLoading } = useQuery({
        queryKey: ['connections-active', idleLimit],
        queryFn: () => api.getActiveConnections(2000, Number(idleLimit ?? DEFAULT_IDLE_LIMIT)),
        refetchInterval: REFRESH_MS,
        placeholderData: keepPreviousData,
    });

    const connections = useMemo(() => data ?? [], [data]);

    const protocols = useMemo(
        () => [...new Set(connections.map(c => c.protocol))].sort((a, b) => a.localeCompare(b)),
        [connections],
    );

    const asns = useMemo(
        () => [...new Set(connections.map(c => c.asName).filter((a): a is string => !!a))].sort((a, b) => a.localeCompare(b)),
        [connections],
    );

    const filtered = useMemo(() => {
        const clientTerm = clientFilter?.toLowerCase() ?? '';
        const portValue = portFilter ? Number(portFilter) : null;
        return connections.filter(c => {
            if (protocolFilter && c.protocol !== protocolFilter) return false;
            if (portValue !== null && !Number.isNaN(portValue) && c.port !== portValue && c.sourcePort !== portValue) return false;
            if (asnFilter && c.asName !== asnFilter) return false;
            if (clientTerm) {
                const haystack = `${c.clientName ?? ''} ${c.clientIp} ${c.clientMac ?? ''}`.toLowerCase();
                if (!haystack.includes(clientTerm)) return false;
            }
            return true;
        });
    }, [connections, clientFilter, protocolFilter, portFilter, asnFilter]);

    const sorted = useMemo(() => {
        return [...filtered].sort((a, b) => {
            const av = getSortValue(a, sortKey);
            const bv = getSortValue(b, sortKey);
            let cmp = 0;
            if (typeof av === 'number' && typeof bv === 'number') cmp = av - bv;
            else cmp = String(av).localeCompare(String(bv));
            return sortDir === 'asc' ? cmp : -cmp;
        });
    }, [filtered, sortKey, sortDir]);

    const totals = useMemo(() => ({
        clients: new Set(filtered.map(c => c.clientIp)).size,
        connections: filtered.reduce((sum, c) => sum + c.connectionCount, 0),
        rxRate: filtered.reduce((sum, c) => sum + c.rxRate, 0),
        txRate: filtered.reduce((sum, c) => sum + c.txRate, 0),
    }), [filtered]);

    function toggleSort(key: SortKey) {
        if (sortKey === key) setSortDir(d => d === 'asc' ? 'desc' : 'asc');
        else { setSortKey(key); setSortDir(key === 'client' || key === 'destination' || key === 'application' || key === 'asn' ? 'asc' : 'desc'); }
    }

    const hasFilters = !!(clientFilter || protocolFilter || portFilter || asnFilter);

    function clearFilters() {
        setClientFilter(null);
        setProtocolFilter(null);
        setPortFilter(null);
        setAsnFilter(null);
    }

    const { widths: colWidths, startResize, activeCol } = useResizableColumns(
        'connections-cols-v3',
        [280, 300, 170, 70, 80, 80, 240, 70, 110, 110, 110, 110],
    );

    const observerRef = useRef<ResizeObserver | null>(null);
    const [tableWidth, setTableWidth] = useState(0);
    const tableWrapRef = useCallback((node: HTMLDivElement | null) => {
        observerRef.current?.disconnect();
        observerRef.current = null;
        if (node) {
            const observer = new ResizeObserver(entries => {
                for (const e of entries) setTableWidth(e.contentRect.width);
            });
            observer.observe(node);
            observerRef.current = observer;
        }
    }, []);

    const minTableWidth = colWidths.reduce((a, b) => a + b, 0);
    const displayWidths = useMemo(() => {
        const extra = tableWidth - minTableWidth;
        if (extra <= 0) return colWidths;
        const share = Math.floor(extra / FLEX_COLUMNS.length);
        return colWidths.map((w, i) => (FLEX_COLUMNS.includes(i) ? w + share : w));
    }, [colWidths, tableWidth, minTableWidth]);

    return (
        <div className={styles.page}>
            <PageHeader title="Live Connections" subtitle={`Updated every ${REFRESH_MS / 1000}s`}>
                <RefreshButton queryKeys={['connections-active']} />
            </PageHeader>

            <div className={styles.filters}>
                <div className={styles.searchWrap}>
                    <MdiIcon path={mdiMagnify} size={14} className={styles.searchIcon} />
                    <input
                        className={styles.searchInput}
                        placeholder="Filter by client name, IP or MAC…"
                        value={clientFilter ?? ''}
                        onChange={e => setClientFilter(e.target.value || null)}
                    />
                </div>
                <select className={styles.filterSelect} value={protocolFilter ?? ''} onChange={e => setProtocolFilter(e.target.value || null)}>
                    <option value="">All protocols</option>
                    {protocols.map(p => <option key={p} value={p}>{p}</option>)}
                </select>
                <input
                    className={styles.portInput}
                    type="number"
                    min={0}
                    placeholder="Port"
                    value={portFilter ?? ''}
                    onChange={e => setPortFilter(e.target.value || null)}
                />
                <select className={styles.filterSelect} value={asnFilter ?? ''} onChange={e => setAsnFilter(e.target.value || null)}>
                    <option value="">All ASNs</option>
                    {asns.map(a => <option key={a} value={a}>{a}</option>)}
                </select>
                <label className={styles.idleLabel}>
                    Drop idle after
                    <select className={styles.filterSelect} value={idleLimit ?? DEFAULT_IDLE_LIMIT} onChange={e => setIdleLimit(e.target.value)}>
                        {IDLE_LIMITS.map(o => <option key={o.value} value={o.value}>{o.label}</option>)}
                    </select>
                </label>
                {hasFilters && (
                    <button className={styles.clearBtn} onClick={clearFilters}>Clear filters</button>
                )}
            </div>

            <div className={styles.stats}>
                <div className={styles.statItem}>
                    <span className={styles.statValue}>{totals.connections.toLocaleString()}</span>
                    <span className={styles.statLabel}>Connections</span>
                </div>
                <div className={styles.statItem}>
                    <span className={styles.statValue}>{sorted.length.toLocaleString()}</span>
                    <span className={styles.statLabel}>Flows</span>
                </div>
                <div className={styles.statItem}>
                    <span className={styles.statValue}>{totals.clients.toLocaleString()}</span>
                    <span className={styles.statLabel}>Clients</span>
                </div>
                <div className={styles.statItem}>
                    <span className={`${styles.statValue} ${styles.download}`}>{formatBitsPerSec(totals.rxRate)}</span>
                    <span className={styles.statLabel}>Download</span>
                </div>
                <div className={styles.statItem}>
                    <span className={`${styles.statValue} ${styles.upload}`}>{formatBitsPerSec(totals.txRate)}</span>
                    <span className={styles.statLabel}>Upload</span>
                </div>
            </div>

            <Card>
                {isLoading ? (
                    <SkeletonTable cols={8} rows={12} />
                ) : sorted.length === 0 ? (
                    <EmptyState
                        icon={<MdiIcon path={mdiSwapHorizontal} size={24} />}
                        title="No active connections"
                        description={hasFilters ? 'No connections match the current filters.' : 'Connections appear once a RouterOS router is polled.'}
                    />
                ) : (
                    <div className={styles.tableWrap} ref={tableWrapRef}>
                        <table className={styles.table} style={{ width: '100%', minWidth: minTableWidth }}>
                            <colgroup>
                                {displayWidths.map((w, i) => <col key={i} style={{ width: w }} />)}
                            </colgroup>
                            <thead>
                                <tr>
                                    <SortableHeader label="Client" sortId="client" colIndex={0} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                                    <SortableHeader label="Destination" sortId="destination" colIndex={1} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                                    <SortableHeader label="Application" sortId="application" colIndex={2} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                                    <SortableHeader label="Proto" sortId="protocol" colIndex={3} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                                    <SortableHeader label="Src Port" sortId="sourcePort" align="right" colIndex={4} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                                    <SortableHeader label="Dst Port" sortId="port" align="right" colIndex={5} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                                    <SortableHeader label="ASN" sortId="asn" colIndex={6} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                                    <SortableHeader label="Conns" sortId="connections" align="right" colIndex={7} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                                    <SortableHeader label="Download" sortId="rxBytes" align="right" colIndex={8} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                                    <SortableHeader label="Upload" sortId="txBytes" align="right" colIndex={9} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                                    <SortableHeader label="Total" sortId="totalBytes" align="right" colIndex={10} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                                    <SortableHeader label="Rate" sortId="rate" align="right" colIndex={11} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                                </tr>
                            </thead>
                            <tbody>
                                {sorted.map(c => <ConnectionRow key={c.id} conn={c} />)}
                            </tbody>
                        </table>
                    </div>
                )}
            </Card>
        </div>
    );
}

function ConnectionRow({ conn }: { conn: ActiveConnectionDto }) {
    const faviconDomains = conn.domain ? buildFaviconDomains(conn.domain, null) : [];
    const rate = conn.txRate + conn.rxRate;

    return (
        <tr className={conn.isActive ? undefined : styles.idleRow} title={conn.isActive ? undefined : `Idle for ${formatSeconds(conn.idleSeconds)}`}>
            <td title={`${conn.clientIp}${conn.clientMac ? ` · ${conn.clientMac}` : ''}`}>
                <div className={styles.cellInner}>
                    {conn.isRouterOriginated
                        ? <MdiIcon path={mdiRouter} size={14} className={styles.rowIcon} />
                        : <DeviceIcon icon={conn.clientIcon ?? 'unknown'} size={14} className={styles.rowIcon} />}
                    <span className={styles.clientName}>{conn.clientName ?? conn.clientIp}</span>
                    {conn.clientName && <span className={styles.subtle}>{conn.clientIp}</span>}
                </div>
            </td>
            <td title={`${conn.peerIp}${conn.countryName ? ` · ${conn.countryName}` : ''}`}>
                <div className={styles.cellInner}>
                    {conn.countryCode && (
                        <img
                            className={styles.flag}
                            src={`https://flagcdn.com/w20/${conn.countryCode.toLowerCase()}.png`}
                            alt={conn.countryCode}
                            width={16}
                            height={11}
                            loading="lazy"
                        />
                    )}
                    {faviconDomains.length > 0 && (
                        <FaviconImg domain={faviconDomains[0]} fallbackDomains={faviconDomains.slice(1)} size={14} className={styles.rowIcon} />
                    )}
                    <span className={styles.cellText}>{conn.domain ?? conn.peerIp}</span>
                </div>
            </td>
            <td title={conn.application}>
                <div className={styles.cellInner}>
                    <AppIcon name={conn.application} />
                    <span className={styles.cellText}>{conn.application}</span>
                </div>
            </td>
            <td className={styles.subtleCell}>{conn.protocol}</td>
            <td className={`${styles.thRight} ${styles.subtleCell}`} title={conn.sourcePort === null ? 'Multiple source ports' : undefined}>
                {conn.sourcePort ?? '∗'}
            </td>
            <td className={styles.thRight}>{conn.port ?? '—'}</td>
            <td className={styles.subtleCell} title={conn.asName ?? undefined}>{conn.asName ?? '—'}</td>
            <td className={styles.thRight}>{conn.connectionCount}</td>
            <td className={styles.thRight}>
                <span className={styles.download}><MdiIcon path={mdiArrowDown} size={11} />{formatBytes(conn.rxBytes)}</span>
            </td>
            <td className={styles.thRight}>
                <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={11} />{formatBytes(conn.txBytes)}</span>
            </td>
            <td className={styles.thRight}>{formatBytes(conn.totalBytes)}</td>
            <td className={`${styles.thRight} ${rate > 0 ? styles.activeRate : styles.subtleCell}`}>
                {rate > 0 ? formatBitsPerSec(rate) : '—'}
            </td>
        </tr>
    );
}
