import { useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { api, type UnifiConfigCreateDto, type UnifiConfigUpdateDto } from '../api';
import { Card, Button, Input, Select, StatusBadge, EmptyState } from '../components/ui';
import { RefreshCw, Trash2, Wifi } from 'lucide-react';
import styles from './UnifiPage.module.css';

export function UnifiPage() {
  const queryClient = useQueryClient();
  const { data: config, isLoading } = useQuery({ queryKey: ['unifi-config'], queryFn: api.getUnifiConfig, refetchInterval: false });
  const { data: clients } = useQuery({ queryKey: ['unifi-clients'], queryFn: api.getUnifiClients, enabled: !!config });
  const { data: networks } = useQuery({ queryKey: ['unifi-networks'], queryFn: api.getUnifiNetworks, enabled: !!config });

  const [tab, setTab] = useState<'settings' | 'clients' | 'networks'>('settings');

  if (isLoading) return <div className={styles.loading}>Loading...</div>;

  return (
    <div className={styles.page}>
      <div className={styles.header}>
        <h1 className={styles.title}>Settings</h1>
        {config && (
          <div className={styles.headerActions}>
            <StatusBadge status={config.connectionStatus} />
            <SyncButton />
          </div>
        )}
      </div>

      <div className={styles.tabs}>
        <button className={`${styles.tab} ${tab === 'settings' ? styles.tabActive : ''}`} onClick={() => setTab('settings')}>UniFi Integration</button>
        <button className={`${styles.tab} ${tab === 'clients' ? styles.tabActive : ''}`} onClick={() => setTab('clients')} disabled={!config}>
          UniFi Clients{clients ? ` (${clients.length})` : ''}
        </button>
        <button className={`${styles.tab} ${tab === 'networks' ? styles.tabActive : ''}`} onClick={() => setTab('networks')} disabled={!config}>
          UniFi Networks{networks ? ` (${networks.length})` : ''}
        </button>
      </div>

      {tab === 'settings' && (config ? <ConfigEditor config={config} /> : <ConfigSetup />)}
      {tab === 'clients' && <ClientsTab />}
      {tab === 'networks' && <NetworksTab />}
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

function ConfigSetup() {
  const queryClient = useQueryClient();
  const [form, setForm] = useState<UnifiConfigCreateDto>({ apiHost: '', apiKey: '' });
  const [sites, setSites] = useState<{ name: string; description: string }[]>([]);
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

  if (isLoading) return <div className={styles.loading}>Loading...</div>;
  if (!clients || clients.length === 0) {
    return <Card><EmptyState icon={<Wifi size={24} />} title="No UniFi clients" description="Run a sync to fetch clients from the UniFi controller." /></Card>;
  }

  return (
    <Card title="Connected Clients">
      <div className={styles.tableWrap}>
        <table className={styles.table}>
          <thead>
            <tr>
              <th>Name</th>
              <th>IP</th>
              <th>MAC</th>
              <th>Type</th>
              <th>Connected At</th>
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

  if (isLoading) return <div className={styles.loading}>Loading...</div>;
  if (!networks || networks.length === 0) {
    return <Card><EmptyState icon={<Wifi size={24} />} title="No UniFi networks" description="Run a sync to fetch networks from the UniFi controller." /></Card>;
  }

  return (
    <Card title="Networks">
      <div className={styles.tableWrap}>
        <table className={styles.table}>
          <thead>
            <tr>
              <th>Name</th>
              <th>VLAN</th>
              <th>Management</th>
              <th>Enabled</th>
              <th>Default</th>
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
