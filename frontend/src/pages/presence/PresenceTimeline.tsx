import { memo, useEffect, useMemo, useState, type PointerEvent } from 'react';
import type { PresenceDto, PresenceInterval, PresencePersonDto } from '../../api';
import { formatWhen } from '../../utils';
import styles from './PresenceTimeline.module.css';

const HOUR_MS = 3_600_000;
/** A short stay is drawn at least this wide (share of the range), so it stays visible. */
const MIN_SHARE = 0.004;
/** Labels right of this share of the range would run into "now". */
const LABEL_LIMIT = 0.93;
/** The same for a narrow axis, where a label further left than the first share would also stick out of the card. */
const NARROW_LABELS = [0.08, 0.85] as const;

interface Tick {
  t: number;
  label: string;
  /** The label stands for the whole day after the line, not for the moment at the line. */
  day: boolean;
  /** Left out when the axis is narrow. */
  minor: boolean;
}

/** Whole hours (every 3, the ones between 6-hour steps minor) up to 2 days, else midnights; in local time. */
function axisTicks(start: number, end: number): Tick[] {
  const byDay = end - start > 48 * HOUR_MS;
  const step = byDay ? 24 : 3;
  const first = new Date(start);
  const ticks: Tick[] = [];
  for (let hour = step; ; hour += step) {
    // Built from calendar fields, so ticks stay on whole hours across a daylight saving change
    const d = new Date(first.getFullYear(), first.getMonth(), first.getDate(), hour);
    const t = d.getTime();
    if (t >= end) return ticks;
    if (t <= start) continue;
    ticks.push({
      t,
      label: byDay ? d.toLocaleDateString([], { weekday: 'short' }) : d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }),
      day: byDay,
      minor: hour % 6 !== 0,
    });
  }
}

function describeIntervals(intervals: PresenceInterval[], to: string): string {
  if (intervals.length === 0) return 'Not at home in this range';
  return 'At home ' + intervals.map(i => `${formatWhen(i.from)} to ${i.to === to ? 'now' : formatWhen(i.to)}`).join(', ');
}

/** "Home 10:02 to 13:05": the stay or absence at `t`. An end outside the range is unknown, so it isn't given. */
function describeAt(intervals: PresenceInterval[], t: number, start: number, end: number): string {
  const spans = intervals.map(i => ({ from: Date.parse(i.from), to: Date.parse(i.to) }));
  // A stay that really contains `t` goes before a short one that is only drawn that wide
  const stay = spans.find(s => t >= s.from && t <= s.to)
    ?? spans.find(s => t >= s.from && t <= s.from + MIN_SHARE * (end - start));
  const state = stay ? 'Home' : 'Away';
  const from = stay ? stay.from : spans.filter(s => s.to < t).at(-1)?.to ?? start;
  const to = stay ? stay.to : spans.find(s => s.from > t)?.from ?? end;
  if (from <= start) return to >= end ? `${state} the whole time` : `${state} until ${formatWhen(to)}`;
  return to >= end ? `${state} since ${formatWhen(from)}` : `${state} ${formatWhen(from)} to ${formatWhen(to)}`;
}

const percent = (share: number) => `${share * 100}%`;

/** One person's stays over the grid lines. Memoised: describing every stay is too slow to repeat on each pointer move. */
const Bar = memo(function Bar({ person, data, ticks }: { person: PresencePersonDto; data: PresenceDto; ticks: Tick[] }) {
  const start = Date.parse(data.from);
  const shareOf = (t: number) => (t - start) / (Date.parse(data.to) - start);
  return (
    <>
      {ticks.map(k => <span key={k.t} className={styles.gridLine} style={{ left: percent(shareOf(k.t)) }} />)}
      <div className={styles.bar} role="img" aria-label={`${person.name}: ${describeIntervals(person.intervals, data.to)}`}>
        {person.intervals.map(i => {
          const left = shareOf(Date.parse(i.from));
          const width = Math.max(shareOf(Date.parse(i.to)) - left, MIN_SHARE);
          return <span key={i.from} className={styles.segment} style={{ left: percent(left), width: percent(width) }} />;
        })}
      </div>
    </>
  );
});

/** When each person was home, one bar per person on a shared time axis. Pointing at a bar (or tapping it) gives the time. */
export function PresenceTimeline({ data }: { data: PresenceDto }) {
  const [cursor, setCursor] = useState<{ key: string; share: number } | null>(null);
  const start = Date.parse(data.from);
  const end = Date.parse(data.to);
  const shareOf = (t: number) => (t - start) / (end - start);
  const ticks = useMemo(() => axisTicks(start, end), [start, end]);
  const wideOnly = (k: Tick) => k.minor || shareOf(k.t) > NARROW_LABELS[1] || (!k.day && shareOf(k.t) < NARROW_LABELS[0]);

  // After a tap the time stays until the next tap. Capturing, so a tap on another bar can set it again.
  const pointing = cursor !== null;
  useEffect(() => {
    if (!pointing) return;
    const clear = () => setCursor(null);
    document.addEventListener('pointerdown', clear, true);
    return () => document.removeEventListener('pointerdown', clear, true);
  }, [pointing]);

  const pointAt = (key: string) => (e: PointerEvent<HTMLDivElement>) => {
    const { left, width } = e.currentTarget.getBoundingClientRect();
    setCursor({ key, share: Math.min(1, Math.max(0, (e.clientX - left) / width)) });
  };

  return (
    <div className={styles.timeline}>
      {data.people.map(p => {
        const t = cursor?.key === p.key ? start + cursor.share * (end - start) : null;
        return (
          <div key={p.key} className={styles.row}>
            <span className={styles.name} title={p.name}>{p.name}</span>
            <div
              className={styles.track}
              onPointerDown={pointAt(p.key)}
              onPointerMove={pointAt(p.key)}
              onPointerLeave={e => { if (e.pointerType !== 'touch') setCursor(null); }}
              onPointerCancel={() => setCursor(null)}
            >
              <Bar person={p} data={data} ticks={ticks} />
              {cursor && <span className={styles.cursor} style={{ left: percent(cursor.share) }} />}
              {cursor && t !== null && (
                // Shifted by its own share of the width, so it never leaves the bar's ends
                <div
                  className={styles.tooltip}
                  style={{ left: percent(cursor.share), transform: `translateX(-${percent(cursor.share)})` }}
                  aria-hidden="true"
                  data-testid="presence-tooltip"
                >
                  <div className={styles.tooltipTime}>{formatWhen(t)}</div>
                  <div className={styles.tooltipName}>{p.name}</div>
                  <div>{describeAt(p.intervals, t, start, end)}</div>
                </div>
              )}
            </div>
          </div>
        );
      })}
      <div className={styles.axis} aria-hidden="true" data-testid="presence-axis">
        {ticks.filter(k => shareOf(k.t) <= LABEL_LIMIT).map(k => (
          <span
            key={k.t}
            className={`${k.day ? styles.dayTick : styles.tick} ${wideOnly(k) ? styles.wideOnly : ''}`}
            style={{ left: percent(shareOf(k.t)) }}
          >
            {k.label}
          </span>
        ))}
        <span className={styles.now}>now</span>
      </div>
    </div>
  );
}
