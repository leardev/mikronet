import { useState, useMemo, useRef, useEffect } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { api, type UnifiConfigCreateDto, type UnifiConfigUpdateDto, type DataPurgeResultDto, type DeviceCreateDto, type DeviceDto, type OidcConfigUpdateDto, type CloudflareConfigUpsertDto } from '../api';

import { Card, Button, Input, Select, StatusBadge, EmptyState, SkeletonTable, SkeletonChart, Modal, SourceBadge, formatDeviceType, DeviceTypeIcon, NumberStepper, Tabs, IconButton, Toggle, type TabItem } from '../components/ui';
import { MdiIcon } from '../components/MdiIcon';
import { PageHeader } from '../components/PageHeader';
import { mdiRefresh, mdiDelete, mdiWifi, mdiPulse, mdiDatabase, mdiAlertOutline, mdiRotateLeft, mdiAccountMultiple, mdiServer, mdiPlus, mdiPencil, mdiRouterWireless, mdiLan, mdiServerNetwork, mdiLanConnect, mdiCloudSearch, mdiChevronUp, mdiChevronDown, mdiPuzzleOutline, mdiCog } from '@mdi/js';
import { formatUptime, formatPercent, compareSortValues } from '../utils';
import { DeviceTypes, type DeviceType, defaultPortForType } from '../deviceTypes';
import { useResizableColumns } from '../hooks/useResizableColumns';
import { useUrlState } from '../hooks/useUrlState';
import { useAuth } from '../hooks/useAuth';
import { useModules, MODULES } from '../hooks/useModules';
import { useInstanceName, DEFAULT_INSTANCE_NAME } from '../hooks/useBranding';
import { useToast } from '../hooks/useToast';
import { SortableHeader, ColHeader } from '../components/SortableHeader';
import { AlertsTab } from '../components/AlertsTab';
import { AuditLogTab } from '../components/AuditLogTab';
import { Link, useSearchParams } from 'react-router';
import { Notice } from '../components/ui';
import { ConnectionCell } from './DevicesPage';
import { RouterOsDeviceModal } from '../components/device/RouterOsDeviceModal';
import { CertChangedModal } from '../components/device/CertChangedModal';
import { CONNECTION_META, connectionState, isRouterOs } from '../components/device/deviceInsights';
import { useIsMobile } from '../hooks/useIsMobile';
import { MobileList, MobileListRow, Facts } from '../components/MobileList';
import styles from './SettingsPage.module.css';

type SettingsTab = 'general' | 'devices' | 'modules' | 'traffic' | 'retention' | 'auth' | 'alerts' | 'audit';

const SETTINGS_TABS: TabItem<SettingsTab>[] = [
  { id: 'general', label: 'General' },
  { id: 'devices', label: 'Devices' },
  { id: 'modules', label: 'Modules' },
  { id: 'traffic', label: 'Traffic' },
  { id: 'retention', label: 'Data Retention' },
  { id: 'auth', label: 'Authentication' },
  { id: 'alerts', label: 'Alerts' },
  { id: 'audit', label: 'Audit Log' },
];

export function SettingsPage() {
  const [tab, setTab] = useUrlState<SettingsTab>('tab', 'devices');

  return (
    <div className={styles.page}>
      <PageHeader title="Settings" icon={mdiCog} subtitle="Devices, integrations and system configuration" />

      <Tabs items={SETTINGS_TABS} value={tab} onChange={setTab} />

      {tab === 'general' && <GeneralTab />}
      {tab === 'devices' && <DevicesTab />}
      {tab === 'modules' && <ModulesTab />}
      {tab === 'traffic' && <TrafficSettingsTab />}
      {tab === 'retention' && <DataRetentionTab />}
      {tab === 'auth' && <AuthenticationTab />}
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
    onError: (e) => toast.error(String(e)),
  });

  return (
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
      <MdiIcon path={mdiRefresh} size={14} className={syncMut.isPending ? styles.spin : ''} />
      {syncMut.isPending ? 'Syncing...' : 'Sync Now'}
    </Button>
  );
}

/* ────────────────────── Devices Tab ────────────────────── */

type DevSortKey = 'status' | 'name' | 'source' | 'type' | 'host' | 'connection' | 'mac' | 'model' | 'firmware' | 'cpu' | 'uptime';
type SortDir = 'asc' | 'desc';

function getDevSortValue(d: DeviceDto, key: DevSortKey): string | number {
  switch (key) {
    case 'status': return d.status;
    case 'name': return d.name.toLowerCase();
    case 'source': return d.source;
    case 'type': return d.deviceType;
    case 'host': return d.host;
    case 'connection': return CONNECTION_META[connectionState(d)].sort;
    case 'mac': return d.macAddress ?? '';
    case 'model': return (d.model ?? '').toLowerCase();
    case 'firmware': return d.firmwareVersion ?? '';
    case 'cpu': return d.cpuUsage ?? -1;
    case 'uptime': return d.uptimeSeconds ?? -1;
    default: return 0;
  }
}

function DevicesTab() {
  const queryClient = useQueryClient();
  const isMobile = useIsMobile();
  const { data: devices, isLoading } = useQuery({ queryKey: ['devices'], queryFn: api.getDevices, refetchInterval: 5_000 });
  const [addMode, setAddMode] = useState<null | 'tplink' | 'switchos' | 'unifi'>(null);
  const [addMenuOpen, setAddMenuOpen] = useState(false);
  const addMenuRef = useRef<HTMLDivElement>(null);
  const [form, setForm] = useState<DeviceCreateDto>({ name: '', host: '', port: defaultPortForType(DeviceTypes.RouterOsRouter), username: 'admin', password: '', deviceType: DeviceTypes.RouterOsRouter, pollingIntervalSeconds: 5 });
  // Probe key for add-form pickers — incremented to trigger a fresh fetch when user clicks "Fetch Lists"
  const [probeKey, setProbeKey] = useState(0);

  // UniFi controller config
  const { data: unifiConfig } = useQuery({ queryKey: ['unifi-config'], queryFn: api.getUnifiConfig, staleTime: 60_000 });
  const [unifiSubTab, setUnifiSubTab] = useUrlState<'clients' | 'networks' | 'wifi'>('unifi', 'clients');
  const [editUnifi, setEditUnifi] = useState(false);
  const { data: unifiClients } = useQuery({ queryKey: ['unifi-clients'], queryFn: api.getUnifiClients, enabled: !!unifiConfig, staleTime: 60_000 });
  const { data: unifiNetworks } = useQuery({ queryKey: ['unifi-networks'], queryFn: api.getUnifiNetworks, enabled: !!unifiConfig, staleTime: 60_000 });
  const { data: unifiWifiBroadcasts } = useQuery({ queryKey: ['unifi-wifi'], queryFn: api.getUnifiWifiBroadcasts, enabled: !!unifiConfig, staleTime: 60_000 });

  // Close dropdown on outside click
  useEffect(() => {
    if (!addMenuOpen) return;
    function handleClick(e: MouseEvent) {
      if (addMenuRef.current && !addMenuRef.current.contains(e.target as Node)) setAddMenuOpen(false);
    }
    document.addEventListener('mousedown', handleClick);
    return () => document.removeEventListener('mousedown', handleClick);
  }, [addMenuOpen]);

  function openAddRouterOs() {
    setAddMenuOpen(false);
    setProbeKey(0);
    setRosModal({ device: null, preferTls: true });
  }

  function openAddTpLink() {
    setAddMenuOpen(false);
    setForm({ name: '', host: '', port: defaultPortForType(DeviceTypes.TpLinkSwitch), username: 'admin', password: '', deviceType: DeviceTypes.TpLinkSwitch, pollingIntervalSeconds: 5 });
    setProbeKey(0);
    setAddMode('tplink');
  }

  function openAddSwOs() {
    setAddMenuOpen(false);
    setForm({ name: '', host: '', port: defaultPortForType(DeviceTypes.SwitchOsSwitch), username: 'admin', password: '', deviceType: DeviceTypes.SwitchOsSwitch, pollingIntervalSeconds: 5 });
    setProbeKey(0);
    setAddMode('switchos');
  }

  function openAddUnifi() {
    setAddMenuOpen(false);
    setAddMode('unifi');
  }

  // RouterOS add/edit (one modal for both); `device: null` = add
  const [rosModal, setRosModal] = useState<{ device: DeviceDto | null; preferTls: boolean } | null>(null);
  const [certDevice, setCertDevice] = useState<DeviceDto | null>(null);
  const [searchParams, setSearchParams] = useSearchParams();
  const editParam = searchParams.get('edit');
  // /settings?edit=<id>(&tls=1): open that device's form once the list has loaded
  useEffect(() => {
    if (!editParam || !devices) return;
    const d = devices.find(x => x.id === editParam);
    if (d) {
      if (isRouterOs(d.deviceType)) setRosModal({ device: d, preferTls: searchParams.get('tls') === '1' });
      else openEdit(d);
    }
    setSearchParams(prev => { const n = new URLSearchParams(prev); n.delete('edit'); n.delete('tls'); return n; }, { replace: true });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [editParam, devices]);
  const certChanged = (devices ?? []).filter(d => connectionState(d) === 'cert_changed');
  const plaintextCount = (devices ?? []).filter(d => connectionState(d) === 'plaintext').length;
  const [plainDismissed, setPlainDismissed] = useState<number>(() => {
    try { return Number(localStorage.getItem('plaintextHintDismissed') ?? '0'); } catch { return 0; }
  });

  const [editDevice, setEditDevice] = useState<DeviceDto | null>(null);
  const [editForm, setEditForm] = useState({ name: '', host: '', port: defaultPortForType(DeviceTypes.RouterOsRouter), deviceType: DeviceTypes.RouterOsRouter as DeviceType, username: '', password: '', pollingIntervalSeconds: 5, lanInterfaceList: '', wanInterfaceList: '' });
  // Track original interface lists to detect changes and offer client reset
  const [origLan, setOrigLan] = useState('');
  const [origWan, setOrigWan] = useState('');
  const [showResetPrompt, setShowResetPrompt] = useState(false);
  const [pendingResetId, setPendingResetId] = useState<string | null>(null);

  const [sortKey, setSortKey] = useState<DevSortKey>('name');
  const [sortDir, setSortDir] = useState<SortDir>('asc');

  function openEdit(d: DeviceDto) {
    if (isRouterOs(d.deviceType)) {
      setRosModal({ device: d, preferTls: false });
      return;
    }
    setEditDevice(d);
    const lan = d.lanInterfaceList ?? '';
    const wan = d.wanInterfaceList ?? '';
    setEditForm({ name: d.name, host: d.host, port: d.port, deviceType: d.deviceType as DeviceType, username: d.username, password: '', pollingIntervalSeconds: d.pollingIntervalSeconds ?? 5, lanInterfaceList: lan, wanInterfaceList: wan });
    setOrigLan(lan);
    setOrigWan(wan);
  }

  const sorted = useMemo(() => {
    if (!devices) return [];
    return [...devices].sort((a, b) => {
      const av = getDevSortValue(a, sortKey);
      const bv = getDevSortValue(b, sortKey);
      return compareSortValues(av, bv, sortDir);
    });
  }, [devices, sortKey, sortDir]);

  function toggleSort(key: DevSortKey) {
    if (sortKey === key) setSortDir(d => d === 'asc' ? 'desc' : 'asc');
    else { setSortKey(key); setSortDir('asc'); }
  }

  const { widths: colWidths, startResize, activeCol } = useResizableColumns('devices-cols-v2', [80, 130, 90, 130, 150, 130, 130, 130, 110, 70, 100, 40]);

  const createMut = useMutation({
    mutationFn: (dto: DeviceCreateDto) => api.createDevice(dto),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['devices'] });
      setAddMode(null);
      setProbeKey(0);
    },
  });

  const updateMut = useMutation({
    mutationFn: ({ id, dto }: { id: string; dto: typeof editForm }) => api.updateDevice(id, {
      name: dto.name, host: dto.host, port: dto.port, deviceType: dto.deviceType,
      username: dto.username, ...(dto.password && { password: dto.password }),
      pollingIntervalSeconds: dto.pollingIntervalSeconds,
      lanInterfaceList: dto.lanInterfaceList || null,
      wanInterfaceList: dto.wanInterfaceList || null,
    }),
    onSuccess: (_data, { id, dto }) => {
      queryClient.invalidateQueries({ queryKey: ['devices'] });
      setEditDevice(null);
      // If interface lists changed, ask whether to reset client data
      const listsChanged = dto.lanInterfaceList !== origLan || dto.wanInterfaceList !== origWan;
      if (listsChanged) {
        setPendingResetId(id);
        setShowResetPrompt(true);
      }
    },
  });

  const resetClientsMut = useMutation({
    mutationFn: (id: string) => api.resetDeviceClients(id),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['clients'] });
      setShowResetPrompt(false);
      setPendingResetId(null);
    },
  });

  const deleteMut = useMutation({
    mutationFn: (id: string) => api.deleteDevice(id),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['devices'] }),
  });

  const deleteUnifiMut = useMutation({
    mutationFn: () => api.deleteUnifiConfig(),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['unifi-config'] });
      queryClient.invalidateQueries({ queryKey: ['devices'] });
      queryClient.invalidateQueries({ queryKey: ['unifi-clients'] });
      queryClient.invalidateQueries({ queryKey: ['unifi-networks'] });
      queryClient.invalidateQueries({ queryKey: ['unifi-wifi'] });
    },
  });

  function handleSubmit() {
    if (!form.name || !form.host) return;
    createMut.mutate(form);
  }

  return (
    <>
      <div className={styles.devicesHeader}>
        <div className={styles.addDeviceWrap} ref={addMenuRef}>
          <Button onClick={() => setAddMenuOpen(o => !o)}><MdiIcon path={mdiPlus} size={14} /> Add Device</Button>
          {addMenuOpen && (
            <div className={styles.addDeviceMenu}>
              <button className={styles.addDeviceItem} onClick={openAddRouterOs}>
                <MdiIcon path={mdiRouterWireless} size={16} /> RouterOS
              </button>
              <button className={styles.addDeviceItem} onClick={openAddTpLink}>
                <MdiIcon path={mdiLan} size={16} /> TP-Link Switch
              </button>
              <button className={styles.addDeviceItem} onClick={openAddSwOs}>
                <MdiIcon path={mdiServerNetwork} size={16} /> SwitchOS
              </button>
              <button className={styles.addDeviceItem} onClick={openAddUnifi} disabled={!!unifiConfig}>
                <MdiIcon path={mdiLanConnect} size={16} /> UniFi Controller
              </button>
            </div>
          )}
        </div>
      </div>

      {certChanged.length > 0 ? (
        <Notice
          tone="error"
          title={certChanged.length === 1 ? `Certificate changed on ${certChanged[0].name}` : `Certificate changed on ${certChanged.length} devices`}
          actions={certChanged.length === 1 ? <Button size="small" onClick={() => setCertDevice(certChanged[0])}>Review</Button> : undefined}
        >
          Polling is stopped until you review the new certificate.
        </Notice>
      ) : plaintextCount > 0 && plaintextCount > plainDismissed && (
        <Notice
          tone="warning"
          title={`${plaintextCount} RouterOS device${plaintextCount === 1 ? '' : 's'} use${plaintextCount === 1 ? 's' : ''} the unencrypted API`}
          actions={<Button variant="secondary" size="small" onClick={() => {
            setPlainDismissed(plaintextCount);
            try { localStorage.setItem('plaintextHintDismissed', String(plaintextCount)); } catch { /* ignore */ }
          }}>Dismiss</Button>}
        >
          Passwords and data are sent in plain text. Switch them to API-SSL in their settings.
        </Notice>
      )}

      <Card>
        {isLoading ? (
          <SkeletonTable cols={12} rows={4} />
        ) : !devices || devices.length === 0 ? (
          <EmptyState icon={<MdiIcon path={mdiServer} size={24} />} title="No devices" description="Add a Mikrotik device or connect a UniFi controller." />
        ) : isMobile ? (
          <MobileList label="Devices">
            {unifiConfig && (
              <MobileListRow
                onClick={() => setEditUnifi(true)}
                leading={<MdiIcon path={mdiLanConnect} size={20} />}
                title="UniFi Controller"
                subtitle={<Facts items={[unifiConfig.apiHost]} />}
                value={<StatusBadge status={unifiConfig.connectionStatus === 'Connected' ? 'Online' : unifiConfig.connectionStatus === 'Error' ? 'Offline' : unifiConfig.connectionStatus} />}
                actions={<IconButton icon={mdiDelete} label="Delete UniFi Controller" danger onClick={() => deleteUnifiMut.mutate()} />}
              />
            )}
            {sorted.map((d) => (
              <MobileListRow
                key={d.id}
                // A changed certificate blocks polling, so reviewing it comes before editing
                onClick={connectionState(d) === 'cert_changed' ? () => setCertDevice(d) : d.source !== 'UniFi' ? () => openEdit(d) : undefined}
                leading={<DeviceTypeIcon deviceType={d.deviceType} size={20} />}
                title={d.name}
                subtitle={<Facts items={[d.host ? `${d.host}${d.port ? `:${d.port}` : ''}` : null, formatDeviceType(d.deviceType), d.firmwareVersion]} />}
                value={<StatusBadge status={d.status} />}
                subValue={<ConnectionCell device={d} />}
                actions={d.source !== 'UniFi' ? <IconButton icon={mdiDelete} label={`Delete ${d.name}`} danger onClick={() => deleteMut.mutate(d.id)} /> : undefined}
              />
            ))}
          </MobileList>
        ) : (
          <>
            <div className={styles.tableWrap}>
              <table className={`${styles.table} ${styles.devicesTable}`} style={{ width: colWidths.reduce((a, b) => a + b, 0), minWidth: '100%' }}>
                <colgroup>
                  {colWidths.map((w, i) => <col key={i} style={{ width: w }} />)}
                </colgroup>
                <thead>
                  <tr>
                    <SortableHeader label="Status" sortId="status" colIndex={0} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                    <SortableHeader label="Name" sortId="name" colIndex={1} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                    <SortableHeader label="Source" sortId="source" colIndex={2} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                    <SortableHeader label="Type" sortId="type" colIndex={3} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                    <SortableHeader label="IP Address" sortId="host" colIndex={4} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                    <SortableHeader label="Connection" sortId="connection" colIndex={5} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                    <SortableHeader label="MAC Address" sortId="mac" colIndex={6} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                    <SortableHeader label="Model" sortId="model" colIndex={7} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                    <SortableHeader label="Firmware" sortId="firmware" colIndex={8} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                    <SortableHeader label="CPU" sortId="cpu" align="right" colIndex={9} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                    <SortableHeader label="Uptime" sortId="uptime" colIndex={10} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                    <th></th>
                  </tr>
                </thead>
                <tbody>
                  {/* UniFi Controller row */}
                  {unifiConfig && (
                    <>
                      <tr>
                        <td><StatusBadge status={unifiConfig.connectionStatus === 'Connected' ? 'Online' : unifiConfig.connectionStatus === 'Error' ? 'Offline' : unifiConfig.connectionStatus} /></td>
                        <td className={styles.name} title="UniFi Controller">
                          <MdiIcon path={mdiLanConnect} size={14} className={styles.deviceIcon} />
                          UniFi Controller
                        </td>
                        <td><SourceBadge source="UniFi" /></td>
                        <td title="UniFi Controller">Controller</td>
                        <td className="mono" title={unifiConfig.apiHost}>{unifiConfig.apiHost}</td>
                        <td>—</td>
                        <td>—</td>
                        <td>—</td>
                        <td>—</td>
                        <td className={styles.thRight}>—</td>
                        <td>—</td>
                        <td>
                          <div className={styles.rowActions}>
                            <IconButton icon={mdiPencil} label="Edit" onClick={() => setEditUnifi(true)} />
                            <IconButton icon={mdiDelete} label="Delete" danger onClick={() => deleteUnifiMut.mutate()} />
                          </div>
                        </td>
                      </tr>
                    </>
                  )}
                  {sorted.map((d) => (
                    <tr key={d.id}>
                      <td><StatusBadge status={d.status} /></td>
                      <td className={styles.name} title={d.name}>
                        <DeviceTypeIcon deviceType={d.deviceType} size={14} className={styles.deviceIcon} />
                        {d.source === 'UniFi' ? d.name : <Link to={`/devices/${d.id}`} className={styles.nameLink}>{d.name}</Link>}
                      </td>
                      <td><SourceBadge source={d.source} /></td>
                      <td title={formatDeviceType(d.deviceType)}>{formatDeviceType(d.deviceType)}</td>
                      <td className="mono" title={d.host ? `${d.host}${d.port ? `:${d.port}` : ''}` : ''}>{d.host ? `${d.host}${d.port ? `:${d.port}` : ''}` : '—'}</td>
                      <td>
                        {connectionState(d) === 'cert_changed'
                          ? <button type="button" className={styles.connButton} onClick={() => setCertDevice(d)} aria-label={`Cert changed: review certificate for ${d.name}`}><ConnectionCell device={d} iconOnly={false} /></button>
                          : <><span className={styles.hideOnPhone}><ConnectionCell device={d} /></span><span className={styles.phoneOnly}><ConnectionCell device={d} iconOnly /></span></>}
                      </td>
                      <td className="mono" title={d.macAddress ?? ''}>{d.macAddress ?? '—'}</td>
                      <td title={d.model ?? ''}>{d.model ?? '—'}</td>
                      <td title={d.firmwareVersion ?? ''}>{d.firmwareVersion ?? '—'}</td>
                      <td className={styles.thRight}>{formatPercent(d.cpuUsage)}</td>
                      <td>{formatUptime(d.uptimeSeconds)}</td>
                      <td>
                        {d.source !== 'UniFi' && (
                          <div className={styles.rowActions}>
                            <IconButton icon={mdiPencil} label="Edit" onClick={() => openEdit(d)} />
                            <IconButton icon={mdiDelete} label="Delete" danger onClick={() => deleteMut.mutate(d.id)} />
                          </div>
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </>
        )}
      </Card>

      {unifiConfig && (
        <Card>
          <div className={styles.unifiSiteCard}>
            <div className={styles.unifiCardTitle}>
              <MdiIcon path={mdiLanConnect} size={16} />
              <span>UniFi Controller</span>
              <span className={styles.unifiCardHost}>{unifiConfig.apiHost}</span>
            </div>
            <div className={styles.unifiSiteHeader}>
              <Tabs
                size="small"
                value={unifiSubTab}
                onChange={setUnifiSubTab}
                items={[
                  { id: 'clients', label: 'Clients', count: unifiClients?.length },
                  { id: 'networks', label: 'Networks', count: unifiNetworks?.length },
                  { id: 'wifi', label: 'WiFi', count: unifiWifiBroadcasts?.length },
                ]}
                trailing={<SyncButton />}
              />
            </div>
            {unifiSubTab === 'clients' && <UnifiClientsSubTable />}
            {unifiSubTab === 'networks' && <UnifiNetworksSubTable />}
            {unifiSubTab === 'wifi' && <UnifiWifiSubTable />}
          </div>
        </Card>
      )}

      {/* RouterOS Add / Edit Modal */}
      <RouterOsDeviceModal
        open={rosModal !== null}
        device={rosModal?.device ?? null}
        preferTls={rosModal?.preferTls}
        onClose={() => { setRosModal(null); setProbeKey(0); }}
        onSaved={(saved, listsChanged) => {
          queryClient.invalidateQueries({ queryKey: ['devices'] });
          queryClient.invalidateQueries({ queryKey: ['device'] });
          setRosModal(null);
          setProbeKey(0);
          if (listsChanged) {
            setPendingResetId(saved.id);
            setShowResetPrompt(true);
          }
        }}
        renderInterfaceLists={(f, setF) => {
          const editing = rosModal?.device ?? null;
          if (editing) {
            return <>
              <InterfaceListPicker
                queryKey={['device-interface-lists', editing.id]}
                queryFn={() => api.getDeviceInterfaceLists(editing.id)}
                label="LAN Interface List"
                placeholder="auto-detect"
                hint="Lists to treat as LAN. Leave empty for auto-detect."
                value={f.lanInterfaceList}
                onChange={(v) => setF({ lanInterfaceList: v })}
              />
              <InterfaceListPicker
                queryKey={['device-interface-lists', editing.id]}
                queryFn={() => api.getDeviceInterfaceLists(editing.id)}
                label="WAN Interface List"
                placeholder="auto-detect"
                hint="Lists to treat as WAN. Leave empty for auto-detect."
                value={f.wanInterfaceList}
                onChange={(v) => setF({ wanInterfaceList: v })}
              />
            </>;
          }
          const probeOk = !!(f.host && f.port && f.username && f.password);
          const probe = () => api.probeInterfaceLists({ host: f.host, port: f.port, username: f.username, password: f.password, useTls: f.useTls, tlsVerifyMode: f.tlsVerifyMode, tlsCaCertificate: f.tlsVerifyMode === 'Ca' ? f.tlsCaCertificate : null });
          return <>
            <div className={styles.probeRow}>
              <Button variant="secondary" disabled={!probeOk} onClick={() => setProbeKey(k => k + 1)}>Fetch Interface Lists</Button>
              {!probeOk && <span className={styles.ifaceHint}>Fill Host, Port, Username and Password first</span>}
            </div>
            {probeKey > 0 && <>
              <InterfaceListPicker queryKey={['probe-iface', f.host, f.port, f.username, f.useTls, probeKey]} queryFn={probe} label="LAN Interface List" placeholder="auto-detect" hint="Lists to treat as LAN. Leave empty for auto-detect." value={f.lanInterfaceList} onChange={(v) => setF({ lanInterfaceList: v })} />
              <InterfaceListPicker queryKey={['probe-iface', f.host, f.port, f.username, f.useTls, probeKey]} queryFn={probe} label="WAN Interface List" placeholder="auto-detect" hint="Lists to treat as WAN. Leave empty for auto-detect." value={f.wanInterfaceList} onChange={(v) => setF({ wanInterfaceList: v })} />
            </>}
          </>;
        }}
      />
      {certDevice && <CertChangedModal device={certDevice} open onClose={() => setCertDevice(null)} />}

      {/* TP-Link Add Modal */}
      <Modal
        open={addMode === 'tplink'}
        onClose={() => setAddMode(null)}
        title="Add TP-Link Switch"
        footer={
          <>
            <Button variant="secondary" onClick={() => setAddMode(null)}>Cancel</Button>
            <Button onClick={handleSubmit} disabled={createMut.isPending}>
              {createMut.isPending ? 'Adding...' : 'Add Device'}
            </Button>
          </>
        }
      >
        <div className={styles.form}>
          <Input label="Name" placeholder="Office Switch" value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} />
          <Input label="Host / IP" placeholder="192.168.0.1" value={form.host} onChange={(e) => setForm({ ...form, host: e.target.value })} />
          <Input label="Web Port" type="number" value={form.port} onChange={(e) => setForm({ ...form, port: Number(e.target.value) })} />
          <Input label="Username" value={form.username} onChange={(e) => setForm({ ...form, username: e.target.value })} />
          <Input label="Password" type="password" value={form.password} onChange={(e) => setForm({ ...form, password: e.target.value })} />
          <Input label="Polling Interval (seconds)" type="number" min={1} value={form.pollingIntervalSeconds ?? 5} onChange={(e) => setForm({ ...form, pollingIntervalSeconds: Math.max(1, Number(e.target.value)) })} />
        </div>
      </Modal>

      {/* SwitchOS Add Modal */}
      <Modal
        open={addMode === 'switchos'}
        onClose={() => setAddMode(null)}
        title="Add SwitchOS Device"
        footer={
          <>
            <Button variant="secondary" onClick={() => setAddMode(null)}>Cancel</Button>
            <Button onClick={handleSubmit} disabled={createMut.isPending}>
              {createMut.isPending ? 'Adding...' : 'Add Device'}
            </Button>
          </>
        }
      >
        <div className={styles.form}>
          <Input label="Name" placeholder="Core Switch" value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} />
          <Input label="Host / IP" placeholder="10.8.100.5" value={form.host} onChange={(e) => setForm({ ...form, host: e.target.value })} />
          <Input label="Web Port" type="number" value={form.port} onChange={(e) => setForm({ ...form, port: Number(e.target.value) })} />
          <Input label="Username" value={form.username} onChange={(e) => setForm({ ...form, username: e.target.value })} />
          <Input label="Password" type="password" placeholder="Leave empty for no password" value={form.password} onChange={(e) => setForm({ ...form, password: e.target.value })} />
          <Input label="Polling Interval (seconds)" type="number" min={1} value={form.pollingIntervalSeconds ?? 5} onChange={(e) => setForm({ ...form, pollingIntervalSeconds: Math.max(1, Number(e.target.value)) })} />
        </div>
      </Modal>

      {/* TP-Link Edit Modal */}
      <Modal
        open={editDevice !== null && editForm.deviceType === DeviceTypes.TpLinkSwitch}
        onClose={() => setEditDevice(null)}
        title={`Edit TP-Link Switch — ${editDevice?.name ?? ''}`}
        footer={
          <>
            <Button variant="secondary" onClick={() => setEditDevice(null)}>Cancel</Button>
            <Button onClick={() => editDevice && updateMut.mutate({ id: editDevice.id, dto: editForm })} disabled={updateMut.isPending}>
              {updateMut.isPending ? 'Saving...' : 'Save Changes'}
            </Button>
          </>
        }
      >
        <div className={styles.form}>
          <Input label="Name" value={editForm.name} onChange={(e) => setEditForm({ ...editForm, name: e.target.value })} />
          <Input label="Host / IP" value={editForm.host} onChange={(e) => setEditForm({ ...editForm, host: e.target.value })} />
          <Input label="Web Port" type="number" value={editForm.port} onChange={(e) => setEditForm({ ...editForm, port: Number(e.target.value) })} />
          <Input label="Username" value={editForm.username} onChange={(e) => setEditForm({ ...editForm, username: e.target.value })} />
          <Input label="Password" type="password" placeholder="Leave blank to keep current" value={editForm.password} onChange={(e) => setEditForm({ ...editForm, password: e.target.value })} />
          <Input label="Polling Interval (seconds)" type="number" min={1} value={editForm.pollingIntervalSeconds} onChange={(e) => setEditForm({ ...editForm, pollingIntervalSeconds: Math.max(1, Number(e.target.value)) })} />
        </div>
      </Modal>

      {/* SwitchOS Edit Modal */}
      <Modal
        open={editDevice !== null && editForm.deviceType === DeviceTypes.SwitchOsSwitch}
        onClose={() => setEditDevice(null)}
        title={`Edit SwitchOS Device — ${editDevice?.name ?? ''}`}
        footer={
          <>
            <Button variant="secondary" onClick={() => setEditDevice(null)}>Cancel</Button>
            <Button onClick={() => editDevice && updateMut.mutate({ id: editDevice.id, dto: editForm })} disabled={updateMut.isPending}>
              {updateMut.isPending ? 'Saving...' : 'Save Changes'}
            </Button>
          </>
        }
      >
        <div className={styles.form}>
          <Input label="Name" value={editForm.name} onChange={(e) => setEditForm({ ...editForm, name: e.target.value })} />
          <Input label="Host / IP" value={editForm.host} onChange={(e) => setEditForm({ ...editForm, host: e.target.value })} />
          <Input label="Web Port" type="number" value={editForm.port} onChange={(e) => setEditForm({ ...editForm, port: Number(e.target.value) })} />
          <Input label="Username" value={editForm.username} onChange={(e) => setEditForm({ ...editForm, username: e.target.value })} />
          <Input label="Password" type="password" placeholder="Leave blank to keep current" value={editForm.password} onChange={(e) => setEditForm({ ...editForm, password: e.target.value })} />
          <Input label="Polling Interval (seconds)" type="number" min={1} value={editForm.pollingIntervalSeconds} onChange={(e) => setEditForm({ ...editForm, pollingIntervalSeconds: Math.max(1, Number(e.target.value)) })} />
        </div>
      </Modal>

      <Modal
        open={showResetPrompt}
        onClose={() => { setShowResetPrompt(false); setPendingResetId(null); }}
        title="Reset Client Data?"
        footer={
          <>
            <Button variant="secondary" onClick={() => { setShowResetPrompt(false); setPendingResetId(null); }}>
              Keep Existing
            </Button>
            <Button
              onClick={() => pendingResetId && resetClientsMut.mutate(pendingResetId)}
              disabled={resetClientsMut.isPending}
            >
              {resetClientsMut.isPending ? 'Resetting...' : 'Reset Clients'}
            </Button>
          </>
        }
      >
        <p style={{ margin: 0, fontSize: 14, lineHeight: 1.6, color: 'var(--text-secondary)' }}>
          The interface list configuration changed. Resetting will clear all cached ARP entries
          and client records for this device so the next poll rebuilds them from scratch with
          the new LAN/WAN boundaries.
        </p>
        <p style={{ margin: '8px 0 0', fontSize: 14, lineHeight: 1.6, color: 'var(--text-secondary)' }}>
          Choose <strong style={{ color: 'var(--text-primary)' }}>Keep Existing</strong> to leave
          current client history intact, or <strong style={{ color: 'var(--text-primary)' }}>Reset Clients</strong> to start fresh.
        </p>
      </Modal>

      {/* UniFi Controller Add Modal */}
      <Modal
        open={addMode === 'unifi'}
        onClose={() => setAddMode(null)}
        title="Add UniFi Controller"
        footer={null}
      >
        <ConfigSetup onSuccess={() => setAddMode(null)} onCancel={() => setAddMode(null)} />
      </Modal>

      {/* UniFi Controller Edit Modal */}
      {unifiConfig && (
        <Modal
          open={editUnifi}
          onClose={() => setEditUnifi(false)}
          title="Edit UniFi Controller"
          footer={null}
        >
          <ConfigEditor config={unifiConfig} onClose={() => setEditUnifi(false)} />
        </Modal>
      )}
    </>
  );
}

/* ────────────────────── Interface List Picker ────────────────────── */

interface InterfaceListPickerProps {
  queryKey: unknown[];
  queryFn: () => Promise<string[]>;
  label: string;
  placeholder: string;
  hint: string;
  value: string;
  onChange: (value: string) => void;
}

function InterfaceListPicker({ queryKey: qk, queryFn, label, placeholder, hint, value, onChange }: InterfaceListPickerProps) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);

  const { data: available = [], isFetching } = useQuery({
    queryKey: qk,
    queryFn,
    staleTime: 30_000,
    retry: false,
  });

  const selected = value
    ? value.split(',').map(s => s.trim()).filter(Boolean)
    : [];

  function toggle(name: string) {
    const next = selected.includes(name)
      ? selected.filter(s => s !== name)
      : [...selected, name];
    onChange(next.join(','));
  }

  // Close on outside click
  useEffect(() => {
    const handler = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node))
        setOpen(false);
    };
    document.addEventListener('mousedown', handler);
    return () => document.removeEventListener('mousedown', handler);
  }, []);

  return (
    <div className={styles.fieldGroup} ref={ref}>
      <label className={styles.fieldLabel}>{label}</label>
      <div className={styles.ifacePickerWrap}>
        {/* Selected tags row */}
        <div
          className={`${styles.ifaceTrigger} ${open ? styles.ifaceTriggerOpen : ''}`}
          onClick={() => setOpen(o => !o)}
        >
          {selected.length === 0 ? (
            <span className={styles.ifacePlaceholder}>{placeholder}</span>
          ) : (
            <div className={styles.ifaceTags}>
              {selected.map(s => (
                <span key={s} className={styles.ifaceTag}>
                  {s}
                  <button
                    className={styles.ifaceTagRemove}
                    onClick={e => { e.stopPropagation(); toggle(s); }}
                  >×</button>
                </span>
              ))}
            </div>
          )}
          <span className={styles.ifaceChevron}><MdiIcon path={open ? mdiChevronUp : mdiChevronDown} size={14} /></span>
        </div>

        {/* Dropdown */}
        {open && (
          <div className={styles.ifaceDropdown}>
            {isFetching ? (
              <div className={styles.ifaceLoadingRow}>Loading lists…</div>
            ) : available.length === 0 ? (
              <div className={styles.ifaceLoadingRow}>No interface lists found</div>
            ) : (
              available.map(name => (
                <button
                  key={name}
                  className={`${styles.ifaceOption} ${selected.includes(name) ? styles.ifaceOptionSelected : ''}`}
                  onClick={() => toggle(name)}
                >
                  <span className={styles.ifaceOptionCheck}>{selected.includes(name) ? '✓' : ''}</span>
                  {name}
                </button>
              ))
            )}
          </div>
        )}
      </div>
      <span className={styles.ifaceHint}>{hint}</span>
    </div>
  );
}

/* ────────────────────── Modules Tab ────────────────────── */

function ModulesTab() {
  const queryClient = useQueryClient();
  const { isEnabled, isLoading } = useModules();
  const updateMut = useMutation({
    mutationFn: api.updateModules,
    onSuccess: (data) => queryClient.setQueryData(['modules'], data),
  });

  return (
    <Card title="Modules">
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
  const { data: settings } = useQuery({ queryKey: ['app-settings'], queryFn: api.getAppSettings });
  const updateMut = useMutation({
    mutationFn: api.updateAppSettings,
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['app-settings'] }),
  });

  return (
    <>
      <Card title="Traffic Classification">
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

      <CloudflareConfigSection />
    </>
  );
}

function CloudflareConfigSection() {
  const queryClient = useQueryClient();
  const { data: cfConfig } = useQuery({ queryKey: ['cloudflare-config'], queryFn: api.getCloudflareConfig });
  const { data: cacheStats } = useQuery({ queryKey: ['cloudflare-cache-stats'], queryFn: api.getCloudflareCacheStats, enabled: !!cfConfig?.configured });

  const [accountId, setAccountId] = useState('');
  const [apiToken, setApiToken] = useState('');
  const [editing, setEditing] = useState(false);
  const [testResult, setTestResult] = useState<boolean | null>(null);
  const [testing, setTesting] = useState(false);

  const saveMut = useMutation({
    mutationFn: (dto: CloudflareConfigUpsertDto) => api.upsertCloudflareConfig(dto),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['cloudflare-config'] });
      queryClient.invalidateQueries({ queryKey: ['cloudflare-cache-stats'] });
      setEditing(false);
      setApiToken('');
    },
  });

  const deleteMut = useMutation({
    mutationFn: () => api.deleteCloudflareConfig(),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['cloudflare-config'] });
      queryClient.invalidateQueries({ queryKey: ['cloudflare-cache-stats'] });
      setAccountId('');
      setApiToken('');
    },
  });

  const clearCacheMut = useMutation({
    mutationFn: () => api.clearCloudflareCache(),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['cloudflare-cache-stats'] }),
  });

  const handleTest = async () => {
    if (!accountId.trim() || !apiToken.trim()) return;
    setTesting(true);
    setTestResult(null);
    try {
      const res = await api.testCloudflareConfig({ accountId: accountId.trim(), apiToken: apiToken.trim() });
      setTestResult(res.success);
    } catch {
      setTestResult(false);
    } finally {
      setTesting(false);
    }
  };

  const handleSave = () => {
    if (!accountId.trim() || !apiToken.trim()) return;
    saveMut.mutate({ accountId: accountId.trim(), apiToken: apiToken.trim(), enabled: true });
  };

  return (
    <Card title="Cloudflare Domain Intelligence">
      <div className={styles.settingsList}>
        <div className={styles.settingItem}>
          <div className={styles.settingInfo}>
            <div className={styles.settingHeader}>
              <MdiIcon path={mdiCloudSearch} size={15} className={styles.settingIcon} />
              <span className={styles.settingLabel}>Domain Categorization</span>
              {cfConfig?.configured && (
                <span className={`${styles.settingStatus} ${cfConfig.enabled ? styles.enabled : styles.disabled}`}>
                  {cfConfig.enabled ? 'Active' : 'Disabled'}
                </span>
              )}
            </div>
            <p className={styles.settingDesc}>
              Use the Cloudflare Intel API to categorize DNS queries by content type (e.g. Social Media, Streaming, Adult Content).
              Requires a Cloudflare account with Intel API access. Results are cached for 7 days.
              A local fallback database is used when the API is unavailable.
            </p>
          </div>
        </div>

        {cfConfig?.configured && !editing ? (
          <div className={styles.cfConfigured}>
            <div className={styles.cfRow}>
              <span className={styles.cfLabel}>Account ID:</span>
              <code className={styles.cfValue}>{cfConfig.accountId}</code>
            </div>
            {cacheStats && (
              <div className={styles.cfRow}>
                <span className={styles.cfLabel}>Cached domains:</span>
                <span className={styles.cfValue}>{cacheStats.valid} valid, {cacheStats.expired} expired</span>
              </div>
            )}
            <div className={styles.cfActions}>
              <Button size="small" variant="secondary" onClick={() => { setAccountId(cfConfig.accountId ?? ''); setApiToken(''); setEditing(true); }}>
                <MdiIcon path={mdiPencil} size={13} /> Edit
              </Button>
              <Button size="small" variant="secondary" onClick={() => clearCacheMut.mutate()} disabled={clearCacheMut.isPending}>
                <MdiIcon path={mdiRotateLeft} size={13} /> Clear Cache
              </Button>
              <Button size="small" variant="danger" onClick={() => deleteMut.mutate()} disabled={deleteMut.isPending}>
                <MdiIcon path={mdiDelete} size={13} /> Remove
              </Button>
            </div>
          </div>
        ) : (
          <div className={styles.cfForm}>
            <Input
              label="Account ID"
              placeholder="e.g. a1b2c3d4e5f6..."
              value={accountId}
              onChange={e => setAccountId(e.target.value)}
            />
            <Input
              label="API Token"
              placeholder="Bearer token with Intel Read permission"
              type="password"
              value={apiToken}
              onChange={e => setApiToken(e.target.value)}
            />
            {testResult !== null && (
              <div className={testResult ? styles.testSuccess : styles.testFail}>
                {testResult ? '✓ Connection successful' : '✗ Connection failed — check credentials'}
              </div>
            )}
            <div className={styles.cfActions}>
              <Button size="small" variant="secondary" onClick={handleTest} disabled={testing || !accountId || !apiToken}>
                {testing ? 'Testing…' : 'Test Connection'}
              </Button>
              <Button size="small" variant="primary" onClick={handleSave} disabled={saveMut.isPending || !accountId || !apiToken}>
                {saveMut.isPending ? 'Saving…' : 'Save'}
              </Button>
              {editing && (
                <Button size="small" variant="secondary" onClick={() => setEditing(false)}>Cancel</Button>
              )}
            </div>
          </div>
        )}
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
  });

  const clearIconCacheMut = useMutation({
    mutationFn: () => api.clearIconCache(),
    onSuccess: () => setIconCacheCleared(true),
  });

  const updateMut = useMutation({
    mutationFn: api.updateAppSettings,
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['app-settings'] }),
  });

  const purgeMut = useMutation({
    mutationFn: api.purgeExpiredData,
    onSuccess: (data) => setPurgeResult(data),
  });

  const purgeAllMut = useMutation({
    mutationFn: api.purgeAllData,
    onSuccess: (data) => { setPurgeResult(data); setConfirmReset(false); },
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
      <Card title="Retention Periods">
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
  const { data: oidcConfig, isLoading } = useQuery({
    queryKey: ['oidc-admin-config'],
    queryFn: api.getOidcAdminConfig,
    staleTime: 60_000,
  });

  const [hasChanges, setHasChanges] = useState(false);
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
    mutationFn: (dto: OidcConfigUpdateDto) => api.updateOidcConfig(dto),
    onSuccess: (_data, dto) => {
      queryClient.invalidateQueries({ queryKey: ['oidc-admin-config'] });
      setHasChanges(false);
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

  return (
    <Card title="OIDC Authentication">
      <p className={styles.description}>
        Configure an OpenID Connect identity provider to secure the application.
        When enabled, all users must authenticate via the OIDC provider.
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
            <span className={styles.hint}>{form.enabled ? 'Authentication required' : 'Bootstrap mode (no auth)'}</span>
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

      <div className={styles.actions}>
        <Button
          variant="primary"
          onClick={() => updateMut.mutate(form)}
          disabled={!hasChanges || updateMut.isPending}
        >
          {updateMut.isPending ? 'Saving...' : 'Save Configuration'}
        </Button>
        {updateMut.isSuccess && <span className={styles.success}>Configuration saved</span>}
        {updateMut.isError && <span className={styles.error}>Failed to save configuration</span>}
      </div>
    </Card>
  );
}

function ConfigSetup({ onSuccess, onCancel }: { onSuccess?: () => void; onCancel?: () => void } = {}) {
  const queryClient = useQueryClient();
  const [form, setForm] = useState<UnifiConfigCreateDto>({ apiHost: '', apiKey: '' });
  const [sites, setSites] = useState<{ id: string; name: string }[]>([]);
  const [fetchingSites, setFetchingSites] = useState(false);

  const createMut = useMutation({
    mutationFn: (dto: UnifiConfigCreateDto) => api.createUnifiConfig(dto),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['unifi-config'] });
      queryClient.invalidateQueries({ queryKey: ['devices'] });
      onSuccess?.();
    },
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
          {fetchingSites ? '...' : 'Fetch'}
        </Button>
      </div>
      {createMut.isError && <div className={styles.error}>Failed to save configuration.</div>}
      <div className={styles.formActions}>
        {onCancel && <Button variant="secondary" onClick={onCancel}>Cancel</Button>}
        <Button onClick={() => createMut.mutate(form)} disabled={!form.apiHost || !form.apiKey || createMut.isPending}>
          {createMut.isPending ? 'Saving...' : 'Save & Connect'}
        </Button>
      </div>
    </div>
  );
}

function ConfigEditor({ config, onClose }: { config: NonNullable<Awaited<ReturnType<typeof api.getUnifiConfig>>>; onClose?: () => void }) {
  const queryClient = useQueryClient();
  const [form, setForm] = useState<UnifiConfigUpdateDto>({
    apiHost: config.apiHost,
    siteName: config.siteName ?? '',
  });
  const [sites, setSites] = useState<{ id: string; name: string }[]>([]);
  const [fetchingSites, setFetchingSites] = useState(false);

  const updateMut = useMutation({
    mutationFn: (dto: UnifiConfigUpdateDto) => api.updateUnifiConfig(dto),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['unifi-config'] });
      onClose?.();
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
          {fetchingSites ? '...' : 'Fetch'}
        </Button>
      </div>
      <div className={styles.formActions}>
        <Button onClick={() => updateMut.mutate(form)} disabled={updateMut.isPending}>
          {updateMut.isPending ? 'Saving...' : 'Save Changes'}
        </Button>
      </div>
    </div>
  );
}

function UnifiClientsSubTable() {
  const { data: clients, isLoading } = useQuery({ queryKey: ['unifi-clients'], queryFn: api.getUnifiClients });
  const { widths: colWidths, startResize, activeCol } = useResizableColumns('unifi-clients-cols', [200, 130, 140, 100, 180]);

  if (isLoading) return <SkeletonTable cols={5} rows={6} />;
  if (!clients || clients.length === 0) {
    return <EmptyState icon={<MdiIcon path={mdiWifi} size={24} />} title="No UniFi clients" description="Run a sync to fetch clients from the UniFi controller." />;
  }

  return (
    <div className={styles.tableWrap}>
      <table className={styles.table} style={{ width: colWidths.reduce((a, b) => a + b, 0), minWidth: '100%' }}>
        <colgroup>
          {colWidths.map((w, i) => <col key={i} style={{ width: w }} />)}
        </colgroup>
        <thead>
          <tr>
            <ColHeader label="Name" colIndex={0} activeCol={activeCol} onStartResize={startResize} />
            <ColHeader label="IP" colIndex={1} activeCol={activeCol} onStartResize={startResize} />
            <ColHeader label="MAC" colIndex={2} activeCol={activeCol} onStartResize={startResize} />
            <ColHeader label="Type" colIndex={3} activeCol={activeCol} onStartResize={startResize} />
            <ColHeader label="Connected At" colIndex={4} activeCol={activeCol} onStartResize={startResize} />
          </tr>
        </thead>
        <tbody>
          {clients.map(c => (
            <tr key={c.id}>
              <td className={styles.name} title={c.name ?? ''}>{c.name ?? '—'}</td>
              <td className="mono" title={c.ipAddress ?? ''}>{c.ipAddress ?? '—'}</td>
              <td className="mono" title={c.macAddress ?? ''}>{c.macAddress ?? '—'}</td>
              <td>{c.type ?? '—'}</td>
              <td>{c.connectedAt ? new Date(c.connectedAt).toLocaleString() : '—'}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function UnifiNetworksSubTable() {
  const { data: networks, isLoading } = useQuery({ queryKey: ['unifi-networks'], queryFn: api.getUnifiNetworks });
  const { widths: colWidths, startResize, activeCol } = useResizableColumns('unifi-networks-cols', [200, 120, 160, 100, 100]);

  if (isLoading) return <SkeletonTable cols={5} rows={6} />;
  if (!networks || networks.length === 0) {
    return <EmptyState icon={<MdiIcon path={mdiWifi} size={24} />} title="No UniFi networks" description="Run a sync to fetch networks from the UniFi controller." />;
  }

  return (
    <div className={styles.tableWrap}>
      <table className={styles.table} style={{ width: colWidths.reduce((a, b) => a + b, 0), minWidth: '100%' }}>
        <colgroup>
          {colWidths.map((w, i) => <col key={i} style={{ width: w }} />)}
        </colgroup>
        <thead>
          <tr>
            <ColHeader label="Name" colIndex={0} activeCol={activeCol} onStartResize={startResize} />
            <ColHeader label="VLAN" colIndex={1} activeCol={activeCol} onStartResize={startResize} />
            <ColHeader label="Management" colIndex={2} activeCol={activeCol} onStartResize={startResize} />
            <ColHeader label="Enabled" colIndex={3} activeCol={activeCol} onStartResize={startResize} />
            <ColHeader label="Default" colIndex={4} activeCol={activeCol} onStartResize={startResize} />
          </tr>
        </thead>
        <tbody>
          {networks.map(n => (
            <tr key={n.id}>
              <td className={styles.name} title={n.name}>{n.name}</td>
              <td>{n.vlanId ?? '—'}</td>
              <td>{n.management ?? '—'}</td>
              <td>{n.enabled ? 'Yes' : 'No'}</td>
              <td>{n.isDefault ? 'Yes' : '—'}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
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

function UnifiWifiSubTable() {
  const { data: broadcasts, isLoading } = useQuery({ queryKey: ['unifi-wifi'], queryFn: api.getUnifiWifiBroadcasts });
  const { widths: colWidths, startResize, activeCol } = useResizableColumns('unifi-wifi-cols', [180, 110, 130, 150, 90, 90, 100]);

  if (isLoading) return <SkeletonTable cols={7} rows={6} />;
  if (!broadcasts || broadcasts.length === 0) {
    return <EmptyState icon={<MdiIcon path={mdiWifi} size={24} />} title="No WiFi broadcasts" description="Run a sync to fetch WiFi broadcast information from the UniFi controller." />;
  }

  return (
    <div className={styles.tableWrap}>
      <table className={styles.table} style={{ width: colWidths.reduce((a, b) => a + b, 0), minWidth: '100%' }}>
        <colgroup>
          {colWidths.map((w, i) => <col key={i} style={{ width: w }} />)}
        </colgroup>
        <thead>
          <tr>
            <ColHeader label="SSID" colIndex={0} activeCol={activeCol} onStartResize={startResize} />
            <ColHeader label="Type" colIndex={1} activeCol={activeCol} onStartResize={startResize} />
            <ColHeader label="Security" colIndex={2} activeCol={activeCol} onStartResize={startResize} />
            <ColHeader label="Bands" colIndex={3} activeCol={activeCol} onStartResize={startResize} />
            <ColHeader label="Enabled" colIndex={4} activeCol={activeCol} onStartResize={startResize} />
            <ColHeader label="Hidden" colIndex={5} activeCol={activeCol} onStartResize={startResize} />
            <ColHeader label="Isolation" colIndex={6} activeCol={activeCol} onStartResize={startResize} />
          </tr>
        </thead>
        <tbody>
          {broadcasts.map(b => (
            <tr key={b.id}>
              <td className={styles.name} title={b.name}>{b.name}</td>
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
  );
}
