/* eslint-disable react-refresh/only-export-components */
import { createContext, useContext, useState, useRef, useEffect, type ReactNode } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { api, ApiError, errorMessage, type UnifiConfigCreateDto, type UnifiConfigUpdateDto, type UnifiSiteDto, type UnifiSitesRequestDto, type DeviceCreateDto, type DeviceDto } from '../../api';

import { Card, Button, Input, Select, StatusBadge, EmptyState, SkeletonTable, Modal, ConfirmModal, Tabs, IconButton, LoadError } from '../ui';
import { MdiIcon } from '../MdiIcon';
import { mdiRefresh, mdiDelete, mdiWifi, mdiPlus, mdiPencil, mdiRouterWireless, mdiLan, mdiServerNetwork, mdiLanConnect, mdiChevronUp, mdiChevronDown } from '@mdi/js';
import { DeviceTypes, type DeviceType, defaultPortForType } from '../../deviceTypes';
import { useResizableColumns } from '../../hooks/useResizableColumns';
import { useUrlState } from '../../hooks/useUrlState';
import { ColHeader } from '../SortableHeader';
import { useSearchParams } from 'react-router';
import { Notice } from '../ui';
import { RouterOsDeviceModal } from './RouterOsDeviceModal';
import { CertChangedModal } from './CertChangedModal';
import { UnifiCertificateField, UnifiCertificateChangedNotice } from './UnifiCertificate';
import { useToast } from '../../hooks/useToast';
import { connectionState, isRouterOs } from './deviceInsights';
import styles from '../../pages/SettingsPage.module.css';

function SyncButton() {
  const queryClient = useQueryClient();
  const toast = useToast();
  const syncMut = useMutation({
    mutationFn: () => api.syncUnifi(),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['unifi-devices'] });
      queryClient.invalidateQueries({ queryKey: ['unifi-clients'] });
      queryClient.invalidateQueries({ queryKey: ['unifi-networks'] });
      queryClient.invalidateQueries({ queryKey: ['unifi-wifi'] });
      queryClient.invalidateQueries({ queryKey: ['unifi-config'] });
    },
    onError: (e) => toast.error(`Couldn't sync: ${errorMessage(e)}`),
  });

  return (
    <Button variant="secondary" onClick={() => syncMut.mutate()} disabled={syncMut.isPending}>
      <MdiIcon path={mdiRefresh} size={14} className={syncMut.isPending ? styles.spin : ''} />
      {syncMut.isPending ? 'Syncing…' : 'Sync Now'}
    </Button>
  );
}

/* ────────────────────── Devices Tab ────────────────────── */

/** What the Devices page needs from device management (admins only). */
export interface DeviceManagement {
  /** "Add Device" button with its menu of device kinds */
  addButton: ReactNode;
  /** Certificate-changed and unencrypted-API notices */
  notices: ReactNode;
  /** The UniFi controller, its sites and its edit/delete actions */
  unifiCard: ReactNode;
  openEdit: (d: DeviceDto) => void;
  remove: (d: DeviceDto) => void;
  reviewCertificate: (d: DeviceDto) => void;
}

const DeviceManagementContext = createContext<DeviceManagement | null>(null);

/** Device management for the Devices page; null outside a provider (non-admins). */
export function useDeviceManagement(): DeviceManagement | null {
  return useContext(DeviceManagementContext);
}

/**
 * Add, edit and delete devices and the UniFi controller. Owns the forms and modals; the Devices page
 * places the pieces it exposes (see {@link DeviceManagement}).
 */
export function DeviceManagementProvider({ children }: { children: ReactNode }) {
  const queryClient = useQueryClient();
  const { data: devices } = useQuery({ queryKey: ['devices'], queryFn: api.getDevices, refetchInterval: 5_000 });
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
  const [openedRosModal, setRosModal] = useState<{ device: DeviceDto | null; preferTls: boolean } | null>(null);
  const [certDevice, setCertDevice] = useState<DeviceDto | null>(null);
  const [searchParams, setSearchParams] = useSearchParams();
  const editParam = searchParams.get('edit');
  // /devices?edit=<id>(&tls=1): open that device's form once the list has loaded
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
  // /devices?add=1: straight to the form for a new RouterOS device
  const rosModal = openedRosModal ?? (searchParams.has('add') ? { device: null, preferTls: true } : null);
  function closeRosModal() {
    setRosModal(null);
    setProbeKey(0);
    if (searchParams.has('add')) setSearchParams(prev => { const n = new URLSearchParams(prev); n.delete('add'); return n; }, { replace: true });
  }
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

  function closeEdit() {
    updateMut.reset();
    setEditDevice(null);
  }
  const passwordError = updateMut.error instanceof ApiError && updateMut.error.field === 'password' ? updateMut.error.message : undefined;

  const toast = useToast();
  const resetClientsMut = useMutation({
    mutationFn: (id: string) => api.resetDeviceClients(id),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['clients'] });
      setShowResetPrompt(false);
      setPendingResetId(null);
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  const [deleting, setDeleting] = useState<DeviceDto | null>(null);
  const deleteMut = useMutation({
    mutationFn: (id: string) => api.deleteDevice(id),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['devices'] });
      setDeleting(null);
    },
  });

  const [deletingUnifi, setDeletingUnifi] = useState(false);
  const deleteUnifiMut = useMutation({
    mutationFn: () => api.deleteUnifiConfig(),
    onSuccess: () => {
      setDeletingUnifi(false);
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

  const addButton = (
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
  );

  const notices = (
    <>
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
    </>
  );

  const unifiCard = (
    <>
      {unifiConfig && (
        <Card>
          <div className={styles.unifiSiteCard}>
            <div className={styles.unifiCardTitle}>
              <MdiIcon path={mdiLanConnect} size={16} />
              <span>UniFi Controller</span>
              <span className={styles.unifiCardHost}>{unifiConfig.apiHost}</span>
              <UnifiStatusBadge status={unifiConfig.connectionStatus} />
              <span className={styles.unifiCardActions}>
                <IconButton icon={mdiPencil} label="Edit UniFi Controller" onClick={() => setEditUnifi(true)} />
                <IconButton icon={mdiDelete} label="Delete UniFi Controller" danger onClick={() => { deleteUnifiMut.reset(); setDeletingUnifi(true); }} />
              </span>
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
    </>
  );

  const value: DeviceManagement = {
    addButton,
    notices,
    unifiCard,
    openEdit,
    // One click away in the main device list, so it asks first
    remove: (d: DeviceDto) => setDeleting(d),
    reviewCertificate: setCertDevice,
  };

  return (
    <DeviceManagementContext.Provider value={value}>
      {children}
      <Modal
        open={deleting !== null}
        onClose={() => setDeleting(null)}
        title={`Delete ${deleting?.name ?? 'device'}?`}
        footer={<>
          <Button variant="secondary" onClick={() => setDeleting(null)}>Cancel</Button>
          <Button variant="danger" disabled={deleteMut.isPending} onClick={() => deleting && deleteMut.mutate(deleting.id)}>
            {deleteMut.isPending ? 'Deleting…' : 'Delete device'}
          </Button>
        </>}
      >
        <p className={styles.confirmText}>
          MikroNet stops polling {deleting?.name} and deletes what it collected from it: metrics, traffic records,
          health and port history, issues, events and its reports. Clients it discovered stay. Nothing is changed on
          the device itself.
        </p>
        {deleteMut.isError && <p className={styles.error}>Couldn't delete the device: {errorMessage(deleteMut.error)}</p>}
      </Modal>

      <ConfirmModal
        open={deletingUnifi}
        title="Delete UniFi controller?"
        confirmLabel="Delete controller"
        pending={deleteUnifiMut.isPending}
        error={deleteUnifiMut.isError ? `Couldn't delete the controller: ${errorMessage(deleteUnifiMut.error)}` : undefined}
        onConfirm={() => deleteUnifiMut.mutate()}
        onClose={() => setDeletingUnifi(false)}
      >
        MikroNet forgets {unifiConfig?.apiHost} with its API key, and the UniFi devices and networks it read from it.
        To connect again you need the API key. Nothing is changed on the controller itself.
      </ConfirmModal>

      {/* RouterOS Add / Edit Modal */}
      <RouterOsDeviceModal
        open={rosModal !== null}
        device={rosModal?.device ?? null}
        preferTls={rosModal?.preferTls}
        onClose={closeRosModal}
        onSaved={(saved, listsChanged) => {
          queryClient.invalidateQueries({ queryKey: ['devices'] });
          queryClient.invalidateQueries({ queryKey: ['device'] });
          closeRosModal();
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
              {createMut.isPending ? 'Adding…' : 'Add Device'}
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
              {createMut.isPending ? 'Adding…' : 'Add Device'}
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
        onClose={closeEdit}
        title={`Edit TP-Link Switch — ${editDevice?.name ?? ''}`}
        footer={
          <>
            <Button variant="secondary" onClick={closeEdit}>Cancel</Button>
            <Button onClick={() => editDevice && updateMut.mutate({ id: editDevice.id, dto: editForm })} disabled={updateMut.isPending}>
              {updateMut.isPending ? 'Saving…' : 'Save Changes'}
            </Button>
          </>
        }
      >
        <div className={styles.form}>
          {updateMut.isError && !passwordError && <Notice tone="error" title="Couldn't save the device">{errorMessage(updateMut.error)}</Notice>}
          <Input label="Name" value={editForm.name} onChange={(e) => setEditForm({ ...editForm, name: e.target.value })} />
          <Input label="Host / IP" value={editForm.host} onChange={(e) => setEditForm({ ...editForm, host: e.target.value })} />
          <Input label="Web Port" type="number" value={editForm.port} onChange={(e) => setEditForm({ ...editForm, port: Number(e.target.value) })} />
          <Input label="Username" value={editForm.username} onChange={(e) => setEditForm({ ...editForm, username: e.target.value })} />
          <Input label="Password" type="password" placeholder="Leave blank to keep current" error={passwordError} value={editForm.password} onChange={(e) => setEditForm({ ...editForm, password: e.target.value })} />
          <Input label="Polling Interval (seconds)" type="number" min={1} value={editForm.pollingIntervalSeconds} onChange={(e) => setEditForm({ ...editForm, pollingIntervalSeconds: Math.max(1, Number(e.target.value)) })} />
        </div>
      </Modal>

      {/* SwitchOS Edit Modal */}
      <Modal
        open={editDevice !== null && editForm.deviceType === DeviceTypes.SwitchOsSwitch}
        onClose={closeEdit}
        title={`Edit SwitchOS Device — ${editDevice?.name ?? ''}`}
        footer={
          <>
            <Button variant="secondary" onClick={closeEdit}>Cancel</Button>
            <Button onClick={() => editDevice && updateMut.mutate({ id: editDevice.id, dto: editForm })} disabled={updateMut.isPending}>
              {updateMut.isPending ? 'Saving…' : 'Save Changes'}
            </Button>
          </>
        }
      >
        <div className={styles.form}>
          {updateMut.isError && !passwordError && <Notice tone="error" title="Couldn't save the device">{errorMessage(updateMut.error)}</Notice>}
          <Input label="Name" value={editForm.name} onChange={(e) => setEditForm({ ...editForm, name: e.target.value })} />
          <Input label="Host / IP" value={editForm.host} onChange={(e) => setEditForm({ ...editForm, host: e.target.value })} />
          <Input label="Web Port" type="number" value={editForm.port} onChange={(e) => setEditForm({ ...editForm, port: Number(e.target.value) })} />
          <Input label="Username" value={editForm.username} onChange={(e) => setEditForm({ ...editForm, username: e.target.value })} />
          <Input label="Password" type="password" placeholder="Leave blank to keep current" error={passwordError} value={editForm.password} onChange={(e) => setEditForm({ ...editForm, password: e.target.value })} />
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
              {resetClientsMut.isPending ? 'Resetting…' : 'Reset Clients'}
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
    </DeviceManagementContext.Provider>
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

/** Fetches the sites with unsaved settings; returns them and the certificate the console presented. */
function useSiteFetch() {
  const [sites, setSites] = useState<UnifiSiteDto[]>([]);
  const [seen, setSeen] = useState<string | null>(null);
  // The saved key was withheld: the certificate must be confirmed first
  const [unconfirmed, setUnconfirmed] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [fetching, setFetching] = useState(false);
  async function fetchSites(req: UnifiSitesRequestDto): Promise<UnifiSiteDto[]> {
    setFetching(true);
    setError(null);
    try {
      const result = await api.getUnifiSites(req);
      setSites(result.sites);
      setSeen(result.certificateFingerprint);
      setUnconfirmed(result.certificateUnconfirmed);
      return result.sites;
    } catch (e) {
      setSites([]);
      setSeen(null);
      setUnconfirmed(false);
      setError(errorMessage(e));
      return [];
    } finally {
      setFetching(false);
    }
  }
  function reset() {
    setSites([]);
    setSeen(null);
    setUnconfirmed(false);
    setError(null);
  }
  return { sites, seen, unconfirmed, error, fetching, fetchSites, reset };
}

function ConfigSetup({ onSuccess, onCancel }: { onSuccess?: () => void; onCancel?: () => void } = {}) {
  const queryClient = useQueryClient();
  const [form, setForm] = useState<UnifiConfigCreateDto>({ apiHost: '', apiKey: '', trustSelfSignedCert: false });
  const f = useSiteFetch();

  const createMut = useMutation({
    mutationFn: (dto: UnifiConfigCreateDto) => api.createUnifiConfig(dto),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['unifi-config'] });
      queryClient.invalidateQueries({ queryKey: ['devices'] });
      onSuccess?.();
    },
  });

  // A certificate seen for other settings must not be pinned
  function change(patch: Partial<UnifiConfigCreateDto>) {
    setForm(prev => ({ ...prev, ...patch }));
    if ('apiHost' in patch || 'trustSelfSignedCert' in patch) f.reset();
  }

  async function handleFetchSites() {
    if (!form.apiHost || !form.apiKey) return;
    const sites = await f.fetchSites({ apiHost: form.apiHost, apiKey: form.apiKey, trustSelfSignedCert: !!form.trustSelfSignedCert });
    if (sites.length === 1) setForm(prev => ({ ...prev, siteName: sites[0].id }));
  }

  return (
    <div className={styles.form}>
      <Input label="API Host" placeholder="https://192.168.1.1" value={form.apiHost} onChange={e => change({ apiHost: e.target.value })} />
      <Input label="API Key" type="password" placeholder="your-api-key" value={form.apiKey} onChange={e => change({ apiKey: e.target.value })} />
      <UnifiCertificateField pinned={!!form.trustSelfSignedCert} onPinnedChange={v => change({ trustSelfSignedCert: v })} seen={f.seen} />
      <div className={styles.siteRow}>
        <div className={styles.siteSelect}>
          <Select label="Site" value={form.siteName ?? ''} onChange={e => setForm({ ...form, siteName: e.target.value })} disabled={f.sites.length === 0}>
            <option value="">Select a site…</option>
            {f.sites.map(s => <option key={s.id} value={s.id}>{s.name}</option>)}
          </Select>
        </div>
        <Button variant="secondary" onClick={handleFetchSites} disabled={!form.apiHost || !form.apiKey || f.fetching}>
          {f.fetching ? 'Fetching…' : 'Fetch'}
        </Button>
      </div>
      {f.error && <Notice tone="error" title="Couldn't fetch the sites">{f.error}</Notice>}
      {createMut.isError && <Notice tone="error" title="Couldn't save the controller">{errorMessage(createMut.error)}</Notice>}
      <div className={styles.formActions}>
        {onCancel && <Button variant="secondary" onClick={onCancel}>Cancel</Button>}
        <Button
          onClick={() => createMut.mutate({ ...form, tlsFingerprint: form.trustSelfSignedCert ? f.seen ?? undefined : undefined })}
          disabled={!form.apiHost || !form.apiKey || createMut.isPending}
        >
          {createMut.isPending ? 'Saving…' : 'Save & Connect'}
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
    trustSelfSignedCert: config.trustSelfSignedCert,
  });
  const [forgetPin, setForgetPin] = useState(false);
  const f = useSiteFetch();
  const host = form.apiHost ?? '';
  // The pin applies while pinning stays on for the same console; checked against it when fetching
  const sameConsole = host.trim().replace(/\/+$/, '').toLowerCase() === config.apiHost.toLowerCase();
  const keptPin = form.trustSelfSignedCert && !forgetPin && sameConsole ? config.tlsFingerprint : null;

  const updateMut = useMutation({
    mutationFn: (dto: UnifiConfigUpdateDto) => api.updateUnifiConfig(dto),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['unifi-config'] });
      onClose?.();
    },
  });

  function change(patch: Partial<UnifiConfigUpdateDto>) {
    setForm(prev => ({ ...prev, ...patch }));
    if ('apiHost' in patch || 'trustSelfSignedCert' in patch || 'apiKey' in patch) f.reset();
  }

  // A certificate seen without a pin to check it against becomes the new pin
  const newPin = form.trustSelfSignedCert && !keptPin ? f.seen : null;
  // As the server: the saved key is only sent under trust on first use where it already was
  const mustFetch = !!form.trustSelfSignedCert && !keptPin && !newPin
    && (forgetPin || !form.apiKey && (!config.trustSelfSignedCert || !!config.tlsFingerprint));
  // The saved key only goes to the console it was saved for
  const keyNeeded = !!host.trim() && !sameConsole && !form.apiKey;

  // Fetching again after the certificate was shown trusts it, and only then sends the saved key
  function handleFetchSites() {
    void f.fetchSites({ apiHost: host, apiKey: form.apiKey ?? '', trustSelfSignedCert: !!form.trustSelfSignedCert, tlsFingerprint: keptPin ?? newPin ?? undefined });
  }

  return (
    <div className={styles.form}>
      <div className={styles.statusRow}>
        <span className={styles.statusLabel}>Status:</span>
        <UnifiStatusBadge status={config.connectionStatus} />
        {config.lastPolledAt && (
          <span className={styles.lastSync}>Last sync: {new Date(config.lastPolledAt).toLocaleString()}</span>
        )}
      </div>
      {config.connectionStatus === 'CertificateChanged' && <UnifiCertificateChangedNotice />}
      <Input label="API Host" value={host} onChange={e => change({ apiHost: e.target.value })} />
      <Input label="API Key" type="password" placeholder={keyNeeded ? undefined : '(unchanged)'} error={keyNeeded ? 'Enter the API key for the new address. The saved one is only sent to the current console.' : undefined} onChange={e => change({ apiKey: e.target.value || undefined })} />
      <UnifiCertificateField
        pinned={!!form.trustSelfSignedCert}
        onPinnedChange={v => change({ trustSelfSignedCert: v })}
        seen={newPin}
        unconfirmed={f.unconfirmed}
        mustFetch={mustFetch}
        saved={config.trustSelfSignedCert && sameConsole ? config.tlsFingerprint : null}
        forgetting={forgetPin}
        onForget={() => { setForgetPin(true); f.reset(); }}
        onKeep={() => { setForgetPin(false); f.reset(); }}
      />
      <div className={styles.siteRow}>
        <div className={styles.siteSelect}>
          <Select label="Site" value={form.siteName ?? ''} onChange={e => setForm({ ...form, siteName: e.target.value })}>
            <option value="">Select a site…</option>
            {config.siteName && f.sites.length === 0 && <option value={config.siteName}>{config.siteName}</option>}
            {f.sites.map(s => <option key={s.id} value={s.id}>{s.name}</option>)}
          </Select>
        </div>
        <Button variant="secondary" onClick={handleFetchSites} disabled={!host || keyNeeded || f.fetching}>
          {f.fetching ? 'Fetching…' : 'Fetch'}
        </Button>
      </div>
      {f.error && <Notice tone="error" title="Couldn't fetch the sites">{f.error}</Notice>}
      {updateMut.isError && <Notice tone="error" title="Couldn't save the controller">{errorMessage(updateMut.error)}</Notice>}
      <div className={styles.formActions}>
        <Button
          onClick={() => updateMut.mutate({ ...form, forgetPin: forgetPin || undefined, tlsFingerprint: newPin ?? undefined })}
          // A certificate must be checked before it is pinned
          disabled={updateMut.isPending || f.unconfirmed || mustFetch || keyNeeded}
        >
          {updateMut.isPending ? 'Saving…' : 'Save Changes'}
        </Button>
      </div>
    </div>
  );
}

/** The controller's connection state, with a changed certificate spelled out. */
function UnifiStatusBadge({ status }: { status: string }) {
  if (status === 'CertificateChanged') return <StatusBadge status="Certificate changed" variant="error" />;
  return <StatusBadge status={status === 'Connected' ? 'Online' : status === 'Error' ? 'Offline' : status} />;
}

function UnifiClientsSubTable() {
  const { data: clients, isLoading, error, refetch } = useQuery({ queryKey: ['unifi-clients'], queryFn: api.getUnifiClients });
  const { widths: colWidths, startResize, activeCol } = useResizableColumns('unifi-clients-cols', [200, 130, 140, 100, 180]);

  if (isLoading) return <SkeletonTable cols={5} rows={6} />;
  if (error && !clients) return <LoadError what="UniFi clients" error={error} onRetry={() => void refetch()} />;
  if (!clients || clients.length === 0) {
    return <EmptyState icon={<MdiIcon path={mdiWifi} size={24} />} title="No UniFi clients" description="Run a sync to fetch clients from the UniFi controller." />;
  }

  return (
    <div className={styles.tableWrap}>
      <table className={styles.table} style={{ width: colWidths.reduce((a, b) => a + b, 0), minWidth: '100%' }} aria-label="UniFi clients">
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
  const { data: networks, isLoading, error, refetch } = useQuery({ queryKey: ['unifi-networks'], queryFn: api.getUnifiNetworks });
  const { widths: colWidths, startResize, activeCol } = useResizableColumns('unifi-networks-cols', [200, 120, 160, 100, 100]);

  if (isLoading) return <SkeletonTable cols={5} rows={6} />;
  if (error && !networks) return <LoadError what="UniFi networks" error={error} onRetry={() => void refetch()} />;
  if (!networks || networks.length === 0) {
    return <EmptyState icon={<MdiIcon path={mdiWifi} size={24} />} title="No UniFi networks" description="Run a sync to fetch networks from the UniFi controller." />;
  }

  return (
    <div className={styles.tableWrap}>
      <table className={styles.table} style={{ width: colWidths.reduce((a, b) => a + b, 0), minWidth: '100%' }} aria-label="UniFi networks">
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
  const { data: broadcasts, isLoading, error, refetch } = useQuery({ queryKey: ['unifi-wifi'], queryFn: api.getUnifiWifiBroadcasts });
  const { widths: colWidths, startResize, activeCol } = useResizableColumns('unifi-wifi-cols', [180, 110, 130, 150, 90, 90, 100]);

  if (isLoading) return <SkeletonTable cols={7} rows={6} />;
  if (error && !broadcasts) return <LoadError what="WiFi broadcasts" error={error} onRetry={() => void refetch()} />;
  if (!broadcasts || broadcasts.length === 0) {
    return <EmptyState icon={<MdiIcon path={mdiWifi} size={24} />} title="No WiFi broadcasts" description="Run a sync to fetch WiFi broadcast information from the UniFi controller." />;
  }

  return (
    <div className={styles.tableWrap}>
      <table className={styles.table} style={{ width: colWidths.reduce((a, b) => a + b, 0), minWidth: '100%' }} aria-label="UniFi WiFi">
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
