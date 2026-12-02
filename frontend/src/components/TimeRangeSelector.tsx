/* eslint-disable react-refresh/only-export-components */
import { useState, useRef, useEffect } from 'react';
import { mdiCalendar, mdiEarth } from '@mdi/js';
import { MdiIcon } from './MdiIcon';
import { OverflowMenuItem, OverflowPortal } from './HeaderOverflow';
import styles from './TimeRangeSelector.module.css';

export interface TimeRangeOption {
    label: string;
    hours: number;
}

export const TIME_RANGES: TimeRangeOption[] = [
    { label: '10m', hours: 10 / 60 },
    { label: '1h', hours: 1 },
    { label: '3h', hours: 3 },
    { label: '6h', hours: 6 },
    { label: '1d', hours: 24 },
    { label: '1w', hours: 168 },
];

export const DEFAULT_HOURS = 24;

export interface TimeRange {
    hours: number;
    /** Custom from/to (ISO strings) — when set, overrides hours */
    from?: string;
    to?: string;
}

export function TimeRangeSelector({ value, onChange, onCustomRange }: {
    value: number;
    onChange: (hours: number) => void;
    /** Optional: called with { from, to } when a custom range is applied */
    onCustomRange?: (from: string, to: string) => void;
}) {
    const [showCustom, setShowCustom] = useState(false);
    const [customFrom, setCustomFrom] = useState(() => {
        const d = new Date();
        return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}T00:00:00`;
    });
    const [customTo, setCustomTo] = useState(() => {
        const d = new Date();
        return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}T23:59:59`;
    });
    const [isCustomActive, setIsCustomActive] = useState(false);
    const popoverRef = useRef<HTMLDivElement>(null);

    useEffect(() => {
        if (!showCustom) return;
        function handleClickOutside(e: MouseEvent) {
            if (popoverRef.current && !popoverRef.current.contains(e.target as Node)) {
                setShowCustom(false);
            }
        }
        document.addEventListener('mousedown', handleClickOutside);
        return () => document.removeEventListener('mousedown', handleClickOutside);
    }, [showCustom]);

    function handlePresetClick(hours: number) {
        setIsCustomActive(false);
        onChange(hours);
    }

    function handleApplyCustom() {
        if (!customFrom || !customTo) return;
        const fromDate = new Date(customFrom);
        const toDate = new Date(customTo);
        if (fromDate >= toDate) return;
        const diffHours = (toDate.getTime() - fromDate.getTime()) / 3_600_000;
        setIsCustomActive(true);
        setShowCustom(false);
        if (onCustomRange) {
            onCustomRange(fromDate.toISOString(), toDate.toISOString());
        } else {
            onChange(diffHours);
        }
    }

    const isPresetActive = !isCustomActive;

    return (
        <div className={styles.selector}>
            {TIME_RANGES.map((r) => (
                <button
                    key={r.label}
                    className={`${styles.option} ${isPresetActive && value === r.hours ? styles.active : ''}`}
                    onClick={() => handlePresetClick(r.hours)}
                >
                    {r.label}
                </button>
            ))}
            <div className={styles.customWrap} ref={popoverRef}>
                <button
                    className={`${styles.option} ${styles.customBtn} ${isCustomActive ? styles.active : ''}`}
                    onClick={() => setShowCustom(s => !s)}
                    title="Custom range"
                >
                    <MdiIcon path={mdiCalendar} size={13} />
                </button>
                {showCustom && (
                    <div className={styles.customPopover}>
                        <label className={styles.customLabel}>
                            From
                            <input
                                type="datetime-local"
                                className={styles.customInput}
                                value={customFrom}
                                onChange={e => setCustomFrom(e.target.value)}
                            />
                        </label>
                        <label className={styles.customLabel}>
                            To
                            <input
                                type="datetime-local"
                                className={styles.customInput}
                                value={customTo}
                                onChange={e => setCustomTo(e.target.value)}
                            />
                        </label>
                        <button className={styles.customApply} onClick={handleApplyCustom}>
                            Apply
                        </button>
                    </div>
                )}
            </div>
        </div>
    );
}

/** Format hours value to a human-readable label for use in titles */
export function formatTimeRange(hours: number): string {
    const match = TIME_RANGES.find((r) => r.hours === hours);
    if (match) return match.label;

    // Break down into human-readable units
    let totalMinutes = Math.round(hours * 60);
    const parts: string[] = [];
    const units: [string, number][] = [['y', 525960], ['mo', 43830], ['w', 10080], ['d', 1440], ['h', 60], ['m', 1]];
    for (const [label, mins] of units) {
        if (totalMinutes >= mins) {
            const count = Math.floor(totalMinutes / mins);
            totalMinutes -= count * mins;
            parts.push(`${count}${label}`);
        }
    }
    return parts.length > 0 ? parts.join(' ') : '0m';
}

const TIME_RANGE_KEY = 'timeRangeHours';

/**
 * Polling cadence for range-dependent queries. Wide ranges return far more data and
 * barely change between polls, so they refresh less often to keep the UI responsive.
 */
export function pollIntervalFor(hours: number): number {
    if (hours <= 1) return 5_000;
    if (hours <= 6) return 15_000;
    if (hours <= 24) return 30_000;
    return 60_000;
}

/** Read the shared time range from localStorage, falling back to the default. */
export function getPersistedHours(): number {
    try {
        const raw = localStorage.getItem(TIME_RANGE_KEY);
        const parsed = raw === null ? NaN : Number(raw);
        return Number.isFinite(parsed) && parsed > 0 ? parsed : DEFAULT_HOURS;
    } catch {
        return DEFAULT_HOURS;
    }
}

/** Shared time range across all pages — persisted so it survives navigation and reloads. */
export function useTimeRange(): [number, (hours: number) => void] {
    const [hours, setHoursState] = useState(getPersistedHours);
    const setHours = (h: number) => {
        setHoursState(h);
        try {
            localStorage.setItem(TIME_RANGE_KEY, String(h));
        } catch { /* ignore */ }
    };
    return [hours, setHours];
}

const EXTERNAL_ONLY_KEY = 'externalTrafficOnly';

/** Read the persisted external-only toggle state from localStorage */
export function getPersistedExternalOnly(): boolean {
    try {
        return localStorage.getItem(EXTERNAL_ONLY_KEY) === 'true';
    } catch {
        return false;
    }
}

/** Persist the external-only toggle state to localStorage */
function setPersistedExternalOnly(value: boolean) {
    try {
        localStorage.setItem(EXTERNAL_ONLY_KEY, String(value));
    } catch { /* ignore */ }
}

/** Custom hook for external-only toggle state with localStorage persistence */
export function useExternalOnly(): [boolean, (v: boolean) => void] {
    const [externalOnly, setExternalOnlyState] = useState(getPersistedExternalOnly);
    const setExternalOnly = (v: boolean) => {
        setExternalOnlyState(v);
        setPersistedExternalOnly(v);
    };
    return [externalOnly, setExternalOnly];
}

/** Toggle button to show only external (non-internal) traffic */
export function ExternalTrafficToggle({ value, onChange }: {
    value: boolean;
    onChange: (v: boolean) => void;
}) {
    return (
        <OverflowPortal
            menu={<OverflowMenuItem icon={mdiEarth} label="External traffic only" checked={value} onClick={() => onChange(!value)} />}
            inline={
                <button
                    className={`${styles.externalToggle} ${value ? styles.active : ''}`}
                    onClick={() => onChange(!value)}
                    title={value ? 'Showing external traffic only — click to show all traffic' : 'Show only external traffic (exclude internal/LAN)'}
                >
                    <MdiIcon path={mdiEarth} size={13} />
                    External Only
                </button>
            }
        />
    );
}
