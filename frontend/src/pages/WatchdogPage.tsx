import { useMemo, useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import {
    api,
    type WatchdogTargetDto,
    type WatchdogTargetCreateDto,
    type WatchdogEventDto,
    type WatchdogCheckType,
    type WatchdogEventKind,
} from '../api';
import { Card, StatCard, Button, Input, Select, Modal, EmptyState, SkeletonTable, SkeletonStatRow } from '../components/ui';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { TimeRangeSelector, useTimeRange } from '../components/TimeRangeSelector';
import { MdiIcon } from '../components/MdiIcon';
import { useUrlState } from '../hooks/useUrlState';
import { useToast } from '../components/Toast';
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
    checkIntervalSeconds: 180,
    latencyWindowMinutes: 15,
    latencyChangePercent: 50,
};

function formatRelative(ts: string): string {
    const diff = (Date.now() - new Date(ts).getTime()) / 1000;
    if (diff < 60) return `${Math.round(diff)}s ago`;
    if (diff < 3600) return `${Math.round(diff / 60)}m ago`;
    if (diff < 86400) return `${Math.round(diff / 3600)}h ago`;
    return `${Math.round(diff / 86400)}d ago`;
}

function formatInterval(seconds: number): string {
    if (seconds % 3600 === 0) return `${seconds / 3600}h`;
    if (seconds % 60 === 0) return `${seconds / 60}m`;
    return `${seconds}s`;
}

export function WatchdogPage() {
    const [hours, setHours] = useTimeRange();
    const [targetFilter, setTargetFilter] = useUrlState('target');
    const [editing, setEditing] = useState<WatchdogTargetDto | null>(null);
    const [showAdd, setShowAdd] = useState(false);

    const queryClient = useQueryClient();
    const toast = useToast();

    const { data, isLoading } = useQuery({
        queryKey: ['watchdog', hours],
        queryFn: () => api.getWatchdogOverview(hours, 300),
        refetchInterval: 15_000,
    });

    const invalidate = () => queryClient.invalidateQueries({ queryKey: ['watchdog'] });

    const toggleMut = useMutation({
        mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) => api.updateWatchdogTarget(id, { enabled }),
        onSuccess: invalidate,
        onError: (e) => toast.error(String(e)),
    });

    const deleteMut = useMutation({
        mutationFn: (id: string) => api.deleteWatchdogTarget(id),
        onSuccess: () => { invalidate(); toast.success('Watchdog target deleted'); },
        onError: (e) => toast.error(String(e)),
    });

    const checkNowMut = useMutation({
        mutationFn: (id: string) => api.runWatchdogCheck(id),
        onSuccess: () => { invalidate(); toast.success('Check completed'); },
        onError: (e) => toast.error(String(e)),
    });

    const targets = data?.targets ?? [];
    const events = useMemo(
        () => (data?.events ?? []).filter(e => !targetFilter || e.targetId === targetFilter),
        [data?.events, targetFilter],
    );

    return (
        <div className={styles.page}>
            <PageHeader title="Watchdog" icon={mdiRadar} subtitle="DNS and latency change tracking">
                <TimeRangeSelector value={hours} onChange={setHours} />
                <RefreshButton queryKeys={['watchdog']} />
                <Button size="small" onClick={() => setShowAdd(true)}>
                    <MdiIcon path={mdiPlus} size={14} /> Add Target
                </Button>
            </PageHeader>

            <div className={styles.stats}>
                {isLoading ? <SkeletonStatRow count={4} /> : (
                    <>
                        <StatCard label="Targets" value={data?.summary.totalTargets ?? 0} />
                        <StatCard label="Enabled" value={data?.summary.enabledTargets ?? 0} />
                        <StatCard label="Failing" value={data?.summary.failingTargets ?? 0} />
                        <StatCard label="Changes in range" value={data?.summary.changesInRange ?? 0} />
                    </>
                )}
            </div>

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
                                    <th style={{ width: 28 }} />
                                    <th>Label</th>
                                    <th>Hostname</th>
                                    <th>Check</th>
                                    <th>Interval</th>
                                    <th>Current value</th>
                                    <th>Last checked</th>
                                    <th>Enabled</th>
                                    <th style={{ width: 110 }} />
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
                                                className={`${styles.statusDot} ${t.lastCheckedAt === null ? styles.dotPending : t.lastSuccess ? styles.dotOk : styles.dotFail}`}
                                                title={t.lastError ?? (t.lastCheckedAt === null ? 'Not checked yet' : 'OK')}
                                            />
                                        </td>
                                        <td>{t.label}</td>
                                        <td className="mono">{t.hostname}</td>
                                        <td>
                                            <span className={styles.typeBadge}>
                                                <MdiIcon path={CHECK_TYPE_ICON[t.checkType]} size={12} /> {t.checkType}
                                            </span>
                                        </td>
                                        <td>{formatInterval(t.checkIntervalSeconds)}</td>
                                        <td className={`mono ${styles.valueCell}`} title={t.lastValue ?? undefined}>
                                            {t.lastValue ?? '—'}
                                        </td>
                                        <td title={t.lastCheckedAt ?? undefined}>
                                            {t.lastCheckedAt ? formatRelative(t.lastCheckedAt) : '—'}
                                        </td>
                                        <td>
                                            <button
                                                className={`${styles.toggle} ${t.enabled ? styles.toggleOn : ''}`}
                                                onClick={(e) => { e.stopPropagation(); toggleMut.mutate({ id: t.id, enabled: !t.enabled }); }}
                                                aria-label={t.enabled ? 'Disable' : 'Enable'}
                                            />
                                        </td>
                                        <td>
                                            <div className={styles.rowActions}>
                                                <button
                                                    className={styles.iconBtn}
                                                    title="Check now"
                                                    disabled={checkNowMut.isPending}
                                                    onClick={(e) => { e.stopPropagation(); checkNowMut.mutate(t.id); }}
                                                >
                                                    <MdiIcon path={mdiPlay} size={16} />
                                                </button>
                                                <button
                                                    className={styles.iconBtn}
                                                    title="Edit"
                                                    onClick={(e) => { e.stopPropagation(); setEditing(t); }}
                                                >
                                                    <MdiIcon path={mdiPencil} size={16} />
                                                </button>
                                                <button
                                                    className={`${styles.iconBtn} ${styles.danger}`}
                                                    title="Delete"
                                                    onClick={(e) => { e.stopPropagation(); deleteMut.mutate(t.id); }}
                                                >
                                                    <MdiIcon path={mdiDelete} size={16} />
                                                </button>
                                            </div>
                                        </td>
                                    </tr>
                                ))}
                            </tbody>
                        </table>
                    </div>
                )}
            </Card>

            <Card
                title="Change History"
                actions={
                    <div className={styles.timelineFilter}>
                        <select
                            className={styles.filterSelect}
                            value={targetFilter ?? ''}
                            onChange={(e) => setTargetFilter(e.target.value || null)}
                        >
                            <option value="">All targets</option>
                            {targets.map(t => <option key={t.id} value={t.id}>{t.label}</option>)}
                        </select>
                    </div>
                }
            >
                {isLoading ? <SkeletonTable cols={3} rows={5} /> : events.length === 0 ? (
                    <EmptyState
                        icon={<MdiIcon path={mdiFlagOutline} size={32} />}
                        title="No changes recorded"
                        description="Nothing changed for the selected targets in this time range."
                    />
                ) : (
                    <Timeline events={events} />
                )}
            </Card>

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
                                    <ValueDiff previous={e.previousValue} current={e.currentValue} />
                                </div>
                            </div>
                        );
                    })}
                </div>
            ))}
        </div>
    );
}

function ValueDiff({ previous, current }: { previous: string | null; current: string | null }) {
    if (!previous && !current) return null;
    if (previous === current) return null;

    return (
        <div className={styles.diff}>
            {previous && (
                <div className={`${styles.diffRow} ${styles.diffBefore}`}>
                    <span className={styles.diffMarker}>−</span>
                    <span className="mono">{previous}</span>
                </div>
            )}
            {current && (
                <div className={`${styles.diffRow} ${styles.diffAfter}`}>
                    <span className={styles.diffMarker}>+</span>
                    <span className="mono">{current}</span>
                </div>
            )}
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
        onError: (e) => toast.error(String(e)),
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
