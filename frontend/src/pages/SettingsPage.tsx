import { useState, useMemo } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { api, ApiError, errorMessage, type DataPurgeResultDto, type OidcConfigUpdateDto } from '../api';

import { Card, Button, Input, Skeleton, SkeletonChart, NumberStepper, Tabs, Toggle, LoadError, Notice } from '../components/ui';
import { MdiIcon } from '../components/MdiIcon';
import { PageHeader } from '../components/PageHeader';
import { mdiRefresh, mdiDelete, mdiPulse, mdiDatabase, mdiAlertOutline, mdiRotateLeft, mdiAccountMultiple, mdiPuzzleOutline, mdiCog } from '@mdi/js';
import { useUrlState } from '../hooks/useUrlState';
import { useAuth } from '../hooks/useAuth';
import { useModules, MODULES } from '../hooks/useModules';
import { useInstanceName, DEFAULT_INSTANCE_NAME } from '../hooks/useBranding';
import { useToast } from '../hooks/useToast';
import { AlertsTab } from '../components/AlertsTab';
import { AuditLogTab } from '../components/AuditLogTab';
import { SettingsBackup } from '../components/SettingsBackup';
import { ApiKeysCard, UsersCard } from '../components/AccessSettings';
import { Navigate, useSearchParams } from 'react-router';
import { SETTINGS_TABS, type SettingsTab } from '../settingsTabs';
import styles from './SettingsPage.module.css';
import { DocsLink } from '../components/DocsLink';
import { formatRelative } from '../utils';

export function SettingsPage() {
  const [tab, setTab] = useUrlState<SettingsTab>('tab', 'general');
  const [searchParams] = useSearchParams();

  // Devices are managed on the Devices page now; old links (?tab=devices, ?edit=<id>) go there
  const edit = searchParams.get('edit');
  if ((tab as string) === 'devices' || edit) {
    const params = new URLSearchParams();
    if (edit) params.set('edit', edit);
    if (searchParams.get('tls')) params.set('tls', searchParams.get('tls')!);
    const query = params.toString();
    return <Navigate to={`/devices${query ? `?${query}` : ''}`} replace />;
  }

  return (
    <div className={styles.page}>
      <PageHeader title="Settings" icon={mdiCog} subtitle="Integrations and system configuration" />

      <Tabs items={SETTINGS_TABS} value={tab} onChange={setTab} />

      {tab === 'general' && <GeneralTab />}
      {tab === 'modules' && <ModulesTab />}
      {tab === 'traffic' && <TrafficSettingsTab />}
      {tab === 'retention' && <DataRetentionTab />}
      {tab === 'auth' && <><UsersCard /><ApiKeysCard /><AuthenticationTab /></>}
      {tab === 'alerts' && <AlertsTab />}
      {tab === 'audit' && <AuditLogTab />}
    </div>
  );
}

function GeneralTab() {
  const queryClient = useQueryClient();
  const toast = useToast();
  const instanceName = useInstanceName();
  const [draft, setDraft] = useState<string | null>(null);
  const value = draft ?? instanceName;

  const saveMut = useMutation({
    mutationFn: (name: string) => api.updateBranding(name),
    onSuccess: (next) => {
      queryClient.setQueryData(['branding'], next);
      setDraft(null);
      toast.success('Instance name saved');
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  return (
    <>
      <Card title="Instance">
        <p className={styles.settingDesc} style={{ padding: '0 0 12px' }}>
          The name shown in the sidebar, the browser tab and on the sign-in screen — useful to tell several
          installations apart. Leave it empty to use the default, {DEFAULT_INSTANCE_NAME}.
        </p>
        <div className={styles.instanceRow}>
          <Input
            label="Instance name"
            value={value}
            maxLength={60}
            placeholder={DEFAULT_INSTANCE_NAME}
            onChange={(e) => setDraft(e.target.value)}
          />
          <Button disabled={draft === null || draft.trim() === instanceName || saveMut.isPending} onClick={() => saveMut.mutate(value.trim())}>
            Save
          </Button>
        </div>
      </Card>
      <SettingsBackup />
    </>
  );
}

/* ────────────────────── Modules Tab ────────────────────── */

function ModulesTab() {
  const queryClient = useQueryClient();
  const toast = useToast();
  const { isEnabled, isLoading } = useModules();
  const updateMut = useMutation({
    mutationFn: api.updateModules,
    onSuccess: (data) => queryClient.setQueryData(['modules'], data),
    onError: (e) => toast.error(errorMessage(e)),
  });

  return (
    <Card title="Modules" actions={<DocsLink page="settings.md#modules" topic="modules" />}>
      <p className={styles.settingDesc} style={{ padding: '0 0 12px' }}>
        Turn off the sections you don't need. A disabled module disappears from the sidebar and the
        background services stop collecting the data only it uses, which lowers router, CPU and database load.
        Data already stored is kept until its retention period expires. Dashboard, devices and latency monitoring are always on.
      </p>
      <div className={styles.settingsList}>
        {MODULES.map(({ id, label, saves }) => {
          const enabled = isEnabled(id) ?? true;
          return (
            <div key={id} className={styles.settingItem}>
              <div className={styles.settingInfo}>
                <div className={styles.settingHeader}>
                  <MdiIcon path={mdiPuzzleOutline} size={15} className={styles.settingIcon} />
                  <span className={styles.settingLabel}>{label}</span>
                  <span className={`${styles.settingStatus} ${enabled ? styles.enabled : styles.disabled}`}>
                    {enabled ? 'Enabled' : 'Disabled'}
                  </span>
                </div>
                <p className={styles.settingDesc}>When off, stops: {saves}</p>
              </div>
              <Toggle
                aria-label={`${label} module`}
                checked={enabled}
                disabled={isLoading || updateMut.isPending}
                onChange={(checked) => updateMut.mutate({ [id]: checked })}
              />
            </div>
          );
        })}
      </div>
    </Card>
  );
}

function TrafficSettingsTab() {
  const queryClient = useQueryClient();
  const toast = useToast();
  const { data: settings } = useQuery({ queryKey: ['app-settings'], queryFn: api.getAppSettings });
  const updateMut = useMutation({
    mutationFn: api.updateAppSettings,
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['app-settings'] }),
    onError: (e) => toast.error(errorMessage(e)),
  });

  return (
    <>
      <Card title="Traffic Classification" actions={<DocsLink page="settings.md#dns-enrichment" topic="DNS enrichment" />}>
        <div className={styles.settingsList}>
          <div className={styles.settingItem}>
            <div className={styles.settingInfo}>
              <div className={styles.settingHeader}>
                <MdiIcon path={mdiPulse} size={15} className={styles.settingIcon} />
                <span className={styles.settingLabel}>DNS Enrichment</span>
                <span className={`${styles.settingStatus} ${settings?.dnsEnrichment ? styles.enabled : styles.disabled}`}>
                  {settings?.dnsEnrichment ? 'Active' : 'Disabled'}
                </span>
              </div>
              <p className={styles.settingDesc}>
                Query the RouterOS DNS cache to resolve destination IPs to domain names. Enables accurate application classification
                for traffic routed through CDNs (e.g. Spotify via Fastly, YouTube via Google).
                Requires that clients use the router as their DNS server.
              </p>
            </div>
            <Toggle
              aria-label="DNS enrichment"
              checked={settings?.dnsEnrichment ?? true}
              onChange={(checked) => updateMut.mutate({ dnsEnrichment: checked })}
            />
          </div>
        </div>
      </Card>

      <GeoIpSection />
      <LocalDomainsSection />
    </>
  );
}

const GEOIP_STATUS_KEY = ['geoip-status'];

/** The IPinfo token: from the server environment (read-only here) or saved by an admin, encrypted. */
function GeoIpSection() {
  const queryClient = useQueryClient();
  const toast = useToast();
  const isAdmin = useAuth().role === 'admin';
  const { data: status, error, refetch } = useQuery({
    queryKey: GEOIP_STATUS_KEY,
    queryFn: api.getGeoIpStatus,
    enabled: isAdmin,
    // While the first download with a token is under way
    refetchInterval: (q) => {
      const s = q.state.data;
      return s && s.tokenSource !== 'none' && !s.databaseLoaded && !s.downloadError ? 5000 : false;
    },
  });
  const [draft, setDraft] = useState('');
  const saveMut = useMutation({
    mutationFn: (token: string) => api.setGeoIpToken(token),
    onSuccess: (next, token) => {
      queryClient.setQueryData(GEOIP_STATUS_KEY, next);
      setDraft('');
      toast.success(token ? 'IPinfo token saved. Downloading the database…' : 'IPinfo token removed. The current database stays in use.');
    },
  });
  if (!isAdmin) return null;

  const downloading = status && status.tokenSource !== 'none' && !status.databaseLoaded && !status.downloadError;
  return (
    <Card title="GeoIP" actions={<DocsLink page="geoip.md" topic="GeoIP" />}>
      <p className={`${styles.settingDesc} ${styles.cardIntro}`}>
        Country and network operator of every public address, for the Map, the Connections page and traffic
        classification. MikroNet downloads the free IPinfo Lite database once a week; lookups stay on this server.
      </p>
      {error ? <LoadError what="the GeoIP status" error={error} onRetry={() => void refetch()} /> : !status ? <Skeleton height={72} /> : (
        <>
          <p className={`${styles.settingDesc} ${styles.cardIntro}`}>
            <strong>Database:</strong>{' '}
            {status.databaseLoaded
              ? `loaded${status.databaseUpdatedAt ? `, updated ${formatRelative(status.databaseUpdatedAt)}` : ''}`
              : downloading ? 'downloading…' : status.tokenSource === 'none' ? 'not loaded. The map stays empty until you add a token.' : 'not loaded.'}
          </p>
          {status.downloadError && <Notice tone="error" className={styles.cardIntro}>{status.downloadError}</Notice>}
          {status.tokenSource === 'env' ? (
            <p className={styles.settingDesc}>
              The token is set in the server environment (<code>IPINFO_TOKEN</code>). Change or remove it there and restart the backend.
            </p>
          ) : (
            <>
              <p className={`${styles.settingDesc} ${styles.cardIntro}`}>
                {status.tokenSource === 'settings' ? 'A token is saved. ' : 'Get a free token at '}
                {status.tokenSource === 'none' && <><a href="https://ipinfo.io/signup" target="_blank" rel="noopener noreferrer">ipinfo.io/signup</a>. </>}
                It's stored encrypted and never shown again. You can also set it as <code>IPINFO_TOKEN</code> in the server environment.
              </p>
              <div className={styles.tokenField}>
                <Input
                  label="IPinfo token"
                  type="password"
                  autoComplete="off"
                  value={draft}
                  placeholder={status.tokenSource === 'settings' ? 'Enter a new token to replace it' : 'Paste your token'}
                  onChange={(e) => setDraft(e.target.value)}
                  error={saveMut.isError ? errorMessage(saveMut.error) : undefined}
                />
              </div>
              <div className={styles.tokenActions}>
                <Button disabled={!draft.trim() || saveMut.isPending} onClick={() => saveMut.mutate(draft.trim())}>
                  Save token
                </Button>
                {status.tokenSource === 'settings' && (
                  <Button variant="secondary" disabled={saveMut.isPending} onClick={() => saveMut.mutate('')}>
                    Remove token
                  </Button>
                )}
              </div>
            </>
          )}
        </>
      )}
    </Card>
  );
}

/** Splits what the admin typed (commas, spaces or new lines) into domain names. */
const splitDomains = (text: string) => text.split(/[\s,]+/).filter(Boolean);

function LocalDomainsSection() {
  const queryClient = useQueryClient();
  const toast = useToast();
  const { data: settings } = useQuery({ queryKey: ['app-settings'], queryFn: api.getAppSettings });
  const saved = settings?.dnsLocalDomains.join(', ') ?? '';
  const [draft, setDraft] = useState<string | null>(null);
  const value = draft ?? saved;
  const saveMut = useMutation({
    mutationFn: (text: string) => api.updateAppSettings({ dnsLocalDomains: splitDomains(text) }),
    onSuccess: (next) => {
      queryClient.setQueryData(['app-settings'], next);
      for (const key of ['dns-stats', 'dns-top-domains', 'dns-all-domains-categories', 'dns-top-clients', 'dns-queries', 'dns-client-domains']) {
        queryClient.invalidateQueries({ queryKey: [key] });
      }
      setDraft(null);
      toast.success('Local domains saved');
    },
  });

  return (
    <Card title="Local domains" actions={<DocsLink page="settings.md#local-domains" topic="local domains" />}>
      <p className={`${styles.settingDesc} ${styles.cardIntro}`}>
        Your own domains, such as the one your servers use. The DNS page counts these domains and all their
        subdomains as local network lookups, together with single-label names and names ending in .lan, .local or .arpa.
        Separate several domains with commas.
      </p>
      <div className={styles.instanceRow}>
        <Input
          label="Domains"
          value={value}
          placeholder="example.com, home.example.net"
          onChange={(e) => setDraft(e.target.value)}
          error={saveMut.isError ? errorMessage(saveMut.error) : undefined}
        />
        <Button
          disabled={!settings || draft === null || splitDomains(draft).join(', ').toLowerCase() === saved || saveMut.isPending}
          onClick={() => saveMut.mutate(value)}
        >
          Save local domains
        </Button>
      </div>
    </Card>
  );
}

const RETENTION_FIELDS = [
  { key: 'retentionDeviceMetricsDays' as const, label: 'Device Metrics', desc: 'CPU, memory, and throughput time-series data collected from devices.', icon: mdiPulse },
  { key: 'retentionLatencyDays' as const, label: 'Latency Measurements', desc: 'Ping results to monitored hosts (Google, Cloudflare, etc.).', icon: mdiPulse },
  { key: 'retentionTrafficDays' as const, label: 'Traffic Entries', desc: 'Per-connection traffic records with application classification.', icon: mdiDatabase },
  { key: 'retentionGeoTrafficDays' as const, label: 'Geo Traffic Summaries', desc: 'Aggregated traffic volume per country over time.', icon: mdiDatabase },
  { key: 'retentionArpEntriesDays' as const, label: 'ARP Entries', desc: 'ARP table snapshots from routers (stale client records).', icon: mdiDatabase },
  { key: 'retentionClientSessionsDays' as const, label: 'Client Sessions', desc: 'Connection history logs showing when clients connected and disconnected.', icon: mdiPulse },
  { key: 'retentionDnsQueriesDays' as const, label: 'DNS Queries', desc: 'DNS query log entries captured from the router syslog.', icon: mdiDatabase },
  { key: 'retentionLogsDays' as const, label: 'Router Logs', desc: 'Live router log entries streamed via the RouterOS API.', icon: mdiDatabase },
  { key: 'retentionIconCacheDays' as const, label: 'Icon Cache', desc: 'Cached favicons/app icons, persisted in the database so a restart doesn\'t re-fetch them all at once.', icon: mdiDatabase },
  { key: 'retentionIdsDays' as const, label: 'Security Incidents', desc: 'Resolved intrusion-detection incidents and their evidence. Open incidents are never purged.', icon: mdiDatabase },
  { key: 'retentionHardwareHealthDays' as const, label: 'Hardware Health', desc: 'Readings from /system/health.', icon: mdiPulse },
  { key: 'retentionPortStatsDays' as const, label: 'Port Statistics', desc: 'PoE, optical levels and error counters per port.', icon: mdiPulse },
  { key: 'retentionCountersDays' as const, label: 'Queue & Firewall Counters', desc: 'Rates, drops and rule hit counters.', icon: mdiDatabase },
  { key: 'retentionDeviceEventsDays' as const, label: 'Device Events', desc: 'State changes: hardware, PoE, optics, VPN and routing peers.', icon: mdiDatabase },
];

function DataRetentionTab() {
  const toast = useToast();
  const queryClient = useQueryClient();
  const { data: settings } = useQuery({ queryKey: ['app-settings'], queryFn: api.getAppSettings });
  const [purgeResult, setPurgeResult] = useState<DataPurgeResultDto | null>(null);
  const [confirmReset, setConfirmReset] = useState(false);
  const [confirmResetClients, setConfirmResetClients] = useState(false);
  const [iconCacheCleared, setIconCacheCleared] = useState(false);

  const resetClientsMut = useMutation({
    mutationFn: () => api.resetClients(),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['clients'] });
      setConfirmResetClients(false);
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  const clearIconCacheMut = useMutation({
    mutationFn: () => api.clearIconCache(),
    onSuccess: () => setIconCacheCleared(true),
    onError: (e) => toast.error(errorMessage(e)),
  });

  const updateMut = useMutation({
    mutationFn: api.updateAppSettings,
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['app-settings'] }),
    onError: (e) => toast.error(errorMessage(e)),
  });

  const purgeMut = useMutation({
    mutationFn: api.purgeExpiredData,
    onSuccess: (data) => setPurgeResult(data),
    onError: (e) => toast.error(errorMessage(e)),
  });

  const purgeAllMut = useMutation({
    mutationFn: api.purgeAllData,
    onSuccess: (data) => { setPurgeResult(data); setConfirmReset(false); },
    onError: (e) => toast.error(errorMessage(e)),
  });

  const [confirmPurgeIds, setConfirmPurgeIds] = useState(false);
  const [idsPurged, setIdsPurged] = useState<number | null>(null);
  const purgeIdsMut = useMutation({
    mutationFn: (resolvedOnly: boolean) => api.purgeIdsIncidents(resolvedOnly),
    onSuccess: (count) => {
      setIdsPurged(count);
      setConfirmPurgeIds(false);
      queryClient.invalidateQueries({ queryKey: ['ids'] });
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  function handleDaysChange(key: typeof RETENTION_FIELDS[number]['key'], value: string) {
    const days = parseInt(value, 10);
    if (!isNaN(days) && days >= 1 && days <= 3650) {
      updateMut.mutate({ [key]: days });
    }
  }

  const totalDeleted = purgeResult
    ? purgeResult.deviceMetricsDeleted + purgeResult.latencyDeleted + purgeResult.trafficDeleted + purgeResult.geoTrafficDeleted + purgeResult.arpEntriesDeleted + purgeResult.dnsQueriesDeleted + (purgeResult.idsIncidentsDeleted ?? 0)
    : 0;

  return (
    <>
      <Card title="Retention Periods" actions={<DocsLink page="settings.md#data-retention" topic="data retention" />}>
        <p className={styles.settingDesc} style={{ padding: '0 0 12px' }}>
          Configure how long historical data is kept. A background job automatically purges expired records every hour.
        </p>
        <div className={styles.settingsList}>
          {RETENTION_FIELDS.map(({ key, label, desc, icon }) => (
            <div key={key} className={styles.settingItem}>
              <div className={styles.settingInfo}>
                <div className={styles.settingHeader}>
                  <MdiIcon path={icon} size={15} className={styles.settingIcon} />
                  <span className={styles.settingLabel}>{label}</span>
                  <span className={`${styles.settingStatus} ${styles.enabled}`}>
                    {settings?.[key] ?? '—'} days
                  </span>
                </div>
                <p className={styles.settingDesc}>{desc}</p>
              </div>
              <div className={styles.retentionInput}>
                <NumberStepper
                  className={styles.retentionStepper}
                  min={1}
                  max={3650}
                  value={settings?.[key] ?? ''}
                  onChange={(v) => handleDaysChange(key, String(v))}
                  aria-label={label}
                />
                <span className={styles.daysLabel}>days</span>
              </div>
            </div>
          ))}
        </div>
      </Card>

      <Card title="Purge Data">
        <div className={styles.purgeSection}>
          <div className={styles.purgeRow}>
            <div className={styles.purgeInfo}>
              <span className={styles.settingLabel}>Purge Expired Records</span>
              <p className={styles.settingDesc}>
                Delete all records older than their configured retention period. This runs automatically every hour.
              </p>
            </div>
            <Button variant="secondary" onClick={() => purgeMut.mutate()} disabled={purgeMut.isPending}>
              <MdiIcon path={mdiDatabase} size={14} />
              {purgeMut.isPending ? 'Purging...' : 'Purge Now'}
            </Button>
          </div>

          <div className={styles.purgeDivider} />

          <div className={styles.purgeRow}>
            <div className={styles.purgeInfo}>
              <span className={styles.settingLabel}>Reset All Statistics</span>
              <p className={styles.settingDesc}>
                Delete <strong>all</strong> device metrics, latency measurements, traffic entries, geo summaries, and ARP entries. This cannot be undone.
              </p>
            </div>
            {!confirmReset ? (
              <Button variant="danger" onClick={() => setConfirmReset(true)}>
                <MdiIcon path={mdiDelete} size={14} />
                Reset All Stats
              </Button>
            ) : (
              <div className={styles.confirmGroup}>
                <Button variant="danger" onClick={() => purgeAllMut.mutate()} disabled={purgeAllMut.isPending}>
                  <MdiIcon path={mdiAlertOutline} size={14} />
                  {purgeAllMut.isPending ? 'Deleting...' : 'Confirm Reset'}
                </Button>
                <Button variant="secondary" onClick={() => setConfirmReset(false)}>Cancel</Button>
              </div>
            )}
          </div>

          <div className={styles.purgeDivider} />

          <div className={styles.purgeRow}>
            <div className={styles.purgeInfo}>
              <span className={styles.settingLabel}>Reset Client List</span>
              <p className={styles.settingDesc}>
                Delete all discovered clients. They will be re-discovered automatically on the next poll cycle. Use this to clear stale or external entries.
              </p>
            </div>
            {!confirmResetClients ? (
              <Button variant="secondary" onClick={() => setConfirmResetClients(true)}>
                <MdiIcon path={mdiRotateLeft} size={14} />
                Reset Clients
              </Button>
            ) : (
              <div className={styles.confirmGroup}>
                <Button variant="danger" onClick={() => resetClientsMut.mutate()} disabled={resetClientsMut.isPending}>
                  <MdiIcon path={mdiAccountMultiple} size={14} />
                  {resetClientsMut.isPending ? 'Resetting...' : 'Confirm Reset'}
                </Button>
                <Button variant="secondary" onClick={() => setConfirmResetClients(false)}>Cancel</Button>
              </div>
            )}
          </div>

          <div className={styles.purgeDivider} />

          <div className={styles.purgeRow}>
            <div className={styles.purgeInfo}>
              <span className={styles.settingLabel}>Clear Icon Cache</span>
              <p className={styles.settingDesc}>
                Clear all cached favicons and application icons (in-memory and the persistent database cache above). They will be re-fetched on next page load.
              </p>
            </div>
            <Button variant="secondary" onClick={() => clearIconCacheMut.mutate()} disabled={clearIconCacheMut.isPending}>
              <MdiIcon path={mdiRefresh} size={14} />
              {clearIconCacheMut.isPending ? 'Clearing...' : iconCacheCleared ? 'Cleared ✓' : 'Clear Icons'}
            </Button>
          </div>

          <div className={styles.purgeDivider} />

          <div className={styles.purgeRow}>
            <div className={styles.purgeInfo}>
              <span className={styles.settingLabel}>Purge Security Incidents</span>
              <p className={styles.settingDesc}>
                Delete recorded intrusion-detection incidents and their evidence. <strong>Resolved</strong> keeps anything still active;
                <strong> all</strong> also clears active ones, which are recorded again on their next hit. Mutes and feed settings are kept.
                {idsPurged !== null && <> Deleted {idsPurged.toLocaleString()} incident{idsPurged === 1 ? '' : 's'}.</>}
              </p>
            </div>
            {!confirmPurgeIds ? (
              <div className={styles.confirmGroup}>
                <Button variant="secondary" onClick={() => purgeIdsMut.mutate(true)} disabled={purgeIdsMut.isPending}>
                  <MdiIcon path={mdiDatabase} size={14} />
                  {purgeIdsMut.isPending ? 'Purging...' : 'Purge Resolved'}
                </Button>
                <Button variant="danger" onClick={() => setConfirmPurgeIds(true)} disabled={purgeIdsMut.isPending}>
                  <MdiIcon path={mdiDelete} size={14} />
                  Purge All
                </Button>
              </div>
            ) : (
              <div className={styles.confirmGroup}>
                <Button variant="danger" onClick={() => purgeIdsMut.mutate(false)} disabled={purgeIdsMut.isPending}>
                  <MdiIcon path={mdiAlertOutline} size={14} />
                  {purgeIdsMut.isPending ? 'Deleting...' : 'Confirm Purge'}
                </Button>
                <Button variant="secondary" onClick={() => setConfirmPurgeIds(false)}>Cancel</Button>
              </div>
            )}
          </div>

          {purgeResult && (
            <div className={styles.purgeResult}>
              <span className={styles.purgeResultTitle}>Purge complete — {totalDeleted.toLocaleString()} records deleted</span>
              <div className={styles.purgeResultGrid}>
                <span>Device Metrics: {purgeResult.deviceMetricsDeleted.toLocaleString()}</span>
                <span>Latency: {purgeResult.latencyDeleted.toLocaleString()}</span>
                <span>Traffic: {purgeResult.trafficDeleted.toLocaleString()}</span>
                <span>Geo Traffic: {purgeResult.geoTrafficDeleted.toLocaleString()}</span>
                <span>ARP Entries: {purgeResult.arpEntriesDeleted.toLocaleString()}</span>
                <span>DNS Queries: {purgeResult.dnsQueriesDeleted.toLocaleString()}</span>
                <span>Security Incidents: {(purgeResult.idsIncidentsDeleted ?? 0).toLocaleString()}</span>
              </div>
            </div>
          )}
        </div>
      </Card>
    </>
  );
}

/* ────────────────────── Authentication Tab ────────────────────── */

function AuthenticationTab() {
  const queryClient = useQueryClient();
  const { reinitialize } = useAuth();
  const { data: oidcConfig, isLoading, error, refetch } = useQuery({
    queryKey: ['oidc-admin-config'],
    queryFn: api.getOidcAdminConfig,
    staleTime: 60_000,
  });

  const [hasChanges, setHasChanges] = useState(false);
  const [setupCode, setSetupCode] = useState('');
  const [formDraft, setFormDraft] = useState<OidcConfigUpdateDto>({});

  const baseForm = useMemo<OidcConfigUpdateDto>(() => {
    if (!oidcConfig) return {};
    return {
      enabled: oidcConfig.enabled,
      authority: oidcConfig.authority ?? '',
      clientId: oidcConfig.clientId ?? '',
      adminGroups: oidcConfig.adminGroups ?? '',
      viewerGroups: oidcConfig.viewerGroups ?? '',
      groupsClaim: oidcConfig.groupsClaim,
    };
  }, [oidcConfig]);

  const form = hasChanges ? formDraft : baseForm;

  const updateMut = useMutation({
    mutationFn: (dto: OidcConfigUpdateDto) => api.updateOidcConfig({ ...dto, setupCode: setupCode || undefined }),
    onSuccess: (_data, dto) => {
      queryClient.invalidateQueries({ queryKey: ['oidc-admin-config'] });
      setHasChanges(false);
      setSetupCode('');
      // If OIDC was just enabled with valid config, re-init auth (triggers auto-redirect to IdP)
      if (dto.enabled && dto.authority && dto.clientId) {
        reinitialize();
      }
    },
  });

  function updateField<K extends keyof OidcConfigUpdateDto>(key: K, value: OidcConfigUpdateDto[K]) {
    setFormDraft(prev => ({ ...(hasChanges ? prev : baseForm), [key]: value }));
    setHasChanges(true);
  }

  if (isLoading) return <SkeletonChart height={200} />;
  // Saving a blank form would replace the stored settings
  if (error && !oidcConfig) return <Card title="Single sign-on (OIDC)"><LoadError what="the sign-in settings" error={error} onRetry={() => void refetch()} /></Card>;

  const setupCodeError = updateMut.error instanceof ApiError && updateMut.error.field === 'setupCode' ? updateMut.error.message : undefined;

  return (
    <Card title="Single sign-on (OIDC)" actions={<DocsLink page="authentication.md" topic="setting up sign-in" />}>
      <p className={styles.description}>
        Configure an OpenID Connect identity provider to secure the application.
        When enabled, users can sign in through the identity provider, next to the users above.
        Groups from the identity provider are mapped to application roles.
      </p>

      <div className={styles.formGrid}>
        <label className={styles.label}>
          <span>Enabled</span>
          <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
            <input
              type="checkbox"
              checked={form.enabled ?? false}
              onChange={e => updateField('enabled', e.target.checked)}
            />
            <span className={styles.hint}>{form.enabled ? 'Sign-in with the identity provider is on' : 'Off'}</span>
          </div>
        </label>

        <label className={styles.label}>
          <span>Authority URL</span>
          <Input
            value={form.authority ?? ''}
            onChange={e => updateField('authority', e.target.value)}
            placeholder="https://auth.example.com/application/o/myapp"
          />
          <span className={styles.hint}>The OIDC issuer/authority URL (e.g. authentik application provider URL)</span>
        </label>

        <label className={styles.label}>
          <span>Client ID</span>
          <Input
            value={form.clientId ?? ''}
            onChange={e => updateField('clientId', e.target.value)}
            placeholder="my-app-client-id"
          />
        </label>

        <label className={styles.label}>
          <span>Groups Claim</span>
          <Input
            value={form.groupsClaim ?? 'groups'}
            onChange={e => updateField('groupsClaim', e.target.value)}
            placeholder="groups"
          />
          <span className={styles.hint}>The JWT claim name that contains the user&apos;s group memberships</span>
        </label>

        <label className={styles.label}>
          <span>Admin Groups</span>
          <Input
            value={form.adminGroups ?? ''}
            onChange={e => updateField('adminGroups', e.target.value)}
            placeholder="network-admins, infra-team"
          />
          <span className={styles.hint}>Comma-separated group names that grant admin access (can manage settings)</span>
        </label>

        <label className={styles.label}>
          <span>Viewer Groups</span>
          <Input
            value={form.viewerGroups ?? ''}
            onChange={e => updateField('viewerGroups', e.target.value)}
            placeholder="network-viewers, all-staff"
          />
          <span className={styles.hint}>Comma-separated group names that grant viewer access (read-only dashboard)</span>
        </label>
      </div>

      {oidcConfig?.setupCodeRequired && (
        <div className={styles.formGrid}>
          <div className={styles.label}>
            <Input
              label="Setup code"
              value={setupCode}
              autoComplete="off"
              spellCheck={false}
              placeholder="xxxx-xxxx-xxxx"
              onChange={e => { setSetupCode(e.target.value); if (updateMut.isError) updateMut.reset(); }}
              error={setupCodeError}
            />
            <span className={styles.hint}>
              While sign-in is off, anyone on your network can open this page. The code shows that you have access to the
              server: run <code>docker compose logs backend</code> and copy the last setup code.
            </span>
          </div>
        </div>
      )}
      {updateMut.isError && !setupCodeError && <Notice tone="error" title="Couldn't save the configuration">{errorMessage(updateMut.error)}</Notice>}

      <div className={styles.actions}>
        <Button
          variant="primary"
          onClick={() => updateMut.mutate(form)}
          disabled={!hasChanges || updateMut.isPending}
        >
          {updateMut.isPending ? 'Saving...' : 'Save Configuration'}
        </Button>
        {updateMut.isSuccess && <span className={styles.success}>Configuration saved</span>}
      </div>
    </Card>
  );
}
