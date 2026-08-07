import { useState, useEffect, useRef, useCallback } from 'react';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { Card } from '../components/ui';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { useUrlState } from '../hooks/useUrlState';
import { MdiIcon } from '../components/MdiIcon';
import { mdiTextBoxMultiple, mdiMagnify, mdiConnection, mdiLanDisconnect } from '@mdi/js';
import { api } from '../api';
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
  info: '#00b373',
  warning: '#f5a623',
  error: '#f03d3d',
  critical: '#f03d3d',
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

export function LogsPage() {
  const queryClient = useQueryClient();
  const [filter, setFilter] = useState('');
  const [topicFilter, setTopicFilter] = useUrlState('topic');
  const [autoScroll, setAutoScroll] = useState(true);
  const logEndRef = useRef<HTMLDivElement>(null);
  const containerRef = useRef<HTMLDivElement>(null);

  const { data } = useQuery({
    queryKey: ['router-logs'],
    queryFn: fetchLogs,
    refetchInterval: 5000, // Fallback polling; SignalR handles real-time
  });

  // Listen for SignalR RouterLog events to prepend new entries
  useEffect(() => {
    let connection: { on: (event: string, cb: (data: RouterLogEntry) => void) => void; off: (event: string) => void; stop: () => Promise<void> } | null = null;

    async function setupListener() {
      try {
        const signalR = await import('@microsoft/signalr');
        const conn = new signalR.HubConnectionBuilder()
          .withUrl('/hubs/network')
          .withAutomaticReconnect()
          .build();

        conn.on('RouterLog', (entry: RouterLogEntry) => {
          queryClient.setQueryData<LogsResponse>(['router-logs'], (old) => {
            if (!old) return { entries: [entry], connected: true };
            const entries = [entry, ...old.entries].slice(0, 500);
            return { entries, connected: true };
          });
        });

        await conn.start();
        connection = conn;
      } catch {
        // SignalR unavailable — rely on polling
      }
    }

    setupListener();
    return () => {
      if (connection) {
        connection.stop();
      }
    };
  }, [queryClient]);

  // Auto-scroll to bottom when new entries arrive
  useEffect(() => {
    if (autoScroll && logEndRef.current) {
      logEndRef.current.scrollIntoView({ behavior: 'smooth' });
    }
  }, [data?.entries?.length, autoScroll]);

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
      <PageHeader title="Router Logs" icon={mdiTextBoxMultiple} subtitle={
        connected
          ? `Live stream · ${entries.length} entries`
          : 'Disconnected — waiting for router'
      }>
        <RefreshButton queryKeys={['router-logs']} />
      </PageHeader>

      <Card title="Log Stream">
        <div className={styles.toolbar}>
          <div className={styles.searchWrap}>
            <MdiIcon path={mdiMagnify} size={14} className={styles.searchIcon} />
            <input
              className={styles.searchInput}
              placeholder="Filter messages…"
              value={filter}
              onChange={e => setFilter(e.target.value)}
            />
          </div>

          <div className={styles.topicFilters}>
            <button
              className={`${styles.topicBtn} ${!topicFilter ? styles.topicBtnActive : ''}`}
              onClick={() => setTopicFilter(null)}
            >
              All
            </button>
            {allTopics.slice(0, 12).map(t => (
              <button
                key={t}
                className={`${styles.topicBtn} ${topicFilter === t ? styles.topicBtnActive : ''}`}
                onClick={() => setTopicFilter(topicFilter === t ? null : t)}
                style={topicFilter === t ? { borderColor: getTopicColor(t) } : undefined}
              >
                {t}
              </button>
            ))}
          </div>

          <div className={styles.statusRow}>
            <MdiIcon path={connected ? mdiConnection : mdiLanDisconnect} size={14}
              className={connected ? styles.statusConnected : styles.statusDisconnected} />
            <span className={styles.statusText}>{connected ? 'Connected' : 'Disconnected'}</span>
            {!autoScroll && (
              <button className={styles.scrollBtn} onClick={() => { setAutoScroll(true); logEndRef.current?.scrollIntoView({ behavior: 'smooth' }); }}>
                ↓ Scroll to bottom
              </button>
            )}
          </div>
        </div>

        <div className={styles.logContainer} ref={containerRef} onScroll={handleScroll}>
          {filtered.length === 0 ? (
            <div className={styles.empty}>No log entries{filter || topicFilter ? ' match the filter' : ' yet'}</div>
          ) : (
            filtered.map((entry, i) => (
              <div key={`${entry.timestamp}-${i}`} className={`${styles.logRow} ${getSeverityClass(entry.topics)}`}>
                <span className={styles.logTime}>{entry.time || new Date(entry.timestamp).toLocaleTimeString()}</span>
                <span className={styles.logTopics} style={{ color: getTopicColor(entry.topics) }}>{entry.topics}</span>
                <span className={styles.logMessage}>{entry.message}</span>
              </div>
            ))
          )}
          <div ref={logEndRef} />
        </div>
      </Card>
    </div>
  );
}
