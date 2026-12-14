import { memo, useState, useEffect, useRef, useCallback } from 'react';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { Card, SearchInput, FilterChip, Button, LoadError } from '../components/ui';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { LivePauseButton } from '../components/LivePauseButton';
import { isLivePaused, useLivePaused } from '../hooks/useLivePause';
import { useUrlState } from '../hooks/useUrlState';
import { MdiIcon } from '../components/MdiIcon';
import { mdiTextBoxMultiple, mdiConnection, mdiLanDisconnect, mdiArrowDown } from '@mdi/js';
import { api } from '../api';
import { LIVE_FALLBACK_MS, onLiveEvent } from '../liveEvents';
import styles from './LogsPage.module.css';

interface RouterLogEntry {
  timestamp: string;
  time: string;
  topics: string;
  message: string;
}

interface LogsResponse {
  entries: RouterLogEntry[];
  connected: boolean;
}

const TOPIC_COLORS: Record<string, string> = {
  system: '#00b4d8',
  info: 'var(--color-success)',
  warning: 'var(--color-warning)',
  error: 'var(--color-error)',
  critical: 'var(--color-error)',
  firewall: '#9b59b6',
  dhcp: '#4da6ff',
  dns: '#006fff',
  wireless: '#e67e22',
  interface: '#1abc9c',
  ipsec: '#f39c12',
  ospf: '#2ecc71',
  bgp: '#e74c3c',
  script: '#95a5a6',
};

function getTopicColor(topics: string): string {
  const parts = topics.split(',').map(t => t.trim().toLowerCase());
  for (const p of parts) {
    if (TOPIC_COLORS[p]) return TOPIC_COLORS[p];
  }
  return 'var(--text-secondary)';
}

function getSeverityClass(topics: string): string {
  const lower = topics.toLowerCase();
  if (lower.includes('error') || lower.includes('critical')) return styles.severityError;
  if (lower.includes('warning')) return styles.severityWarning;
  if (lower.includes('info')) return styles.severityInfo;
  return '';
}

async function fetchLogs(): Promise<LogsResponse> {
  return api.getLogs();
}

/** As many as the server keeps */
const MAX_ENTRIES = 5000;
/** Rows drawn at once; a busy router adds several a second */
const MAX_ROWS = 500;

// Takes the values, not the entry: a full list gets new entry objects with every line
const LogRow = memo(function LogRow({ timestamp, time, topics, message }: RouterLogEntry) {
  return (
    <div className={`${styles.logRow} ${getSeverityClass(topics)}`}>
      <span className={styles.logTime}>{time || new Date(timestamp).toLocaleTimeString()}</span>
      <span className={styles.logTopics} style={{ color: getTopicColor(topics) }}>{topics}</span>
      <span className={styles.logMessage}>{message}</span>
    </div>
  );
});

/** Entries with a key that stays the same when older ones are dropped from the list. */
function keyed(entries: RouterLogEntry[]) {
  const seen = new Map<string, number>();
  return entries.map(entry => {
    const id = `${entry.timestamp}|${entry.topics}|${entry.message}`;
    const n = (seen.get(id) ?? 0) + 1;
    seen.set(id, n);
    return { key: `${id}|${n}`, entry };
  });
}

export function LogsPage() {
  const queryClient = useQueryClient();
  const paused = useLivePaused();
  const [filter, setFilter] = useState('');
  const [topicFilter, setTopicFilter] = useUrlState('topic');
  const [autoScroll, setAutoScroll] = useState(true);
  const containerRef = useRef<HTMLDivElement>(null);

  // Scrolls the log list only: scrollIntoView would also scroll the page, past its header on phones
  const scrollLogToEnd = useCallback(() => {
    const el = containerRef.current;
    el?.scrollTo({ top: el.scrollHeight, behavior: 'smooth' });
  }, []);

  const { data, isLoading, error, refetch } = useQuery({
    queryKey: ['router-logs'],
    queryFn: fetchLogs,
    refetchInterval: paused ? false : LIVE_FALLBACK_MS, // Live events add entries as they arrive
    refetchOnWindowFocus: !paused,
  });

  // New entries arrive on the shared live-updates stream (opened by the layout)
  useEffect(() => onLiveEvent<RouterLogEntry>('RouterLog', entry => {
    // Entries that arrive while paused come with the refetch on resume
    if (isLivePaused()) return;
    queryClient.setQueryData<LogsResponse>(['router-logs'], (old) => {
      // Without the list, one line would pass for the whole log
      if (!old) return undefined;
      // Oldest first, like the server sends them
      const entries = [...old.entries, entry].slice(-MAX_ENTRIES);
      return { entries, connected: true };
    });
  }), [queryClient]);

  // Auto-scroll to bottom when new entries arrive (a full list keeps its length)
  const newest = data?.entries.at(-1);
  useEffect(() => {
    if (autoScroll) {
      scrollLogToEnd();
    }
  }, [newest, autoScroll, scrollLogToEnd]);

  const handleScroll = useCallback(() => {
    if (!containerRef.current) return;
    const { scrollTop, scrollHeight, clientHeight } = containerRef.current;
    // If user scrolled up more than 100px from bottom, disable auto-scroll
    setAutoScroll(scrollHeight - scrollTop - clientHeight < 100);
  }, []);

  const entries = data?.entries ?? [];
  const connected = data?.connected ?? false;

  // Collect unique topics for filter (exclude empty strings)
  const allTopics = [...new Set(entries.flatMap(e => e.topics.split(',').map(t => t.trim().toLowerCase()).filter(Boolean)))].sort();

  const filtered = entries.filter(e => {
    // Skip entries with no message (empty keepalive rows from RouterOS)
    if (!e.message && !e.topics) return false;
    if (filter && !e.message.toLowerCase().includes(filter.toLowerCase()) && !e.topics.toLowerCase().includes(filter.toLowerCase())) {
      return false;
    }
    if (topicFilter && !e.topics.toLowerCase().includes(topicFilter)) {
      return false;
    }
    return true;
  });

  return (
    <div className={styles.page}>
      <PageHeader title="Logs" icon={mdiTextBoxMultiple} subtitle="Live router log stream">
        <LivePauseButton paused={paused} queryKeys={['router-logs']} />
        <RefreshButton queryKeys={['router-logs']} />
      </PageHeader>

      <Card title="Log Stream" fill>
        <div className={styles.toolbar}>
          <SearchInput
            placeholder="Filter messages…"
            value={filter}
            onChange={setFilter}
          />

          <div className={styles.topicFilters}>
            <FilterChip active={!topicFilter} onClick={() => setTopicFilter(null)}>
              All
            </FilterChip>
            {allTopics.slice(0, 12).map(t => (
              <FilterChip
                key={t}
                active={topicFilter === t}
                color={getTopicColor(t)}
                onClick={() => setTopicFilter(topicFilter === t ? null : t)}
              >
                {t}
              </FilterChip>
            ))}
          </div>

          <div className={styles.statusRow}>
            <MdiIcon path={connected ? mdiConnection : mdiLanDisconnect} size={14}
              className={connected ? styles.statusConnected : styles.statusDisconnected} />
            <span className={styles.statusText}>{connected ? `Connected · ${entries.length} entries` : data ? 'Disconnected — waiting for router' : isLoading ? 'Loading…' : 'No connection to the server'}</span>
            {!autoScroll && (
              <Button variant="secondary" size="small" className={styles.scrollBtn} onClick={() => { setAutoScroll(true); scrollLogToEnd(); }}>
                <MdiIcon path={mdiArrowDown} size={14} /> Scroll to bottom
              </Button>
            )}
          </div>
        </div>

        <div className={styles.logContainer} ref={containerRef} onScroll={handleScroll}>
          {error && !data ? (
            <LoadError what="the log" error={error} onRetry={() => void refetch()} />
          ) : isLoading ? (
            <div className={styles.empty}>Loading log entries…</div>
          ) : filtered.length === 0 ? (
            <div className={styles.empty}>No log entries{filter || topicFilter ? ' match the filter' : ' yet'}</div>
          ) : (
            <>
              {filtered.length > MAX_ROWS && (
                <div className={styles.olderHint}>
                  Showing the newest {MAX_ROWS} of {filtered.length.toLocaleString()} entries. Filter to find older ones.
                </div>
              )}
              {keyed(filtered.slice(-MAX_ROWS)).map(({ key, entry }) => <LogRow key={key} {...entry} />)}
            </>
          )}
        </div>
      </Card>
    </div>
  );
}
