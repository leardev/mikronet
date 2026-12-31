import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import {
    api,
    errorMessage,
    type WatchdogTargetDto,
    type WatchdogTargetCreateDto,
    type WatchdogEventDto,
    type WatchdogCheckType,
    type WatchdogEventKind,
} from '../api';
import { Card, StatCard, Button, Input, Select, Modal, EmptyState, SkeletonTable, SkeletonStatRow, Toggle, IconButton, ConfirmModal, LoadError } from '../components/ui';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { TIME_RANGES, TimeRangeSelector, formatTimeRange, useTimeRange } from '../components/TimeRangeSelector';
import { MdiIcon } from '../components/MdiIcon';
import { useSetUrlState, useUrlNumberState, useUrlState } from '../hooks/useUrlState';
import { useToast } from '../hooks/useToast';
import { formatRelative } from '../utils';
import {
    mdiRadar, mdiPlus, mdiPencil, mdiDelete, mdiPlay, mdiDns, mdiSpeedometer,
    mdiAlertCircleOutline, mdiCheckCircleOutline, mdiFlagOutline,
} from '@mdi/js';
import styles from './WatchdogPage.module.css';

const CHECK_TYPES: WatchdogCheckType[] = ['Dns', 'Ping'];

const CHECK_TYPE_ICON: Record<WatchdogCheckType, string> = {
    Dns: mdiDns,
    Ping: mdiSpeedometer,
};

const KIND_META: Record<WatchdogEventKind, { icon: string; label: string; tone: string }> = {
    Baseline: { icon: mdiFlagOutline, label: 'Baseline', tone: styles.toneNeutral },
    DnsChanged: { icon: mdiDns, label: 'DNS changed', tone: styles.toneWarning },
    LatencyChanged: { icon: mdiSpeedometer, label: 'Latency changed', tone: styles.toneInfo },
    Unreachable: { icon: mdiAlertCircleOutline, label: 'Unreachable', tone: styles.toneError },
    Recovered: { icon: mdiCheckCircleOutline, label: 'Recovered', tone: styles.toneSuccess },
};

const EMPTY_FORM: WatchdogTargetCreateDto = {
    label: '',
    hostname: '',
    checkType: 'Dns',
    dnsServer: '',
    checkIntervalSeconds: 180,
    latencyWindowMinutes: 15,
    latencyChangePercent: 50,
};

function formatInterval(seconds: number): string {
    if (seconds % 3600 === 0) return `${seconds / 3600}h`;
    if (seconds % 60 === 0) return `${seconds / 60}m`;
    return `${seconds}s`;
}

/** The shortest range that reaches back to `at` (Unix time), and an hour further while the page stays open. */
function rangeSince(at: number, now: number): number {
    const age = (now - at * 1000) / 3_600_000 + 1;
    return TIME_RANGES.find(r => r.hours >= age)?.hours ?? Math.ceil(age);
}

export function WatchdogPage() {
    const [savedHours, setSavedHours] = useTimeRange();
    // The time of the alert whose link was opened: the range reaches back to it, without changing the saved one
    const [alertAt] = useUrlNumberState('at');
    const [openedAt] = useState(Date.now);
    const hours = alertAt === null ? savedHours : Math.max(savedHours, rangeSince(alertAt, openedAt));
    const setUrlState = useSetUrlState();
    const setHours = (h: number) => { setSavedHours(h); setUrlState({ at: null }); };
    const [targetFilter, setTargetFilter] = useUrlState('target');
    const [editing, setEditing] = useState<WatchdogTargetDto | null>(null);
    const [showAdd, setShowAdd] = useState(false);
    const [deleting, setDeleting] = useState<WatchdogTargetDto | null>(null);

    const queryClient = useQueryClient();
    const toast = useToast();

    const { data, isLoading, error, refetch } = useQuery({
        queryKey: ['watchdog', hours],
        queryFn: () => api.getWatchdogOverview(hours, 300),
        refetchInterval: 15_000,
    });

    const invalidate = () => queryClient.invalidateQueries({ queryKey: ['watchdog'] });

    const toggleMut = useMutation({
        mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) => api.updateWatchdogTarget(id, { enabled }),
        onSuccess: invalidate,
        onError: (e) => toast.error(errorMessage(e)),
    });

    const deleteMut = useMutation({
        mutationFn: (id: string) => api.deleteWatchdogTarget(id),
        onSuccess: () => { invalidate(); setDeleting(null); toast.success('Watchdog target deleted'); },
        onError: (e) => toast.error(errorMessage(e)),
    });

    const checkNowMut = useMutation({
        mutationFn: (id: string) => api.runWatchdogCheck(id),
        onSuccess: () => { invalidate(); toast.success('Check completed'); },
        onError: (e) => toast.error(errorMessage(e)),
    });

    // The overview holds the newest changes of all targets, which may not reach back to the alert's
    const alertTarget = alertAt === null ? null : targetFilter;
    const { data: alertEvents, isLoading: alertEventsLoading, error: alertEventsError, refetch: refetchAlertEvents } = useQuery({
        queryKey: ['watchdog', 'events', alertTarget, hours],
        queryFn: () => api.getWatchdogEvents(hours, alertTarget!, 300),
        enabled: alertTarget !== null,
        refetchInterval: 15_000,
    });

    const targets = data?.targets ?? [];
    const targetDeleted = !!data && targetFilter !== null && !data.targets.some(t => t.id === targetFilter);
    const events = useMemo(
        () => alertEvents ?? (data?.events ?? []).filter(e => !targetFilter || e.targetId === targetFilter),
        [alertEvents, data?.events, targetFilter],
    );

    // The changes are below the targets, on phones out of sight
    const historyRef = useRef<HTMLDivElement>(null);
    const historyReady = !isLoading && !alertEventsLoading;
    // Once per link: choosing another target must not pull the page away from the targets
    const scrolledFor = useRef<number | null>(null);
    useEffect(() => {
        if (alertAt === null || !historyReady || scrolledFor.current === alertAt) return;
        scrolledFor.current = alertAt;
        historyRef.current?.scrollIntoView({ block: 'start' });
    }, [alertAt, historyReady]);

    return (
        <div className={styles.page}>
            <PageHeader title="Watchdog" icon={mdiRadar} subtitle="DNS and latency change tracking">
                <TimeRangeSelector value={hours} onChange={setHours} />
                <Button size="small" onClick={() => setShowAdd(true)}>
                    <MdiIcon path={mdiPlus} size={14} /> Add Target
                </Button>
                <RefreshButton queryKeys={['watchdog']} />
            </PageHeader>

            {error && !data ? <Card><LoadError what="watchdog targets" error={error} onRetry={() => void refetch()} /></Card> : <>
            {isLoading ? <SkeletonStatRow count={4} className={`${styles.stats} stat-strip`} /> : (
                <div className={`${styles.stats} stat-strip`}>
                    <StatCard label="Targets" value={data?.summary.totalTargets ?? 0} />
                    <StatCard label="Enabled" value={data?.summary.enabledTargets ?? 0} />
                    <StatCard label="Failing" value={data?.summary.failingTargets ?? 0} />
                    <StatCard label="Changes in range" value={data?.summary.changesInRange ?? 0} />
                </div>
            )}

            <Card title="Monitored Targets">
                {isLoading ? <SkeletonTable cols={8} rows={4} /> : targets.length === 0 ? (
                    <EmptyState
                        icon={<MdiIcon path={mdiRadar} size={32} />}
                        title="No watchdog targets"
                        description="Add a hostname to track its DNS records or latency."
                    />
                ) : (
                    <div className={styles.tableWrap}>
                        <table className={styles.table}>
                            <thead>
                                <tr>
                                    <th>Label</th>
                                    <th>Hostname</th>
                                    <th>Check</th>
                                    <th>Interval</th>
                                    <th>Current value</th>
                                    <th>Last checked</th>
                                    <th>Enabled</th>
                                    <th style={{ width: 110 }} aria-label="Actions" />
                                </tr>
                            </thead>
                            <tbody>
                                {targets.map(t => (
                                    <tr
                                        key={t.id}
                                        className={targetFilter === t.id ? styles.selectedRow : ''}
                                        onClick={() => setTargetFilter(targetFilter === t.id ? null : t.id)}
                                    >
                                        <td>
                                            <span
                                                role="img"
                                                className={`${styles.statusDot} ${t.lastCheckedAt === null ? styles.dotPending : t.lastSuccess ? styles.dotOk : styles.dotFail}`}
                                                title={t.lastError ?? (t.lastCheckedAt === null ? 'Not checked yet' : 'OK')}
                                                aria-label={t.lastCheckedAt === null ? 'Not checked yet' : t.lastSuccess ? 'OK' : 'Failed'}
                                            />
                                            {t.label}
                                        </td>
                                        <td className="mono">{t.hostname}</td>
                                        <td>
                                            <span className={styles.typeBadge}>
                                                <MdiIcon path={CHECK_TYPE_ICON[t.checkType]} size={12} /> {t.checkType}
                                            </span>
                                            {t.checkType === 'Dns' && t.dnsServer && (
                                                <span className={`mono ${styles.hint}`} title="Resolver used for this check"> via {t.dnsServer}</span>
                                            )}
                                        </td>
                                        <td>{formatInterval(t.checkIntervalSeconds)}</td>
                                        <td className={`mono ${styles.valueCell}`} title={t.lastValue ?? undefined}>
                                            {t.lastValue ?? '—'}
                                        </td>
                                        <td title={t.lastCheckedAt ?? undefined}>
                                            {t.lastCheckedAt ? formatRelative(t.lastCheckedAt) : '—'}
                                        </td>
                                        <td>
                                            <Toggle
                                                checked={t.enabled}
                                                onClick={(e) => e.stopPropagation()}
                                                onChange={(enabled) => toggleMut.mutate({ id: t.id, enabled })}
                                                aria-label={t.enabled ? 'Disable' : 'Enable'}
                                            />
                                        </td>
                                        <td>
                                            <div className={styles.rowActions}>
                                                <IconButton
                                                    icon={mdiPlay}
                                                    label="Check now"
                                                    disabled={checkNowMut.isPending}
                                                    onClick={(e) => { e.stopPropagation(); checkNowMut.mutate(t.id); }}
                                                />
                                                <IconButton
                                                    icon={mdiPencil}
                                                    label="Edit"
                                                    onClick={(e) => { e.stopPropagation(); setEditing(t); }}
                                                />
                                                <IconButton
                                                    icon={mdiDelete}
                                                    label={`Delete ${t.label}`}
                                                    danger
                                                    onClick={(e) => { e.stopPropagation(); setDeleting(t); }}
                                                />
                                            </div>
                                        </td>
                                    </tr>
                                ))}
                            </tbody>
                        </table>
                    </div>
                )}
            </Card>

            <div ref={historyRef} className={styles.history}>
            <Card
                // The range of an old alert is none of the selector's
                title={TIME_RANGES.some(r => r.hours === hours) ? 'Change History' : `Change History · last ${formatTimeRange(hours)}`}
                actions={
                    <div className={styles.timelineFilter}>
                        <Select
                            size="small"
                            value={targetFilter ?? ''}
                            onChange={(e) => setTargetFilter(e.target.value || null)}
                        >
                            <option value="">All targets</option>
                            {targetDeleted && <option value={targetFilter}>Deleted target</option>}
                            {targets.map(t => <option key={t.id} value={t.id}>{t.label}</option>)}
                        </Select>
                    </div>
                }
            >
                {!historyReady ? <SkeletonTable cols={3} rows={5} /> : alertEventsError && !alertEvents && !targetDeleted ? (
                    <LoadError what="this target's changes" error={alertEventsError} onRetry={() => void refetchAlertEvents()} />
                ) : events.length === 0 ? (
                    <EmptyState
                        icon={<MdiIcon path={mdiFlagOutline} size={32} />}
                        title={targetDeleted ? 'This target was deleted' : 'No changes recorded'}
                        description={targetDeleted
                            ? 'Its changes were removed with it. Choose All targets to see the others.'
                            : 'Nothing changed for the selected targets in this time range.'}
                    />
                ) : (
                    <Timeline events={events} />
                )}
            </Card>
            </div>
            </>}

            <ConfirmModal
                open={deleting !== null}
                title={`Delete ${deleting?.label ?? 'target'}?`}
                confirmLabel="Delete target"
                pending={deleteMut.isPending}
                onConfirm={() => deleting && deleteMut.mutate(deleting.id)}
                onClose={() => setDeleting(null)}
            >
                MikroNet stops checking {deleting?.hostname} and deletes its recorded checks and changes.
            </ConfirmModal>

            <TargetModal
                open={showAdd}
                onClose={() => setShowAdd(false)}
                onSaved={invalidate}
            />
            {editing && (
                <TargetModal
                    key={editing.id}
                    open
                    target={editing}
                    onClose={() => setEditing(null)}
                    onSaved={invalidate}
                />
            )}
        </div>
    );
}

/* ────────────────── Timeline ────────────────── */

function Timeline({ events }: { events: WatchdogEventDto[] }) {
    const groups = useMemo(() => {
        const byDay = new Map<string, WatchdogEventDto[]>();
        for (const e of events) {
            const day = new Date(e.timestamp).toLocaleDateString(undefined, { weekday: 'short', month: 'short', day: 'numeric' });
            const bucket = byDay.get(day);
            if (bucket) bucket.push(e); else byDay.set(day, [e]);
        }
        return [...byDay.entries()];
    }, [events]);

    return (
        <div className={styles.timeline}>
            {groups.map(([day, dayEvents]) => (
                <div key={day} className={styles.timelineGroup}>
                    <div className={styles.dayLabel}>{day}</div>
                    {dayEvents.map(e => {
                        const meta = KIND_META[e.kind];
                        return (
                            <div key={e.id} className={styles.tlItem}>
                                <div className={styles.tlGutter}>
                                    <span className={`${styles.tlDot} ${meta.tone}`}>
                                        <MdiIcon path={meta.icon} size={13} />
                                    </span>
                                </div>
                                <div className={styles.tlBody}>
                                    <div className={styles.tlHead}>
                                        <span className={styles.tlTitle}>{e.targetLabel}</span>
                                        <span className={styles.typeBadge}>{meta.label}</span>
                                        <span className={styles.tlTime} title={new Date(e.timestamp).toLocaleString()}>
                                            {new Date(e.timestamp).toLocaleTimeString()} · {formatRelative(e.timestamp)}
                                        </span>
                                    </div>
                                    <div className={styles.tlMessage}>{e.message}</div>
                                    <ValueDiff checkType={e.checkType} previous={e.previousValue} current={e.currentValue} />
                                </div>
                            </div>
                        );
                    })}
                </div>
            ))}
        </div>
    );
}

type DnsRecord = { family: string; address: string };

/** Parses the canonical watchdog DNS value, e.g. "A: 1.2.3.4, 5.6.7.8 | AAAA: ::1". */
function parseDnsValue(value: string | null): DnsRecord[] {
    if (!value) return [];
    return value.split('|').flatMap(part => {
        // IPv6 addresses contain colons, so only the "A: " / "AAAA: " prefix separator counts.
        const sep = part.indexOf(': ');
        if (sep < 0) return [{ family: '', address: part.trim() }];
        const family = part.slice(0, sep).trim();
        return part.slice(sep + 2).split(',')
            .map(a => a.trim())
            .filter(Boolean)
            .map(address => ({ family, address }));
    });
}

const recordKey = (r: DnsRecord) => `${r.family}|${r.address}`;

/**
 * Matches each record against the record of the same family at the same relative position on the
 * other side, so a replaced address can be diffed segment by segment.
 */
function pairCounterparts(records: DnsRecord[], others: DnsRecord[]): (string | undefined)[] {
    const byFamily = new Map<string, string[]>();
    for (const r of others) {
        const list = byFamily.get(r.family);
        if (list) list.push(r.address); else byFamily.set(r.family, [r.address]);
    }

    const consumed = new Map<string, number>();
    return records.map(r => {
        const list = byFamily.get(r.family);
        if (!list) return undefined;
        const index = consumed.get(r.family) ?? 0;
        consumed.set(r.family, index + 1);
        return list[index];
    });
}

/** Splits on the dot/colon separators while keeping them, so the address renders unchanged. */
const splitAddress = (address: string) => address.split(/([.:])/);

function highlightSegments(address: string, counterpart: string | undefined): ReactNode {
    if (!counterpart) return address;

    const segments = splitAddress(address);
    const other = splitAddress(counterpart);
    if (segments.length !== other.length) return address;

    return segments.map((segment, i) => segment === other[i]
        ? segment
        : <mark key={i} className={styles.diffHighlight}>{segment}</mark>);
}

function ValueDiff({ checkType, previous, current }: {
    checkType: WatchdogCheckType;
    previous: string | null;
    current: string | null;
}) {
    if (previous === current) return null;
    if (!previous && !current) return null;

    if (checkType !== 'Dns') {
        return (
            <div className={styles.diff}>
                {previous && <DiffRow tone="before" marker="−" address={previous} />}
                {current && <DiffRow tone="after" marker="+" address={current} />}
            </div>
        );
    }

    const before = parseDnsValue(previous);
    const after = parseDnsValue(current);
    const beforeKeys = new Set(before.map(recordKey));
    const afterKeys = new Set(after.map(recordKey));

    const removed = before.filter(r => !afterKeys.has(recordKey(r)));
    const added = after.filter(r => !beforeKeys.has(recordKey(r)));
    const unchanged = after.filter(r => beforeKeys.has(recordKey(r)));

    if (removed.length === 0 && added.length === 0) return null;

    const removedCounterparts = pairCounterparts(removed, added);
    const addedCounterparts = pairCounterparts(added, removed);

    return (
        <div className={styles.diff}>
            {removed.map((r, i) => (
                <DiffRow key={`-${recordKey(r)}`} tone="before" marker="−" family={r.family}
                    address={highlightSegments(r.address, removedCounterparts[i])} />
            ))}
            {added.map((r, i) => (
                <DiffRow key={`+${recordKey(r)}`} tone="after" marker="+" family={r.family}
                    address={highlightSegments(r.address, addedCounterparts[i])} />
            ))}
            {unchanged.map(r => (
                <DiffRow key={`=${recordKey(r)}`} tone="same" marker="" family={r.family} address={r.address} />
            ))}
        </div>
    );
}

function DiffRow({ tone, marker, family, address }: {
    tone: 'before' | 'after' | 'same';
    marker: string;
    family?: string;
    address: ReactNode;
}) {
    const toneClass = tone === 'before' ? styles.diffBefore : tone === 'after' ? styles.diffAfter : styles.diffSame;
    return (
        <div className={`${styles.diffRow} ${toneClass}`}>
            <span className={styles.diffMarker}>{marker}</span>
            {family && <span className={styles.diffFamily}>{family}</span>}
            <span className="mono">{address}</span>
        </div>
    );
}

/* ────────────────── Add / edit modal ────────────────── */

function TargetModal({ open, target, onClose, onSaved }: {
    open: boolean;
    target?: WatchdogTargetDto;
    onClose: () => void;
    onSaved: () => void;
}) {
    const toast = useToast();
    const [form, setForm] = useState<WatchdogTargetCreateDto>(() => target
        ? {
            label: target.label,
            hostname: target.hostname,
            checkType: target.checkType,
            dnsServer: target.dnsServer ?? '',
            checkIntervalSeconds: target.checkIntervalSeconds,
            latencyWindowMinutes: target.latencyWindowMinutes,
            latencyChangePercent: target.latencyChangePercent,
        }
        : EMPTY_FORM);

    const saveMut = useMutation({
        mutationFn: (dto: WatchdogTargetCreateDto) =>
            target ? api.updateWatchdogTarget(target.id, dto) : api.createWatchdogTarget(dto),
        onSuccess: () => {
            onSaved();
            toast.success(target ? 'Watchdog target updated' : 'Watchdog target created');
            setForm(EMPTY_FORM);
            onClose();
        },
        onError: (e) => toast.error(errorMessage(e)),
    });

    const valid = form.label.trim().length > 0 && form.hostname.trim().length > 0;

    return (
        <Modal
            open={open}
            onClose={onClose}
            title={target ? 'Edit Watchdog Target' : 'Add Watchdog Target'}
            footer={
                <div className={styles.formActions}>
                    <Button variant="secondary" onClick={onClose}>Cancel</Button>
                    <Button onClick={() => valid && saveMut.mutate(form)} disabled={!valid || saveMut.isPending}>
                        {saveMut.isPending ? 'Saving...' : target ? 'Save' : 'Create'}
                    </Button>
                </div>
            }
        >
            <div className={styles.form}>
                <Input
                    label="Label"
                    value={form.label}
                    onChange={(e) => setForm(f => ({ ...f, label: e.target.value }))}
                    placeholder="e.g. Home gateway"
                />
                <Input
                    label="Hostname"
                    value={form.hostname}
                    onChange={(e) => setForm(f => ({ ...f, hostname: e.target.value }))}
                    placeholder="e.g. home.example.com"
                />
                <Select
                    label="Check type"
                    value={form.checkType}
                    onChange={(e) => setForm(f => ({ ...f, checkType: e.target.value as WatchdogCheckType }))}
                >
                    {CHECK_TYPES.map(t => <option key={t} value={t}>{t}</option>)}
                </Select>
                <Input
                    label="Check interval (seconds)"
                    type="number"
                    min={10}
                    value={form.checkIntervalSeconds ?? 180}
                    onChange={(e) => setForm(f => ({ ...f, checkIntervalSeconds: Number(e.target.value) || 180 }))}
                />
                {form.checkType === 'Dns' && (
                    <Input
                        label="DNS server (optional)"
                        value={form.dnsServer ?? ''}
                        onChange={(e) => setForm(f => ({ ...f, dnsServer: e.target.value }))}
                        placeholder="System resolver — e.g. 1.1.1.1 or 8.8.8.8:53"
                    />
                )}
                {form.checkType === 'Ping' && (
                    <>
                        <Input
                            label="Latency window (minutes)"
                            type="number"
                            min={1}
                            value={form.latencyWindowMinutes ?? 15}
                            onChange={(e) => setForm(f => ({ ...f, latencyWindowMinutes: Number(e.target.value) || 15 }))}
                        />
                        <Input
                            label="Latency change threshold (%)"
                            type="number"
                            min={1}
                            value={form.latencyChangePercent ?? 50}
                            onChange={(e) => setForm(f => ({ ...f, latencyChangePercent: Number(e.target.value) || 50 }))}
                        />
                    </>
                )}
                <p className={styles.hint}>
                    Changes raise <span className="mono">Watchdog*</span> alert events — configure delivery under
                    Settings → Alerts.
                </p>
            </div>
        </Modal>
    );
}
