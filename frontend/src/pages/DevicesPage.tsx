import { useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { api, type DeviceCreateDto } from '../api';
import { Card, Button, StatusBadge, Modal, Input, Select, EmptyState } from '../components/ui';
import { formatUptime, formatPercent } from '../utils';
import { Server, Plus, Trash2, Wifi } from 'lucide-react';
import styles from './DevicesPage.module.css';

const DEVICE_TYPES = [
  { value: 'RouterOsRouter', label: 'RouterOS Router' },
  { value: 'RouterOsSwitch', label: 'RouterOS Switch' },
  { value: 'SwitchOsSwitch', label: 'SwitchOS Switch' },
];

export function DevicesPage() {
  const queryClient = useQueryClient();
  const { data: devices, isLoading } = useQuery({ queryKey: ['devices'], queryFn: api.getDevices });
  const [showAdd, setShowAdd] = useState(false);
  const [form, setForm] = useState<DeviceCreateDto>({ name: '', host: '', port: 8728, username: 'admin', password: '', deviceType: 'RouterOsRouter' });

  const createMut = useMutation({
    mutationFn: (dto: DeviceCreateDto) => api.createDevice(dto),
    onSuccess: () => { queryClient.invalidateQueries({ queryKey: ['devices'] }); setShowAdd(false); resetForm(); },
  });

  const deleteMut = useMutation({
    mutationFn: (id: string) => api.deleteDevice(id),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['devices'] }),
  });

  function resetForm() {
    setForm({ name: '', host: '', port: 8728, username: 'admin', password: '', deviceType: 'RouterOsRouter' });
  }

  function handleSubmit() {
    if (!form.name || !form.host) return;
    createMut.mutate(form);
  }

  return (
    <div className={styles.page}>
      <div className={styles.header}>
        <h1 className={styles.title}>Devices</h1>
        <Button onClick={() => setShowAdd(true)}><Plus size={14} /> Add Device</Button>
      </div>

      <Card>
        {isLoading ? (
          <div className={styles.loading}>Loading...</div>
        ) : !devices || devices.length === 0 ? (
          <EmptyState icon={<Server size={24} />} title="No devices" description="Add a Mikrotik device or connect a UniFi controller." />
        ) : (
          <div className={styles.tableWrap}>
            <table className={styles.table}>
              <thead>
                <tr>
                  <th>Status</th>
                  <th>Name</th>
                  <th>Source</th>
                  <th>Type</th>
                  <th>IP Address</th>
                  <th>MAC Address</th>
                  <th>Model</th>
                  <th>Firmware</th>
                  <th>CPU</th>
                  <th>Uptime</th>
                  <th></th>
                </tr>
              </thead>
              <tbody>
                {devices.map((d) => (
                  <tr key={d.id}>
                    <td><StatusBadge status={d.status} /></td>
                    <td className={styles.name}>
                      {d.source === 'UniFi' && <Wifi size={14} className={styles.sourceIcon} />}
                      {d.name}
                    </td>
                    <td><span className={`${styles.sourceBadge} ${d.source === 'UniFi' ? styles.sourceUnifi : styles.sourceMikrotik}`}>{d.source}</span></td>
                    <td>{DEVICE_TYPES.find(t => t.value === d.deviceType)?.label ?? d.deviceType}</td>
                    <td className="mono">{d.host ? `${d.host}${d.port ? `:${d.port}` : ''}` : '—'}</td>
                    <td className="mono">{d.macAddress ?? '—'}</td>
                    <td>{d.model ?? '—'}</td>
                    <td>{d.firmwareVersion ?? '—'}</td>
                    <td>{formatPercent(d.cpuUsage)}</td>
                    <td>{formatUptime(d.uptimeSeconds)}</td>
                    <td>
                      {d.source === 'Mikrotik' && (
                        <button className={styles.iconBtn} onClick={() => deleteMut.mutate(d.id)} title="Delete">
                          <Trash2 size={14} />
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
            {DEVICE_TYPES.map((t) => <option key={t.value} value={t.value}>{t.label}</option>)}
          </Select>
          <Input label="Username" value={form.username} onChange={(e) => setForm({ ...form, username: e.target.value })} />
          <Input label="Password" type="password" value={form.password} onChange={(e) => setForm({ ...form, password: e.target.value })} />
        </div>
      </Modal>
    </div>
  );
}
