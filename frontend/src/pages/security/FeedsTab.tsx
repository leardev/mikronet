import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { mdiRefresh, mdiOpenInNew } from '@mdi/js';
import { api, errorMessage } from '../../api';
import { Card, Button, SkeletonTable, Toggle, LoadError } from '../../components/ui';
import { MdiIcon } from '../../components/MdiIcon';
import { useToast } from '../../hooks/useToast';
import styles from '../SecurityPage.module.css';
import { SeverityIcon } from './SeverityIcon';
import { formatDateTime } from './shared';

export function FeedsTab({ isAdmin }: { isAdmin: boolean }) {
  const queryClient = useQueryClient();
  const toast = useToast();
  const { data: feeds, isLoading, error, refetch } = useQuery({ queryKey: ['ids', 'feeds'], queryFn: () => api.getIdsFeeds(), refetchInterval: 30_000 });
  const { data: settings } = useQuery({ queryKey: ['ids', 'settings'], queryFn: () => api.getIdsSettings() });
  const [patternsDraft, setPatternsDraft] = useState<string | null>(null);
  const [authKeyDraft, setAuthKeyDraft] = useState('');

  const saveAuthKey = useMutation({
    mutationFn: (key: string) => api.setAbuseChAuthKey(key),
    onSuccess: (next, key) => {
      queryClient.setQueryData(['ids', 'feeds'], next);
      setAuthKeyDraft('');
      toast.success(key ? 'Auth-Key saved — downloading URLhaus and ThreatFox' : 'Auth-Key removed');
    },
    onError: (e) => toast.error(errorMessage(e)),
  });
  const needsAuthKey = feeds?.some(f => f.requiresAuthKey) ?? false;
  const hasAuthKey = feeds?.some(f => f.hasAuthKey) ?? false;
  const authKeyFromEnv = feeds?.some(f => f.authKeySource === 'env') ?? false;

  const toggle = useMutation({
    mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) => api.setIdsFeedEnabled(id, enabled),
    onSuccess: (next) => queryClient.setQueryData(['ids', 'feeds'], next),
    onError: (e) => toast.error(errorMessage(e)),
  });

  const refresh = useMutation({
    mutationFn: () => api.refreshIdsFeeds(),
    onSuccess: () => toast.info('Downloading feeds in the background'),
    onError: (e) => toast.error(errorMessage(e)),
  });

  const savePatterns = useMutation({
    mutationFn: (patterns: string[]) => api.updateIdsSettings({ addressListPatterns: patterns }),
    onSuccess: (next) => {
      queryClient.setQueryData(['ids', 'settings'], next);
      setPatternsDraft(null);
      toast.success('Saved');
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  const patternsValue = patternsDraft ?? settings?.addressListPatterns.join(', ') ?? '';

  return (
    <>
      <Card
        title="Threat-intel feeds"
        actions={isAdmin && (
          <Button size="small" variant="secondary" disabled={refresh.isPending} onClick={() => refresh.mutate()}>
            <MdiIcon path={mdiRefresh} size={14} /> Refresh now
          </Button>
        )}
      >
        {isLoading ? <SkeletonTable cols={5} rows={6} /> : error && !feeds ? (
          <LoadError what="feeds" error={error} onRetry={() => void refetch()} />
        ) : (
          <div className={styles.tableWrap}>
            <table className={styles.table}>
              <thead>
                <tr>
                  <th>Feed</th>
                  <th>Type</th>
                  <th>Severity</th>
                  <th className={styles.right}>Entries</th>
                  <th>Updated</th>
                  <th>Enabled</th>
                </tr>
              </thead>
              <tbody>
                {feeds?.map(f => (
                  <tr key={f.id} className={styles.staticRow}>
                    <td className={styles.titleCell}>
                      <div className={styles.incTitle}>
                        {f.name}
                        <a href={f.infoUrl} target="_blank" rel="noopener noreferrer" className={styles.extLink} aria-label={`${f.name} website`}>
                          <MdiIcon path={mdiOpenInNew} size={12} />
                        </a>
                      </div>
                      <div className={styles.incDetail}>{f.description}</div>
                      {f.error && <div className={styles.feedError}>{f.error}</div>}
                    </td>
                    <td>{f.kind === 'Ip' ? 'IP / CIDR' : 'Domain'}</td>
                    <td><SeverityIcon severity={f.severity} /></td>
                    <td className={styles.right}>{f.enabled ? f.entries.toLocaleString() : '—'}</td>
                    <td>{f.updatedAt ? formatDateTime(f.updatedAt) : f.enabled ? 'Pending' : '—'}</td>
                    <td>
                      <Toggle
                        checked={f.enabled}
                        disabled={!isAdmin || toggle.isPending}
                        onChange={(enabled) => toggle.mutate({ id: f.id, enabled })}
                        aria-label={f.enabled ? `Disable ${f.name}` : `Enable ${f.name}`}
                      />
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
        {needsAuthKey && (
          <div className={styles.authKeyBox}>
            <p className={styles.muted}>
              <strong>abuse.ch Auth-Key</strong> — URLhaus and ThreatFox only download with a free key from{' '}
              <a href="https://auth.abuse.ch/" target="_blank" rel="noopener noreferrer">auth.abuse.ch</a>.
              {authKeyFromEnv
                ? <>{' '}<span className={styles.authKeySet}>The key is set in the server environment</span> (<code>ABUSECH_AUTH_KEY</code>). Change or remove it there.</>
                : <>
                    {' '}It is stored encrypted and never shown again. You can also set it as <code>ABUSECH_AUTH_KEY</code> in the server environment.{' '}
                    {hasAuthKey ? <span className={styles.authKeySet}>A key is set.</span> : 'No key set.'}
                  </>}
            </p>
            {isAdmin && !authKeyFromEnv && (
              <div className={styles.patternRow}>
                <input
                  className={styles.textInput}
                  type="password"
                  autoComplete="off"
                  value={authKeyDraft}
                  placeholder={hasAuthKey ? 'Enter a new key to replace it' : 'Paste your Auth-Key'}
                  onChange={e => setAuthKeyDraft(e.target.value)}
                  aria-label="abuse.ch Auth-Key"
                />
                <Button size="small" disabled={!authKeyDraft.trim() || saveAuthKey.isPending} onClick={() => saveAuthKey.mutate(authKeyDraft.trim())}>
                  Save
                </Button>
                {hasAuthKey && (
                  <Button size="small" variant="secondary" disabled={saveAuthKey.isPending} onClick={() => saveAuthKey.mutate('')}>
                    Remove
                  </Button>
                )}
              </div>
            )}
          </div>
        )}
      </Card>

      <Card title="Router Address Lists">
        <p className={styles.muted}>
          Dynamic address-list entries added by your own firewall rules (port-scan detection, brute-force stages) are read every minute.
          A LAN host on a watched list becomes a warning; internet hosts are rolled up per list. Wildcards: <span className="mono">*</span>.
        </p>
        <div className={styles.patternRow}>
          <input
            className={styles.textInput}
            value={patternsValue}
            disabled={!isAdmin}
            onChange={e => setPatternsDraft(e.target.value)}
            aria-label="Watched address-list patterns"
          />
          {isAdmin && (
            <Button
              size="small"
              disabled={patternsDraft === null || savePatterns.isPending}
              onClick={() => savePatterns.mutate(patternsValue.split(',').map(p => p.trim()).filter(Boolean))}
            >
              Save
            </Button>
          )}
        </div>
      </Card>

      <Card title="What Feeds the IDS">
        <ul className={styles.sourceList}>
          <li><strong>Connection table</strong> — every poll, the router's full conntrack table: scans, sweeps, threat-intel and Tor peers, risky services, DNS bypass, lateral movement, mining pools, SMTP, bulk uploads.</li>
          <li><strong>DNS log</strong> — blocklisted domains, tunnelling and DGA-style lookups. Needs <span className="mono">/system logging add topics=dns action=remote</span> pointed at MikroNet.</li>
          <li><strong>Router log</strong> — login failures and brute force, logins from the internet, configuration changes, and every firewall rule with <span className="mono">log=yes</span> (the log prefix becomes the incident name).</li>
          <li><strong>ARP and IPv6 neighbor tables</strong> — an IPv4 or IPv6 address moving to another MAC while the old one is still present, and one MAC answering for many IPv4 addresses.</li>
        </ul>
        <p className={styles.muted}>
          Dropped inbound packets never reach the connection table. To see them, add <span className="mono">log=yes log-prefix=WAN-DROP</span> to your input drop rule,
          or a port-scan rule such as <span className="mono">/ip firewall filter add chain=input protocol=tcp psd=21,3s,3,1 action=add-src-to-address-list address-list=port_scanners</span>.
        </p>
      </Card>
    </>
  );
}
