import { useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { api, type UnifiConfigCreateDto, type UnifiConfigUpdateDto } from '../api';
import { Card, Button, Input, Select, StatusBadge, EmptyState } from '../components/ui';
import { RefreshCw, Trash2, Wifi, Activity } from 'lucide-react';
import { useResizableColumns } from '../hooks/useResizableColumns';
import styles from './UnifiPage.module.css';

type SettingsTab = 'traffic' | 'unifi' | 'clients' | 'networks' | 'wifi';

export function UnifiPage() {
  const queryClient = useQueryClient();
  const [tab, setTab] = useState<SettingsTab>('traffic');

  // Config only needed for UniFi tabs — don't block page render
  const needsConfig = tab !== 'traffic';
  const { data: config, isLoading: configLoading } = useQuery({ queryKey: ['unifi-config'], queryFn: api.getUnifiConfig, enabled: needsConfig, refetchInterval: false, staleTime: 60_000 });

  // Only fetch UniFi sub-data when on those tabs AND config exists
  const isUnifiTab = tab === 'clients' || tab === 'networks' || tab === 'wifi';
  const { data: clients } = useQuery({ queryKey: ['unifi-clients'], queryFn: api.getUnifiClients, enabled: !!config && (tab === 'clients' || tab === 'unifi'), refetchInterval: false, staleTime: 60_000 });
  const { data: networks } = useQuery({ queryKey: ['unifi-networks'], queryFn: api.getUnifiNetworks, enabled: !!config && (tab === 'networks' || tab === 'unifi'), refetchInterval: false, staleTime: 60_000 });
  const { data: wifiBroadcasts } = useQuery({ queryKey: ['unifi-wifi'], queryFn: api.getUnifiWifiBroadcasts, enabled: !!config && (tab === 'wifi' || tab === 'unifi'), refetchInterval: false, staleTime: 60_000 });

  return (
    <div className={styles.page}>
      <div className={styles.header}>
        <h1 className={styles.title}>Settings</h1>
        {config && isUnifiTab && (
          <div className={styles.headerActions}>
            <StatusBadge status={config.connectionStatus} />
            <SyncButton />
          </div>
        )}
      </div>

      <div className={styles.tabs}>
        <button className={`${styles.tab} ${tab === 'traffic' ? styles.tabActive : ''}`} onClick={() => setTab('traffic')}>Traffic</button>
        <button className={`${styles.tab} ${tab === 'unifi' ? styles.tabActive : ''}`} onClick={() => setTab('unifi')}>UniFi Integration</button>
        <button className={`${styles.tab} ${tab === 'clients' ? styles.tabActive : ''}`} onClick={() => setTab('clients')} disabled={!config && !configLoading}>
          UniFi Clients{clients ? ` (${clients.length})` : ''}
        </button>
        <button className={`${styles.tab} ${tab === 'networks' ? styles.tabActive : ''}`} onClick={() => setTab('networks')} disabled={!config && !configLoading}>
          UniFi Networks{networks ? ` (${networks.length})` : ''}
        </button>
        <button className={`${styles.tab} ${tab === 'wifi' ? styles.tabActive : ''}`} onClick={() => setTab('wifi')} disabled={!config && !configLoading}>
          WiFi{wifiBroadcasts ? ` (${wifiBroadcasts.length})` : ''}
        </button>
      </div>

      {tab === 'traffic' && <TrafficSettingsTab />}
      {tab === 'unifi' && (configLoading ? <div className={styles.loading}>Loading...</div> : config ? <ConfigEditor config={config} /> : <ConfigSetup />)}
      {tab === 'clients' && (configLoading ? <div className={styles.loading}>Loading...</div> : <ClientsTab />)}
      {tab === 'networks' && (configLoading ? <div className={styles.loading}>Loading...</div> : <NetworksTab />)}
      {tab === 'wifi' && (configLoading ? <div className={styles.loading}>Loading...</div> : <WifiTab />)}
    </div>
  );
}

function SyncButton() {
  const queryClient = useQueryClient();
  const syncMut = useMutation({
    mutationFn: () => api.syncUnifi(),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['unifi-devices'] });
      queryClient.invalidateQueries({ queryKey: ['unifi-clients'] });
      queryClient.invalidateQueries({ queryKey: ['unifi-networks'] });
      queryClient.invalidateQueries({ queryKey: ['unifi-wifi'] });
      queryClient.invalidateQueries({ queryKey: ['unifi-config'] });
    },
  });

  return (
    <Button variant="secondary" onClick={() => syncMut.mutate()} disabled={syncMut.isPending}>
      <RefreshCw size={14} className={syncMut.isPending ? styles.spin : ''} />
      {syncMut.isPending ? 'Syncing...' : 'Sync Now'}
    </Button>
  );
}

function TrafficSettingsTab() {
  const queryClient = useQueryClient();
  const { data: settings } = useQuery({ queryKey: ['app-settings'], queryFn: api.getAppSettings });
  const updateMut = useMutation({
    mutationFn: api.updateAppSettings,
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['app-settings'] }),
  });

  return (
    <Card title="Traffic Classification">
      <div className={styles.settingsList}>
        <div className={styles.settingItem}>
          <div className={styles.settingInfo}>
            <div className={styles.settingHeader}>
              <Activity size={15} className={styles.settingIcon} />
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
          <label className={styles.switch}>
            <input
              type="checkbox"
              checked={settings?.dnsEnrichment ?? true}
              onChange={(e) => updateMut.mutate({ dnsEnrichment: e.target.checked })}
            />
            <span className={styles.slider} />
          </label>
        </div>
      </div>
    </Card>
  );
}

function ConfigSetup() {
  const queryClient = useQueryClient();
  const [form, setForm] = useState<UnifiConfigCreateDto>({ apiHost: '', apiKey: '' });
  const [sites, setSites] = useState<{ id: string; name: string }[]>([]);
  const [fetchingSites, setFetchingSites] = useState(false);

  const createMut = useMutation({
    mutationFn: (dto: UnifiConfigCreateDto) => api.createUnifiConfig(dto),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['unifi-config'] }),
  });

  async function handleFetchSites() {
    if (!form.apiHost || !form.apiKey) return;
    setFetchingSites(true);
    try {
      const result = await api.getUnifiSites(form.apiHost, form.apiKey);
      setSites(result);
      if (result.length === 1) setForm(f => ({ ...f, siteName: result[0].id }));
    } catch {
      setSites([]);
    } finally {
      setFetchingSites(false);
    }
  }

  return (
    <Card title="Connect UniFi Network Application">
      <div className={styles.form}>
        <Input label="API Host" placeholder="https://192.168.1.1:8443" value={form.apiHost} onChange={e => setForm({ ...form, apiHost: e.target.value })} />
        <Input label="API Key" type="password" placeholder="your-api-key" value={form.apiKey} onChange={e => setForm({ ...form, apiKey: e.target.value })} />
        <div className={styles.siteRow}>
          <div className={styles.siteSelect}>
            <Select label="Site" value={form.siteName ?? ''} onChange={e => setForm({ ...form, siteName: e.target.value })} disabled={sites.length === 0}>
              <option value="">Select a site...</option>
              {sites.map(s => <option key={s.id} value={s.id}>{s.name}</option>)}
            </Select>
          </div>
          <Button variant="secondary" onClick={handleFetchSites} disabled={!form.apiHost || !form.apiKey || fetchingSites}>
            {fetchingSites ? 'Loading...' : 'Fetch Sites'}
          </Button>
        </div>
        {createMut.isError && <div className={styles.error}>Failed to save configuration.</div>}
        <div className={styles.formActions}>
          <Button onClick={() => createMut.mutate(form)} disabled={!form.apiHost || !form.apiKey || createMut.isPending}>
            {createMut.isPending ? 'Saving...' : 'Save & Connect'}
          </Button>
        </div>
      </div>
    </Card>
  );
}

function ConfigEditor({ config }: { config: NonNullable<Awaited<ReturnType<typeof api.getUnifiConfig>>> }) {
  const queryClient = useQueryClient();
  const [form, setForm] = useState<UnifiConfigUpdateDto>({
    apiHost: config.apiHost,
    siteName: config.siteName ?? '',
  });
  const [sites, setSites] = useState<{ id: string; name: string }[]>([]);
  const [fetchingSites, setFetchingSites] = useState(false);

  const updateMut = useMutation({
    mutationFn: (dto: UnifiConfigUpdateDto) => api.updateUnifiConfig(dto),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['unifi-config'] }),
  });

  const deleteMut = useMutation({
    mutationFn: () => api.deleteUnifiConfig(),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['unifi-config'] });
      queryClient.invalidateQueries({ queryKey: ['unifi-devices'] });
      queryClient.invalidateQueries({ queryKey: ['unifi-clients'] });
      queryClient.invalidateQueries({ queryKey: ['unifi-networks'] });
    },
  });

  async function handleFetchSites() {
    setFetchingSites(true);
    try {
      const result = await api.getUnifiSites();
      setSites(result);
    } catch {
      setSites([]);
    } finally {
      setFetchingSites(false);
    }
  }

  return (
    <Card title="UniFi Connection Settings">
      <div className={styles.form}>
        <div className={styles.statusRow}>
          <span className={styles.statusLabel}>Status:</span>
          <StatusBadge status={config.connectionStatus} />
          {config.lastPolledAt && (
            <span className={styles.lastSync}>Last sync: {new Date(config.lastPolledAt).toLocaleString()}</span>
          )}
        </div>
        <Input label="API Host" value={form.apiHost ?? ''} onChange={e => setForm({ ...form, apiHost: e.target.value })} />
        <Input label="API Key" type="password" placeholder="(unchanged)" onChange={e => setForm({ ...form, apiKey: e.target.value || undefined })} />
        <div className={styles.siteRow}>
          <div className={styles.siteSelect}>
            <Select label="Site" value={form.siteName ?? ''} onChange={e => setForm({ ...form, siteName: e.target.value })}>
              <option value="">Select a site...</option>
              {config.siteName && sites.length === 0 && <option value={config.siteName}>{config.siteName}</option>}
              {sites.map(s => <option key={s.id} value={s.id}>{s.name}</option>)}
            </Select>
          </div>
          <Button variant="secondary" onClick={handleFetchSites} disabled={fetchingSites}>
            {fetchingSites ? 'Loading...' : 'Fetch Sites'}
          </Button>
        </div>
        <div className={styles.formActions}>
          <Button variant="danger" onClick={() => deleteMut.mutate()} disabled={deleteMut.isPending}>
            <Trash2 size={14} /> Remove
          </Button>
          <Button onClick={() => updateMut.mutate(form)} disabled={updateMut.isPending}>
            {updateMut.isPending ? 'Saving...' : 'Save Changes'}
          </Button>
        </div>
      </div>
    </Card>
  );
}

function ClientsTab() {
  const { data: clients, isLoading } = useQuery({ queryKey: ['unifi-clients'], queryFn: api.getUnifiClients });
  const { widths: colWidths, startResize, activeCol } = useResizableColumns('unifi-clients-cols', [200, 130, 140, 100, 180]);

  if (isLoading) return <div className={styles.loading}>Loading...</div>;
  if (!clients || clients.length === 0) {
    return <Card><EmptyState icon={<Wifi size={24} />} title="No UniFi clients" description="Run a sync to fetch clients from the UniFi controller." /></Card>;
  }

  function ColHeader({ label, colIndex }: { label: string; colIndex: number }) {
    return (
      <th>
        {label}
        <span className={`col-resizer${activeCol === colIndex ? ' col-resizer-active' : ''}`} onMouseDown={e => startResize(colIndex, e)} />
      </th>
    );
  }

  return (
    <Card title="Connected Clients">
      <div className={styles.tableWrap}>
        <table className={styles.table} style={{ width: colWidths.reduce((a, b) => a + b, 0), minWidth: '100%' }}>
          <colgroup>
            {colWidths.map((w, i) => <col key={i} style={{ width: w }} />)}
          </colgroup>
          <thead>
            <tr>
              <ColHeader label="Name" colIndex={0} />
              <ColHeader label="IP" colIndex={1} />
              <ColHeader label="MAC" colIndex={2} />
              <ColHeader label="Type" colIndex={3} />
              <ColHeader label="Connected At" colIndex={4} />
            </tr>
          </thead>
          <tbody>
            {clients.map(c => (
              <tr key={c.id}>
                <td className={styles.name}>{c.name ?? '—'}</td>
                <td className="mono">{c.ipAddress ?? '—'}</td>
                <td className="mono">{c.macAddress ?? '—'}</td>
                <td>{c.type ?? '—'}</td>
                <td>{c.connectedAt ? new Date(c.connectedAt).toLocaleString() : '—'}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </Card>
  );
}

function NetworksTab() {
  const { data: networks, isLoading } = useQuery({ queryKey: ['unifi-networks'], queryFn: api.getUnifiNetworks });
  const { widths: colWidths, startResize, activeCol } = useResizableColumns('unifi-networks-cols', [200, 120, 160, 100, 100]);

  if (isLoading) return <div className={styles.loading}>Loading...</div>;
  if (!networks || networks.length === 0) {
    return <Card><EmptyState icon={<Wifi size={24} />} title="No UniFi networks" description="Run a sync to fetch networks from the UniFi controller." /></Card>;
  }

  function ColHeader({ label, colIndex }: { label: string; colIndex: number }) {
    return (
      <th>
        {label}
        <span className={`col-resizer${activeCol === colIndex ? ' col-resizer-active' : ''}`} onMouseDown={e => startResize(colIndex, e)} />
      </th>
    );
  }

  return (
    <Card title="Networks">
      <div className={styles.tableWrap}>
        <table className={styles.table} style={{ width: colWidths.reduce((a, b) => a + b, 0), minWidth: '100%' }}>
          <colgroup>
            {colWidths.map((w, i) => <col key={i} style={{ width: w }} />)}
          </colgroup>
          <thead>
            <tr>
              <ColHeader label="Name" colIndex={0} />
              <ColHeader label="VLAN" colIndex={1} />
              <ColHeader label="Management" colIndex={2} />
              <ColHeader label="Enabled" colIndex={3} />
              <ColHeader label="Default" colIndex={4} />
            </tr>
          </thead>
          <tbody>
            {networks.map(n => (
              <tr key={n.id}>
                <td className={styles.name}>{n.name}</td>
                <td>{n.vlanId ?? '—'}</td>
                <td>{n.management ?? '—'}</td>
                <td>{n.enabled ? 'Yes' : 'No'}</td>
                <td>{n.isDefault ? 'Yes' : '—'}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </Card>
  );
}

function formatFrequencies(freqs: string | null): string {
  if (!freqs) return '—';
  return freqs.split(',').map(f => `${f} GHz`).join(', ');
}

function formatSecurity(type: string | null): string {
  if (!type) return '—';
  const map: Record<string, string> = {
    OPEN: 'Open',
    WPA2: 'WPA2',
    WPA3: 'WPA3',
    WPA2_WPA3: 'WPA2/WPA3',
    WPA_WPA2: 'WPA/WPA2',
  };
  return map[type] ?? type;
}

function WifiTab() {
  const { data: broadcasts, isLoading } = useQuery({ queryKey: ['unifi-wifi'], queryFn: api.getUnifiWifiBroadcasts });
  const { widths: colWidths, startResize, activeCol } = useResizableColumns('unifi-wifi-cols', [180, 110, 130, 150, 90, 90, 100]);

  if (isLoading) return <div className={styles.loading}>Loading...</div>;
  if (!broadcasts || broadcasts.length === 0) {
    return <Card><EmptyState icon={<Wifi size={24} />} title="No WiFi broadcasts" description="Run a sync to fetch WiFi broadcast information from the UniFi controller." /></Card>;
  }

  function ColHeader({ label, colIndex }: { label: string; colIndex: number }) {
    return (
      <th>
        {label}
        <span className={`col-resizer${activeCol === colIndex ? ' col-resizer-active' : ''}`} onMouseDown={e => startResize(colIndex, e)} />
      </th>
    );
  }

  return (
    <Card title="WiFi Broadcasts">
      <div className={styles.tableWrap}>
        <table className={styles.table} style={{ width: colWidths.reduce((a, b) => a + b, 0), minWidth: '100%' }}>
          <colgroup>
            {colWidths.map((w, i) => <col key={i} style={{ width: w }} />)}
          </colgroup>
          <thead>
            <tr>
              <ColHeader label="SSID" colIndex={0} />
              <ColHeader label="Type" colIndex={1} />
              <ColHeader label="Security" colIndex={2} />
              <ColHeader label="Bands" colIndex={3} />
              <ColHeader label="Enabled" colIndex={4} />
              <ColHeader label="Hidden" colIndex={5} />
              <ColHeader label="Isolation" colIndex={6} />
            </tr>
          </thead>
          <tbody>
            {broadcasts.map(b => (
              <tr key={b.id}>
                <td className={styles.name}>{b.name}</td>
                <td>{b.wifiType ?? '—'}</td>
                <td>{formatSecurity(b.securityType)}</td>
                <td>{formatFrequencies(b.broadcastingFrequencies)}</td>
                <td>{b.enabled ? <span className={styles.enabled}>Yes</span> : <span className={styles.disabled}>No</span>}</td>
                <td>{b.hideName ? 'Yes' : '—'}</td>
                <td>{b.clientIsolationEnabled ? 'Yes' : '—'}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </Card>
  );
}
