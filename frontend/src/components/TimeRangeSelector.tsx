/* eslint-disable react-refresh/only-export-components */
import styles from './TimeRangeSelector.module.css';

export interface TimeRangeOption {
    label: string;
    hours: number;
}

export const TIME_RANGES: TimeRangeOption[] = [
    { label: '5m', hours: 5 / 60 },
    { label: '30m', hours: 0.5 },
    { label: '1h', hours: 1 },
    { label: '1d', hours: 24 },
    { label: '1w', hours: 168 },
    { label: '1M', hours: 720 },
];

export const DEFAULT_HOURS = 24;

export function TimeRangeSelector({ value, onChange }: { value: number; onChange: (hours: number) => void }) {
    return (
        <div className={styles.selector}>
            {TIME_RANGES.map((r) => (
                <button
                    key={r.label}
                    className={`${styles.option} ${value === r.hours ? styles.active : ''}`}
                    onClick={() => onChange(r.hours)}
                >
                    {r.label}
                </button>
            ))}
        </div>
    );
}

/** Format hours value to a human-readable label for use in titles */
export function formatTimeRange(hours: number): string {
    const match = TIME_RANGES.find((r) => r.hours === hours);
    return match?.label ?? `${hours}h`;
}
