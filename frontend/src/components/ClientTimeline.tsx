import { useMemo, useRef, useState, type KeyboardEvent, type PointerEvent } from 'react';
import { useQuery } from '@tanstack/react-query';
import { api, type ClientSessionDto } from '../api';
import { formatBytes } from '../utils';
import { pollIntervalFor } from './TimeRangeSelector';
import { useLiveWindow } from '../hooks/useLive';
import { AppIcon, getAppColor, useFaviconColors } from './AppIcons';
import styles from './ClientTimeline.module.css';

/** A selected time window on the timeline, in epoch ms. `null` means live (the rolling range). */
export interface TimeWindow {
    from: number;
    to: number;
}

/** Bars drawn across the range; the backend buckets the client's traffic into exactly these slots. */
const SLOT_COUNT = 60;
/** Applications drawn as their own colour in a bar; the rest of the bar is grey. */
const STACKED_APPS = 3;
/** Minimum distance between two app icons above the bars, in slots (~25 px at panel width). */
const ICON_GAP_SLOTS = 5;
const OTHER_COLOR = '#6b7280';

function formatClock(t: number, rangeHours: number): string {
    const d = new Date(t);
    if (rangeHours > 24) return d.toLocaleString([], { weekday: 'short', hour: '2-digit', minute: '2-digit' });
    if (rangeHours <= 1) return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
    return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
}

/** "14:05 – 14:10" style label for a selected window. */
export function formatWindow(w: TimeWindow, rangeHours: number): string {
    return `${formatClock(w.from, rangeHours)} – ${formatClock(w.to, rangeHours)}`;
}

interface TimelineEvent {
    t: number;
    kind: 'connect' | 'disconnect';
    label: string;
}

/** Bytes per application in one slot, largest first. */
type SlotApps = Array<{ name: string; bytes: number }>;

interface IconMarker {
    slot: number;
    app: string;
    bytes: number;
}

/**
 * One icon per stretch of consecutive busy slots led by the same application, at the stretch's
 * middle. The busiest stretches claim their spot first; quieter ones too close to a placed icon
 * are skipped so icons never overlap.
 */
function iconMarkers(slots: SlotApps[]): IconMarker[] {
    const runs: Array<{ start: number; end: number; app: string; bytes: number }> = [];
    slots.forEach((apps, i) => {
        const top = apps[0];
        if (!top) return;
        const last = runs[runs.length - 1];
        if (last && last.app === top.name && last.end === i - 1) {
            last.end = i;
            last.bytes += top.bytes;
        } else {
            runs.push({ start: i, end: i, app: top.name, bytes: top.bytes });
        }
    });

    const placed: IconMarker[] = [];
    for (const run of [...runs].sort((a, b) => b.bytes - a.bytes)) {
        const slot = Math.round((run.start + run.end) / 2);
        if (placed.some(p => Math.abs(p.slot - slot) < ICON_GAP_SLOTS)) continue;
        placed.push({ slot, app: run.app, bytes: run.bytes });
    }
    return placed;
}

interface Props {
    clientId: number;
    hours: number;
    externalOnly: boolean;
    sessions: ClientSessionDto[] | undefined;
    selection: TimeWindow | null;
    onSelect: (w: TimeWindow | null) => void;
}

/**
 * Activity timeline for one client: a bar per time slot over the page's range, stacked by
 * application, with the leading application's icon above busy stretches and session
 * connect/disconnect markers below. Click or drag to pick a
 * window (the detail tabs then show that window only); LIVE or Escape returns to the rolling range.
 */
export function ClientTimeline({ clientId, hours, externalOnly, sessions, selection, onSelect }: Props) {
    const rangeMs = hours * 3_600_000;
    const [, now] = useLiveWindow(rangeMs, 0);

    const { data } = useQuery({
        queryKey: ['client-timeline', clientId, hours, externalOnly],
        queryFn: () => api.getClientActivity(clientId, hours, SLOT_COUNT, externalOnly),
        refetchInterval: pollIntervalFor(hours),
    });

    // Slots are aligned to multiples of slotMs (same as the backend) so they stay put while the
    // clock moves; the last slot is the one still filling up ("now").
    const slotMs = data?.slotMs ?? Math.round(rangeMs / SLOT_COUNT);
    const lastSlotStart = Math.floor(now / slotMs) * slotMs;
    const firstSlotStart = lastSlotStart - (SLOT_COUNT - 1) * slotMs;
    const rangeStart = firstSlotStart;
    const rangeEnd = lastSlotStart + slotMs;

    const slots = useMemo(() => {
        const out: SlotApps[] = Array.from({ length: SLOT_COUNT }, () => []);
        for (const s of data?.slots ?? []) {
            const idx = Math.round((Date.parse(s.start) - firstSlotStart) / slotMs);
            if (idx < 0 || idx >= SLOT_COUNT) continue;
            out[idx] = s.applications
                .map(a => ({ name: a.name, bytes: a.txBytes + a.rxBytes }))
                .sort((a, b) => b.bytes - a.bytes);
        }
        return out;
    }, [data, firstSlotStart, slotMs]);

    const slotTotals = useMemo(() => slots.map(apps => apps.reduce((sum, a) => sum + a.bytes, 0)), [slots]);
    const maxBytes = Math.max(...slotTotals, 1);
    const markers = useMemo(() => iconMarkers(slots), [slots]);

    const appNames = useMemo(() => [...new Set(slots.flatMap(apps => apps.map(a => a.name)))], [slots]);
    // Re-render once favicon-derived app colours have loaded
    useFaviconColors(appNames);

    const events = useMemo<TimelineEvent[]>(() => {
        const out: TimelineEvent[] = [];
        for (const s of sessions ?? []) {
            const c = Date.parse(s.connectedAt);
            if (c >= rangeStart && c <= rangeEnd) out.push({ t: c, kind: 'connect', label: `Connected${s.ipAddress ? ` · ${s.ipAddress}` : ''}` });
            if (s.disconnectedAt) {
                const d = Date.parse(s.disconnectedAt);
                if (d >= rangeStart && d <= rangeEnd) out.push({ t: d, kind: 'disconnect', label: 'Disconnected' });
            }
        }
        return out.sort((a, b) => a.t - b.t);
    }, [sessions, rangeStart, rangeEnd]);

    // ── Selection by pointer: press on a slot, drag across slots, release to commit ──
    const trackRef = useRef<HTMLDivElement>(null);
    const [drag, setDrag] = useState<{ anchor: number; current: number } | null>(null);
    const [hoverIdx, setHoverIdx] = useState<number | null>(null);

    function slotAt(clientX: number): number {
        const rect = trackRef.current!.getBoundingClientRect();
        const ratio = (clientX - rect.left) / rect.width;
        return Math.min(SLOT_COUNT - 1, Math.max(0, Math.floor(ratio * SLOT_COUNT)));
    }

    function windowFor(a: number, b: number): TimeWindow {
        const lo = Math.min(a, b);
        const hi = Math.max(a, b);
        return { from: firstSlotStart + lo * slotMs, to: firstSlotStart + (hi + 1) * slotMs };
    }

    function onPointerDown(e: PointerEvent<HTMLDivElement>) {
        if (e.button !== 0) return;
        e.currentTarget.setPointerCapture(e.pointerId);
        const idx = slotAt(e.clientX);
        setDrag({ anchor: idx, current: idx });
    }

    function onPointerMove(e: PointerEvent<HTMLDivElement>) {
        const idx = slotAt(e.clientX);
        setHoverIdx(idx);
        if (drag) setDrag({ ...drag, current: idx });
    }

    function onPointerUp() {
        if (!drag) return;
        onSelect(windowFor(drag.anchor, drag.current));
        setDrag(null);
    }

    // Selected slot range, from either the in-progress drag or the committed selection
    let activeRange: [number, number] | null = null;
    if (drag) {
        activeRange = [Math.min(drag.anchor, drag.current), Math.max(drag.anchor, drag.current)];
    } else if (selection) {
        const lo = Math.max(0, Math.round((selection.from - firstSlotStart) / slotMs));
        const hi = Math.min(SLOT_COUNT - 1, Math.round((selection.to - firstSlotStart) / slotMs) - 1);
        // A selection that has scrolled off the left edge has nothing left to highlight
        if (hi >= lo) activeRange = [lo, hi];
    }

    function onKeyDown(e: KeyboardEvent<HTMLDivElement>) {
        if (e.key === 'Escape') {
            onSelect(null);
            return;
        }
        if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
        e.preventDefault();
        const step = e.key === 'ArrowLeft' ? -1 : 1;
        if (!activeRange) {
            onSelect(windowFor(SLOT_COUNT - 1, SLOT_COUNT - 1));
            return;
        }
        const [lo, hi] = activeRange;
        if (e.shiftKey) {
            // Shift+arrow grows/shrinks the window from its right edge
            const nextHi = Math.min(SLOT_COUNT - 1, Math.max(lo, hi + step));
            onSelect(windowFor(lo, nextHi));
        } else {
            const shift = Math.min(SLOT_COUNT - 1 - hi, Math.max(-lo, step));
            onSelect(windowFor(lo + shift, hi + shift));
        }
    }

    const hoverInfo = hoverIdx !== null && !drag
        ? `${formatClock(firstSlotStart + hoverIdx * slotMs, hours)} · ${formatBytes(slotTotals[hoverIdx])}${slots[hoverIdx][0] ? ` · ${slots[hoverIdx][0].name}` : ''}`
        : null;
    const selectionBytes = activeRange ? slotTotals.slice(activeRange[0], activeRange[1] + 1).reduce((a, b) => a + b, 0) : 0;
    const pct = (t: number) => ((t - rangeStart) / (rangeEnd - rangeStart)) * 100;
    const slotCenterPct = (i: number) => ((i + 0.5) / SLOT_COUNT) * 100;

    return (
        <div className={styles.timeline}>
            <div className={styles.header}>
                <span className={styles.title}>Timeline</span>
                <span className={styles.meta}>
                    {hoverInfo ?? (activeRange
                        ? `${formatWindow(windowFor(activeRange[0], activeRange[1]), hours)} · ${formatBytes(selectionBytes)}`
                        : `${events.length} event${events.length === 1 ? '' : 's'}`)}
                </span>
                <button
                    type="button"
                    className={`${styles.liveBtn} ${selection ? '' : styles.liveBtnActive}`}
                    onClick={() => onSelect(null)}
                    aria-pressed={!selection}
                    title={selection ? 'Back to live' : 'Showing the full range, updating live'}
                >
                    <span className={styles.liveDot} />
                    LIVE
                </button>
            </div>

            {/* Leading application of each busy stretch */}
            <div className={styles.iconLane} aria-hidden="true">
                {markers.map(m => (
                    <span
                        key={`${m.slot}-${m.app}`}
                        className={styles.iconMarker}
                        style={{ left: `${slotCenterPct(m.slot)}%`, borderColor: getAppColor(m.app) }}
                        title={`${m.app} · ${formatBytes(m.bytes)}`}
                    >
                        <AppIcon name={m.app} size={12} />
                    </span>
                ))}
            </div>

            <div
                ref={trackRef}
                className={`${styles.track} ${activeRange ? styles.trackHasSelection : ''}`}
                onPointerDown={onPointerDown}
                onPointerMove={onPointerMove}
                onPointerUp={onPointerUp}
                onPointerCancel={() => setDrag(null)}
                onPointerLeave={() => setHoverIdx(null)}
                onKeyDown={onKeyDown}
                tabIndex={0}
                role="group"
                aria-label="Client activity timeline. Arrow keys move the selected window, Shift+arrows resize it, Escape returns to live."
                data-testid="client-timeline"
            >
                {activeRange && (
                    <div
                        className={styles.selection}
                        style={{
                            left: `${(activeRange[0] / SLOT_COUNT) * 100}%`,
                            width: `${((activeRange[1] - activeRange[0] + 1) / SLOT_COUNT) * 100}%`,
                        }}
                    />
                )}
                <div className={styles.bars}>
                    {slots.map((apps, i) => {
                        const total = slotTotals[i];
                        const inSel = activeRange ? i >= activeRange[0] && i <= activeRange[1] : false;
                        const rest = apps.slice(STACKED_APPS).reduce((sum, a) => sum + a.bytes, 0);
                        return (
                            <div key={i} className={styles.slot}>
                                <div
                                    className={`${styles.bar} ${inSel ? styles.barSelected : ''} ${i === hoverIdx ? styles.barHover : ''}`}
                                    style={{ height: total > 0 ? `${Math.max(6, Math.sqrt(total / maxBytes) * 100)}%` : 0 }}
                                >
                                    {apps.slice(0, STACKED_APPS).map(a => (
                                        <div
                                            key={a.name}
                                            className={styles.segment}
                                            style={{ flexGrow: a.bytes / total, background: getAppColor(a.name) }}
                                        />
                                    ))}
                                    {rest > 0 && (
                                        <div
                                            className={styles.segment}
                                            style={{ flexGrow: rest / total, background: OTHER_COLOR }}
                                        />
                                    )}
                                </div>
                            </div>
                        );
                    })}
                </div>
                <div className={styles.events}>
                    {events.map((ev, i) => (
                        <span
                            key={i}
                            className={`${styles.event} ${ev.kind === 'connect' ? styles.eventConnect : styles.eventDisconnect}`}
                            style={{ left: `${pct(ev.t)}%` }}
                            title={`${ev.label} · ${new Date(ev.t).toLocaleString()}`}
                        />
                    ))}
                </div>
            </div>

            <div className={styles.axis}>
                <span>{formatClock(rangeStart, hours)}</span>
                <span>{formatClock(rangeStart + (rangeEnd - rangeStart) / 2, hours)}</span>
                <span>Now</span>
            </div>
        </div>
    );
}
