import { useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { api, type AlertRuleCreateDto, type AlertRuleDto } from '../api';
import { Card, Button, Input, Select, Modal, EmptyState, SkeletonTable, SkeletonChart } from './ui';
import { MdiIcon } from './MdiIcon';
import { mdiPlus, mdiDelete, mdiPencil, mdiChevronDown, mdiChevronRight, mdiEmail, mdiWebhook, mdiSend, mdiBellOutline } from '@mdi/js';
import { useToast } from './Toast';
import styles from './AlertsTab.module.css';

const EVENT_TYPES = [
  'DeviceOffline', 'DeviceOnline', 'HighCpu', 'HighMemory', 'LatencyThreshold', 'FirmwareAvailable',
  'WatchdogDnsChanged', 'WatchdogLatencyChanged', 'WatchdogUnreachable', 'WatchdogRecovered', 'IdsIncident',
] as const;
const CHANNELS = ['Email', 'Webhook', 'Telegram'] as const;

/** IDS incidents use the threshold as a minimum severity (IdsSeverity on the backend). */
const IDS_SEVERITY_LEVELS = [
  { value: 1, label: 'Info and above' },
  { value: 2, label: 'Warning and above' },
  { value: 3, label: 'Critical only' },
];

function formatThreshold(eventType: string, threshold: number | null): string {
  if (threshold === null) return '—';
  if (eventType === 'IdsIncident') return IDS_SEVERITY_LEVELS.find(l => l.value === threshold)?.label ?? String(threshold);
  return String(threshold);
}

export function AlertsTab() {
  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 24 }}>
      <AlertRulesSection />
      <ChannelSettingsSection />
      <NotificationHistorySection />
    </div>
  );
}

/* ────────────────── Alert Rules ────────────────── */

function AlertRulesSection() {
  const queryClient = useQueryClient();
  const toast = useToast();
  const [showAdd, setShowAdd] = useState(false);
  const [editing, setEditing] = useState<AlertRuleDto | null>(null);

  const { data: rules, isLoading } = useQuery({ queryKey: ['alert-rules'], queryFn: api.getAlertRules });

  const deleteMut = useMutation({
    mutationFn: (id: string) => api.deleteAlertRule(id),
    onSuccess: () => { queryClient.invalidateQueries({ queryKey: ['alert-rules'] }); toast.success('Rule deleted'); },
    onError: (e) => toast.error(String(e)),
  });

  const toggleMut = useMutation({
    mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) => api.updateAlertRule(id, { enabled }),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['alert-rules'] }),
    onError: (e) => toast.error(String(e)),
  });

  return (
    <Card title="Alert Rules" actions={<Button size="small" onClick={() => setShowAdd(true)}><MdiIcon path={mdiPlus} size={14} /> Add Rule</Button>}>
      {isLoading ? <SkeletonTable cols={7} rows={4} /> : !rules?.length ? (
        <EmptyState icon={<MdiIcon path={mdiBellOutline} size={32} />} title="No alert rules" description="Create a rule to get notified about network events." />
      ) : (
        <div className={styles.tableWrap}>
          <table className={styles.table}>
            <thead>
              <tr>
                <th>Name</th>
                <th>Event</th>
                <th>Channel</th>
                <th>Threshold</th>
                <th>Cooldown</th>
                <th>Enabled</th>
                <th style={{ width: 72 }} />
              </tr>
            </thead>
            <tbody>
              {rules.map((r) => (
                <tr key={r.id}>
                  <td>{r.name}</td>
                  <td>{r.eventType}</td>
                  <td>{r.channel}</td>
                  <td>{formatThreshold(r.eventType, r.threshold)}</td>
                  <td>{r.cooldownMinutes}m</td>
                  <td>
                    <button
                      className={`${styles.toggle} ${r.enabled ? styles.toggleOn : ''}`}
                      onClick={() => toggleMut.mutate({ id: r.id, enabled: !r.enabled })}
                      aria-label={r.enabled ? 'Disable' : 'Enable'}
                    />
                  </td>
                  <td>
                    <div className={styles.rowActions}>
                      <button className={styles.editBtn} onClick={() => setEditing(r)} title="Edit">
                        <MdiIcon path={mdiPencil} size={16} />
                      </button>
                      <button className={styles.deleteBtn} onClick={() => deleteMut.mutate(r.id)} title="Delete">
                        <MdiIcon path={mdiDelete} size={16} />
                      </button>
                    </div>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}

      {showAdd && <RuleModal onClose={() => setShowAdd(false)} />}
      {editing && <RuleModal rule={editing} onClose={() => setEditing(null)} />}
    </Card>
  );
}

const EMPTY_RULE: AlertRuleCreateDto = { name: '', eventType: 'DeviceOffline', channel: 'Email', cooldownMinutes: 15 };

function RuleModal({ rule, onClose }: { rule?: AlertRuleDto; onClose: () => void }) {
  const queryClient = useQueryClient();
  const toast = useToast();
  const [form, setForm] = useState<AlertRuleCreateDto>(() => rule
    ? { name: rule.name, eventType: rule.eventType, channel: rule.channel, threshold: rule.threshold ?? undefined, cooldownMinutes: rule.cooldownMinutes }
    : EMPTY_RULE);

  const saveMut = useMutation({
    mutationFn: (dto: AlertRuleCreateDto) => rule
      ? api.updateAlertRule(rule.id, { ...dto, clearThreshold: dto.threshold === undefined })
      : api.createAlertRule(dto),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['alert-rules'] });
      toast.success(rule ? 'Rule updated' : 'Rule created');
      onClose();
    },
    onError: (e) => toast.error(String(e)),
  });

  const handleSubmit = () => {
    if (!form.name.trim()) return;
    saveMut.mutate({ ...form, name: form.name.trim() });
  };

  return (
    <Modal open onClose={onClose} title={rule ? 'Edit Alert Rule' : 'Add Alert Rule'} footer={
      <div className={styles.formActions}>
        <Button variant="secondary" onClick={onClose}>Cancel</Button>
        <Button onClick={handleSubmit} disabled={saveMut.isPending || !form.name.trim()}>
          {saveMut.isPending ? 'Saving...' : rule ? 'Save' : 'Create'}
        </Button>
      </div>
    }>
      <div className={styles.form}>
        <Input label="Name" value={form.name} onChange={(e) => setForm(f => ({ ...f, name: e.target.value }))} placeholder="e.g. Router offline alert" />
        <Select label="Event Type" value={form.eventType} onChange={(e) => {
          const eventType = e.target.value;
          setForm(f => ({ ...f, eventType, threshold: eventType === 'IdsIncident' ? 2 : undefined }));
        }}>
          {EVENT_TYPES.map(t => <option key={t} value={t}>{t}</option>)}
        </Select>
        <Select label="Channel" value={form.channel} onChange={(e) => setForm(f => ({ ...f, channel: e.target.value }))}>
          {CHANNELS.map(c => <option key={c} value={c}>{c}</option>)}
        </Select>
        {form.eventType === 'IdsIncident' ? (
          <Select label="Minimum severity" value={form.threshold ?? 2} onChange={(e) => setForm(f => ({ ...f, threshold: Number(e.target.value) }))}>
            {IDS_SEVERITY_LEVELS.map(l => <option key={l.value} value={l.value}>{l.label}</option>)}
          </Select>
        ) : (
          <Input label="Threshold (optional)" type="number" value={form.threshold ?? ''} onChange={(e) => setForm(f => ({ ...f, threshold: e.target.value ? Number(e.target.value) : undefined }))} placeholder="e.g. 90" />
        )}
        <Input label="Cooldown (minutes)" type="number" value={form.cooldownMinutes ?? 15} onChange={(e) => setForm(f => ({ ...f, cooldownMinutes: Number(e.target.value) || 15 }))} />
      </div>
    </Modal>
  );
}

/* ────────────────── Channel Settings ────────────────── */

function ChannelSettingsSection() {
  const queryClient = useQueryClient();
  const toast = useToast();
  const { data: settings, isLoading } = useQuery({ queryKey: ['alert-settings'], queryFn: api.getAlertSettings });
  const [local, setLocal] = useState<Record<string, string>>({});
  const [expanded, setExpanded] = useState<string | null>(null);

  const merged = { ...settings, ...local };
  const set = (key: string, val: string) => setLocal(prev => ({ ...prev, [key]: val }));

  const saveMut = useMutation({
    mutationFn: () => api.updateAlertSettings(merged),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['alert-settings'] });
      setLocal({});
      toast.success('Channel settings saved');
    },
    onError: (e) => toast.error(String(e)),
  });

  const testMut = useMutation({
    mutationFn: (channel: string) => api.testAlert(channel),
    onSuccess: (d) => toast.success(d.message),
    onError: (e) => toast.error(String(e)),
  });

  const toggle = (ch: string) => setExpanded(expanded === ch ? null : ch);

  if (isLoading) return <SkeletonChart height={120} />;

  return (
    <Card title="Channel Settings">
      {/* Email */}
      <div className={styles.channelSection}>
        <div className={styles.channelHeader} onClick={() => toggle('email')}>
          <span className={styles.channelTitle}><MdiIcon path={mdiEmail} size={16} /> Email (SMTP)</span>
          <MdiIcon path={expanded === 'email' ? mdiChevronDown : mdiChevronRight} size={16} />
        </div>
        {expanded === 'email' && (
          <div className={styles.channelBody}>
            <Input label="SMTP Host" value={merged['alert.smtp.host'] ?? ''} onChange={e => set('alert.smtp.host', e.target.value)} />
            <Input label="SMTP Port" type="number" value={merged['alert.smtp.port'] ?? ''} onChange={e => set('alert.smtp.port', e.target.value)} />
            <Input label="Username" value={merged['alert.smtp.username'] ?? ''} onChange={e => set('alert.smtp.username', e.target.value)} />
            <Input label="Password" type="password" value={merged['alert.smtp.password'] ?? ''} onChange={e => set('alert.smtp.password', e.target.value)} />
            <Input label="From Address" value={merged['alert.smtp.from'] ?? ''} onChange={e => set('alert.smtp.from', e.target.value)} />
            <label className={styles.checkboxRow}>
              <input type="checkbox" checked={merged['alert.smtp.ssl'] === 'true'} onChange={e => set('alert.smtp.ssl', e.target.checked ? 'true' : 'false')} />
              SSL / TLS
            </label>
            <Input label="Recipient (To)" value={merged['alert.email.to'] ?? ''} onChange={e => set('alert.email.to', e.target.value)} />
            <div className={styles.channelActions}>
              <Button size="small" onClick={() => saveMut.mutate()} disabled={saveMut.isPending}>Save</Button>
              <Button size="small" variant="secondary" onClick={() => testMut.mutate('Email')} disabled={testMut.isPending}>Test</Button>
            </div>
          </div>
        )}
      </div>

      {/* Webhook */}
      <div className={styles.channelSection}>
        <div className={styles.channelHeader} onClick={() => toggle('webhook')}>
          <span className={styles.channelTitle}><MdiIcon path={mdiWebhook} size={16} /> Webhook</span>
          <MdiIcon path={expanded === 'webhook' ? mdiChevronDown : mdiChevronRight} size={16} />
        </div>
        {expanded === 'webhook' && (
          <div className={styles.channelBody}>
            <Input label="Webhook URL" value={merged['alert.webhook.url'] ?? ''} onChange={e => set('alert.webhook.url', e.target.value)} placeholder="https://..." />
            <div className={styles.channelActions}>
              <Button size="small" onClick={() => saveMut.mutate()} disabled={saveMut.isPending}>Save</Button>
              <Button size="small" variant="secondary" onClick={() => testMut.mutate('Webhook')} disabled={testMut.isPending}>Test</Button>
            </div>
          </div>
        )}
      </div>

      {/* Telegram */}
      <div className={styles.channelSection}>
        <div className={styles.channelHeader} onClick={() => toggle('telegram')}>
          <span className={styles.channelTitle}><MdiIcon path={mdiSend} size={16} /> Telegram</span>
          <MdiIcon path={expanded === 'telegram' ? mdiChevronDown : mdiChevronRight} size={16} />
        </div>
        {expanded === 'telegram' && (
          <div className={styles.channelBody}>
            <Input label="Bot Token" value={merged['alert.telegram.botToken'] ?? ''} onChange={e => set('alert.telegram.botToken', e.target.value)} />
            <Input label="Chat ID" value={merged['alert.telegram.chatId'] ?? ''} onChange={e => set('alert.telegram.chatId', e.target.value)} />
            <div className={styles.channelActions}>
              <Button size="small" onClick={() => saveMut.mutate()} disabled={saveMut.isPending}>Save</Button>
              <Button size="small" variant="secondary" onClick={() => testMut.mutate('Telegram')} disabled={testMut.isPending}>Test</Button>
            </div>
          </div>
        )}
      </div>
    </Card>
  );
}

/* ────────────────── Notification History ────────────────── */

function NotificationHistorySection() {
  const { data: notifications, isLoading } = useQuery({ queryKey: ['alert-notifications'], queryFn: () => api.getAlertNotifications(50) });

  return (
    <Card title="Notification History">
      {isLoading ? <SkeletonTable cols={6} rows={5} /> : !notifications?.length ? (
        <EmptyState icon={<MdiIcon path={mdiBellOutline} size={32} />} title="No notifications" description="Notifications will appear here when alert rules fire." />
      ) : (
        <div className={styles.tableWrap}>
          <table className={styles.table}>
            <thead>
              <tr>
                <th>Event</th>
                <th>Channel</th>
                <th>Message</th>
                <th>Status</th>
                <th>Error</th>
                <th>Time</th>
              </tr>
            </thead>
            <tbody>
              {notifications.map((n) => (
                <tr key={n.id}>
                  <td>{n.eventType}</td>
                  <td>{n.channel}</td>
                  <td><span className={styles.truncated} title={n.message}>{n.message}</span></td>
                  <td><span className={n.delivered ? styles.delivered : styles.failed}>{n.delivered ? 'Delivered' : 'Failed'}</span></td>
                  <td><span className={styles.truncated} title={n.error ?? ''}>{n.error ?? '—'}</span></td>
                  <td>{new Date(n.createdAt).toLocaleString()}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </Card>
  );
}
