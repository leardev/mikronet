import { useState, useMemo } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { api, type DeviceCreateDto, type DeviceDto } from '../api';
import { Card, Button, StatusBadge, Modal, Input, Select, EmptyState, SourceBadge, formatDeviceType, DeviceTypeIcon, SkeletonTable } from '../components/ui';
import { formatUptime, formatPercent } from '../utils';
import { MdiIcon } from '../components/MdiIcon';
import { mdiServer, mdiPlus, mdiDelete, mdiWifi } from '@mdi/js';
import { DeviceTypes, defaultPortForType } from '../deviceTypes';
import { useResizableColumns } from '../hooks/useResizableColumns';
import { SortableHeader } from '../components/SortableHeader';
import styles from './DevicesPage.module.css';

const DEVICE_TYPE_OPTIONS = [
  { value: DeviceTypes.RouterOsRouter, label: formatDeviceType(DeviceTypes.RouterOsRouter) },
  { value: DeviceTypes.RouterOsSwitch, label: formatDeviceType(DeviceTypes.RouterOsSwitch) },
  { value: DeviceTypes.TpLinkSwitch, label: formatDeviceType(DeviceTypes.TpLinkSwitch) },
  { value: DeviceTypes.SwitchOsSwitch, label: formatDeviceType(DeviceTypes.SwitchOsSwitch) },
];

type DevSortKey = 'status' | 'name' | 'source' | 'type' | 'host' | 'mac' | 'model' | 'firmware' | 'cpu' | 'uptime';
type SortDir = 'asc' | 'desc';

function getDevSortValue(d: DeviceDto, key: DevSortKey): string | number {
  switch (key) {
    case 'status': return d.status;
    case 'name': return d.name.toLowerCase();
    case 'source': return d.source;
    case 'type': return d.deviceType;
    case 'host': return d.host;
    case 'mac': return d.macAddress ?? '';
    case 'model': return (d.model ?? '').toLowerCase();
    case 'firmware': return d.firmwareVersion ?? '';
    case 'cpu': return d.cpuUsage ?? -1;
    case 'uptime': return d.uptimeSeconds ?? -1;
    default: return 0;
  }
}

export function DevicesPage() {
  const queryClient = useQueryClient();
  const { data: devices, isLoading } = useQuery({ queryKey: ['devices'], queryFn: api.getDevices, refetchInterval: 5_000 });
  const [showAdd, setShowAdd] = useState(false);
  const [form, setForm] = useState<DeviceCreateDto>({ name: '', host: '', port: defaultPortForType(DeviceTypes.RouterOsRouter), username: 'admin', password: '', deviceType: DeviceTypes.RouterOsRouter });
  const [sortKey, setSortKey] = useState<DevSortKey>('name');
  const [sortDir, setSortDir] = useState<SortDir>('asc');

  const sorted = useMemo(() => {
    if (!devices) return [];
    return [...devices].sort((a, b) => {
      const av = getDevSortValue(a, sortKey);
      const bv = getDevSortValue(b, sortKey);
      let cmp = 0;
      if (typeof av === 'number' && typeof bv === 'number') cmp = av - bv;
      else cmp = String(av).localeCompare(String(bv));
      return sortDir === 'asc' ? cmp : -cmp;
    });
  }, [devices, sortKey, sortDir]);

  function toggleSort(key: DevSortKey) {
    if (sortKey === key) setSortDir(d => d === 'asc' ? 'desc' : 'asc');
    else { setSortKey(key); setSortDir('asc'); }
  }

  const { widths: colWidths, startResize, activeCol } = useResizableColumns('devices-cols', [80, 130, 90, 130, 150, 130, 130, 110, 70, 100, 40]);

  const createMut = useMutation({
    mutationFn: (dto: DeviceCreateDto) => api.createDevice(dto),
    onSuccess: () => { queryClient.invalidateQueries({ queryKey: ['devices'] }); setShowAdd(false); resetForm(); },
  });

  const deleteMut = useMutation({
    mutationFn: (id: string) => api.deleteDevice(id),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['devices'] }),
  });

  function resetForm() {
    setForm({ name: '', host: '', port: defaultPortForType(DeviceTypes.RouterOsRouter), username: 'admin', password: '', deviceType: DeviceTypes.RouterOsRouter });
  }

  function handleSubmit() {
    if (!form.name || !form.host) return;
    createMut.mutate(form);
  }

  return (
    <div className={styles.page}>
      <div className={styles.header}>
        <h1 className={styles.title}>Devices</h1>
        <Button onClick={() => setShowAdd(true)}><MdiIcon path={mdiPlus} size={14} /> Add Device</Button>
      </div>

      <Card>
        {isLoading ? (
          <SkeletonTable cols={11} rows={4} />
        ) : !devices || devices.length === 0 ? (
          <EmptyState icon={<MdiIcon path={mdiServer} size={24} />} title="No devices" description="Add a Mikrotik device or connect a UniFi controller." />
        ) : (
          <div className={styles.tableWrap}>
            <table className={styles.table} style={{ width: colWidths.reduce((a, b) => a + b, 0), minWidth: '100%' }}>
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
                  <SortableHeader label="MAC Address" sortId="mac" colIndex={5} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                  <SortableHeader label="Model" sortId="model" colIndex={6} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                  <SortableHeader label="Firmware" sortId="firmware" colIndex={7} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                  <SortableHeader label="CPU" sortId="cpu" align="right" colIndex={8} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                  <SortableHeader label="Uptime" sortId="uptime" colIndex={9} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                  <th></th>
                </tr>
              </thead>
              <tbody>
                {sorted.map((d) => (
                  <tr key={d.id}>
                    <td><StatusBadge status={d.status} /></td>
                    <td className={styles.name} title={d.name}>
                      <DeviceTypeIcon deviceType={d.deviceType} size={14} className={styles.deviceIcon} />
                      {d.source === 'UniFi' && <MdiIcon path={mdiWifi} size={14} className={styles.sourceIcon} />}
                      {d.name}
                    </td>
                    <td><SourceBadge source={d.source} /></td>
                    <td title={formatDeviceType(d.deviceType)}>{formatDeviceType(d.deviceType)}</td>
                    <td className="mono" title={d.host ? `${d.host}${d.port ? `:${d.port}` : ''}` : ''}>{d.host ? `${d.host}${d.port ? `:${d.port}` : ''}` : '—'}</td>
                    <td className="mono" title={d.macAddress ?? ''}>{d.macAddress ?? '—'}</td>
                    <td title={d.model ?? ''}>{d.model ?? '—'}</td>
                    <td title={d.firmwareVersion ?? ''}>{d.firmwareVersion ?? '—'}</td>
                    <td className={styles.thRight}>{formatPercent(d.cpuUsage)}</td>
                    <td>{formatUptime(d.uptimeSeconds)}</td>
                    <td>
                      {d.source === 'Mikrotik' && (
                        <button className={styles.iconBtn} onClick={() => deleteMut.mutate(d.id)} title="Delete">
                          <MdiIcon path={mdiDelete} size={14} />
                        </button>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Card>

      <Modal
        open={showAdd}
        onClose={() => setShowAdd(false)}
        title="Add Mikrotik Device"
        footer={
          <>
            <Button variant="secondary" onClick={() => setShowAdd(false)}>Cancel</Button>
            <Button onClick={handleSubmit} disabled={createMut.isPending}>
              {createMut.isPending ? 'Adding...' : 'Add Device'}
            </Button>
          </>
        }
      >
        <div className={styles.form}>
          <Input label="Name" placeholder="Core Router" value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} />
          <Input label="Host / IP" placeholder="192.168.88.1" value={form.host} onChange={(e) => setForm({ ...form, host: e.target.value })} />
          <Input label="API Port" type="number" value={form.port} onChange={(e) => setForm({ ...form, port: Number(e.target.value) })} />
          <Select label="Device Type" value={form.deviceType} onChange={(e) => setForm({ ...form, deviceType: e.target.value })}>
            {DEVICE_TYPE_OPTIONS.map((t) => <option key={t.value} value={t.value}>{t.label}</option>)}
          </Select>
          <Input label="Username" value={form.username} onChange={(e) => setForm({ ...form, username: e.target.value })} />
          <Input label="Password" type="password" value={form.password} onChange={(e) => setForm({ ...form, password: e.target.value })} />
        </div>
      </Modal>
    </div>
  );
}
