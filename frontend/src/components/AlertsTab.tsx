import { useState } from 'react';
import { Link } from 'react-router';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { api, ApiError, errorMessage, type AlertRuleCreateDto, type AlertNotificationDto, type AlertRuleDto, type MonitoringThresholds, type Pair } from '../api';
import { Card, Button, Input, Select, Modal, EmptyState, SkeletonTable, SkeletonChart, Toggle, IconButton, NumberStepper, ConfirmModal, LoadError, Notice } from './ui';
import { MdiIcon } from './MdiIcon';
import { mdiPlus, mdiDelete, mdiPencil, mdiEmail, mdiWebhook, mdiSend, mdiBellOutline } from '@mdi/js';
import { MaintenanceCard } from './Maintenance';
import { LatencyTargetsCard } from './LatencyTargets';
import { useToast } from '../hooks/useToast';
import styles from './AlertsTab.module.css';
import { DocsLink } from './DocsLink';
import { PushServiceChannels } from './PushServiceChannels';
import { PUSH_CHANNELS, channelLabel, pushSectionOf, fieldId, selectMask } from './pushChannels';
import { ChannelHeader } from './ChannelHeader';

/** The backend's ALERT_EVENT_TYPES, grouped with readable labels. */
const EVENT_GROUPS: { label: string; types: [string, string][] }[] = [
  { label: 'Devices', types: [['DeviceOffline', 'Device offline'], ['DeviceOnline', 'Device online'], ['HighCpu', 'High CPU'], ['HighMemory', 'High memory'], ['TlsCertificateChanged', 'TLS certificate changed'], ['FirmwareAvailable', 'Firmware available']] },
  { label: 'Hardware & ports', types: [['HardwareHealth', 'Hardware health'], ['PoeFault', 'PoE fault'], ['OpticsOutOfRange', 'Optics out of range'], ['InterfaceErrors', 'Interface errors'], ['LinkFlap', 'Unstable link'], ['LinkSpeedDrop', 'Slower link speed']] },
  { label: 'VPN & routing', types: [['VpnPeerDown', 'VPN peer down'], ['RoutingPeerDown', 'Routing peer down']] },
  { label: 'Latency', types: [['HighLatency', 'High latency'], ['LatencyTimeout', 'Latency timeout'], ['InternetDown', 'Internet down']] },
  { label: 'Network', types: [['DuplicateIp', 'Duplicate IP address'], ['RogueDhcp', 'Unknown DHCP server']] },
  { label: 'Clients', types: [['NewClient', 'New client'], ['UploadAnomaly', 'Unusual upload']] },
  { label: 'Watchdog', types: [['WatchdogDnsChanged', 'Watchdog DNS changed'], ['WatchdogLatencyChanged', 'Watchdog latency changed'], ['WatchdogUnreachable', 'Watchdog unreachable'], ['WatchdogRecovered', 'Watchdog recovered']] },
  { label: 'Security', types: [['IdsIncident', 'IDS incident']] },
  { label: 'MikroNet', types: [['AppUpdateAvailable', 'MikroNet update available']] },
];

/** Device insight alerts use the threshold as a minimum severity (warning = 1, critical = 2). */
const INSIGHT_SEVERITY_LEVELS = [
  { value: 1, label: 'Warning and above' },
  { value: 2, label: 'Critical only' },
];
const SEVERITY_EVENTS = ['HardwareHealth', 'OpticsOutOfRange', 'InterfaceErrors', 'LinkFlap'];
const NO_THRESHOLD_EVENTS = ['PoeFault', 'VpnPeerDown', 'RoutingPeerDown', 'TlsCertificateChanged', 'LatencyTimeout', 'InternetDown', 'NewClient', 'DuplicateIp', 'RogueDhcp', 'LinkSpeedDrop', 'AppUpdateAvailable'];
const RECOVERY_EVENTS = ['HardwareHealth', 'PoeFault', 'OpticsOutOfRange', 'VpnPeerDown', 'RoutingPeerDown', 'InternetDown', 'InterfaceErrors', 'LinkFlap', 'DuplicateIp', 'RogueDhcp', 'LinkSpeedDrop'];
/** Sent once by themselves, so a cooldown means nothing. */
const ONCE_EVENTS = ['AppUpdateAvailable'];
/** What each network alert reacts to, shown under the event type when adding a rule. */
const EVENT_HINTS: Record<string, string> = {
  InterfaceErrors: 'Errors per port in the last hour, judged by the Monitoring Thresholds above.',
  LinkFlap: 'A port that keeps going down, judged by the Monitoring Thresholds above.',
  LinkSpeedDrop: 'A port that runs slower than usual for 15 minutes, for example at 100 Mbps instead of 1 Gbps. A PC whose network card slows down for Wake-on-LAN while it sleeps causes this too.',
  DuplicateIp: 'Two devices answer for the same IP address. Checked on routers.',
  RogueDhcp: "A DHCP server the router doesn't know. Needs DHCP alerts set up on the router.",
  UploadAnomaly: 'A client uploads at least 10× its usual amount per hour. Uploads under 100 MB an hour are never checked.',
  AppUpdateAvailable: 'Sent once for each new MikroNet release. Needs update checks, under Settings → General.',
};
const CHANNELS = ['Email', 'Webhook', 'Telegram', ...PUSH_CHANNELS] as const;

/** IDS incidents use the threshold as a minimum severity (IdsSeverity on the backend). */
const IDS_SEVERITY_LEVELS = [
  { value: 1, label: 'Info and above' },
  { value: 2, label: 'Warning and above' },
  { value: 3, label: 'Critical only' },
];

/** Readable name of each event type, for the rules and the history. */
const EVENT_LABELS: Record<string, string> = Object.fromEntries(EVENT_GROUPS.flatMap(g => g.types));
/** Smallest upload (MB per hour) the unusual-upload check looks at. */
const UPLOAD_FLOOR_MB = 100;

/** Label and placeholder of the threshold field of events with a measured level. */
const THRESHOLD_LABELS: Record<string, [string, string]> = {
  HighLatency: ['Threshold in ms (default 100)', '100'],
  UploadAnomaly: ['Minimum upload in MB per hour (default 1000)', '1000'],
};

function formatThreshold(eventType: string, threshold: number | null): string {
  if (threshold === null) return '—';
  if (eventType === 'UploadAnomaly') return `${threshold} MB`;
  if (eventType === 'IdsIncident') return IDS_SEVERITY_LEVELS.find(l => l.value === threshold)?.label ?? String(threshold);
  if (SEVERITY_EVENTS.includes(eventType)) return INSIGHT_SEVERITY_LEVELS.find(l => l.value === threshold)?.label ?? String(threshold);
  return String(threshold);
}

export function AlertsTab() {
  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 24 }}>
      <MonitoringThresholdsCard />
      <LatencyTargetsCard />
      <AlertRulesSection />
      <ChannelSettingsSection />
      <MaintenanceCard />
      <NotificationHistorySection />
    </div>
  );
}

/* ────────────────── Monitoring Thresholds ────────────────── */

const DEFAULT_THRESHOLDS: MonitoringThresholds = {
  cpuTemp: { warn: 70, crit: 85 },
  boardTemp: { warn: 65, crit: 80 },
  sfpTemp: { warn: 70, crit: 80 },
  rxPowerDbm: { warn: -20, crit: -25 },
  errorsPerHour: { warn: 10, crit: 1000 },
  flapsPerHour: { warn: 3, crit: 10 },
  wireguardDownAfterSeconds: 180,
};

type PairKey = Exclude<keyof MonitoringThresholds, 'wireguardDownAfterSeconds'>;

const THRESHOLD_ROWS: { group: string; rows: { key: PairKey; label: string; unit: string; lower?: boolean }[] }[] = [
  { group: 'Hardware', rows: [
    { key: 'cpuTemp', label: 'CPU temperature', unit: '°C' },
    { key: 'boardTemp', label: 'Board temperature', unit: '°C' },
    { key: 'sfpTemp', label: 'SFP / module temperature', unit: '°C' },
  ] },
  { group: 'Optics', rows: [{ key: 'rxPowerDbm', label: 'RX power below', unit: 'dBm', lower: true }] },
  { group: 'Ports', rows: [
    { key: 'errorsPerHour', label: 'Errors per hour', unit: '' },
    { key: 'flapsPerHour', label: 'Link flaps per hour', unit: '' },
  ] },
];

function validateThresholds(t: MonitoringThresholds): string | null {
  for (const g of THRESHOLD_ROWS) {
    for (const r of g.rows) {
      const p: Pair = t[r.key];
      if (!Number.isFinite(p.warn) || !Number.isFinite(p.crit)) return `${r.label}: enter a number.`;
      if (r.lower ? p.crit >= p.warn : p.crit <= p.warn) return `${r.label}: ${r.lower ? 'Critical must be lower than warning.' : 'Critical must be higher than warning.'}`;
    }
  }
  if (t.wireguardDownAfterSeconds < 120 || t.wireguardDownAfterSeconds > 3600) return 'WireGuard: enter between 120 and 3600 seconds.';
  return null;
}

function MonitoringThresholdsCard() {
  const queryClient = useQueryClient();
  const toast = useToast();
  const { data } = useQuery({ queryKey: ['monitoring-thresholds'], queryFn: api.getMonitoringThresholds });
  const [draft, setDraft] = useState<MonitoringThresholds | null>(null);
  const current = draft ?? data ?? null;
  const error = current ? validateThresholds(current) : null;
  const changed = draft !== null && JSON.stringify(draft) !== JSON.stringify(data);
  const save = useMutation({
    mutationFn: (t: MonitoringThresholds) => api.updateMonitoringThresholds(t),
    onSuccess: (t) => {
      queryClient.setQueryData(['monitoring-thresholds'], t);
      setDraft(null);
      toast.success('Thresholds saved');
    },
    onError: (e) => toast.error(errorMessage(e)),
  });
  const setPair = (key: PairKey, side: keyof Pair, v: number | '') => {
    if (!current) return;
    setDraft({ ...current, [key]: { ...current[key], [side]: v === '' ? NaN : v } });
  };

  return (
    <Card title="Monitoring Thresholds" actions={<>
      <Button variant="secondary" size="small" onClick={() => setDraft(DEFAULT_THRESHOLDS)}>Reset to defaults</Button>
      <Button size="small" disabled={!changed || !!error || save.isPending} onClick={() => current && save.mutate(current)}>Save thresholds</Button>
    </>}>
      {!current ? <SkeletonChart height={160} /> : (
        <div className={styles.thresholds}>
          <p className={styles.hint}>States and alerts use these values for all RouterOS devices.</p>
          {THRESHOLD_ROWS.map(g => (
            <div key={g.group} className={styles.thresholdGroup} role="group" aria-label={g.group}>
              <div className={styles.thresholdHead}><span>{g.group}</span><span>Warning at</span><span>Critical at</span></div>
              {g.rows.map(r => (
                <div key={r.key} className={styles.thresholdRow}>
                  <span className={styles.thresholdLabel}>{r.label}</span>
                  <span className={styles.thresholdField}>
                    <NumberStepper size="small" value={Number.isFinite(current[r.key].warn) ? current[r.key].warn : ''} onChange={v => setPair(r.key, 'warn', v)} aria-label={`${r.label} warning threshold${r.unit ? `, ${r.unit}` : ''}`} />
                    {r.unit && <span className={styles.thresholdUnit}>{r.unit}</span>}
                  </span>
                  <span className={styles.thresholdField}>
                    <NumberStepper size="small" value={Number.isFinite(current[r.key].crit) ? current[r.key].crit : ''} onChange={v => setPair(r.key, 'crit', v)} aria-label={`${r.label} critical threshold${r.unit ? `, ${r.unit}` : ''}`} />
                    {r.unit && <span className={styles.thresholdUnit}>{r.unit}</span>}
                  </span>
                </div>
              ))}
              {g.group === 'Hardware' && <div className={styles.hint}>Power supply / PoE: failed, short circuit or overload → Critical (fixed)</div>}
            </div>
          ))}
          <div className={styles.thresholdGroup} role="group" aria-label="VPN">
            <div className={styles.thresholdHead}><span>VPN</span></div>
            <div className={styles.thresholdRowWide}>
              <span className={styles.thresholdLabel}>WireGuard peer counts as down after no handshake for</span>
              <span className={styles.thresholdField}>
                <NumberStepper size="small" min={120} max={3600} value={current.wireguardDownAfterSeconds} onChange={v => setDraft({ ...current, wireguardDownAfterSeconds: v === '' ? NaN : v })} aria-label="WireGuard down after, seconds" />
                <span className={styles.thresholdUnit}>s</span>
              </span>
            </div>
          </div>
          {error && <span className={styles.thresholdError} role="alert">{error}</span>}
        </div>
      )}
    </Card>
  );
}

/* ────────────────── Alert Rules ────────────────── */

function AlertRulesSection() {
  const queryClient = useQueryClient();
  const toast = useToast();
  const [showAdd, setShowAdd] = useState(false);
  const [editing, setEditing] = useState<AlertRuleDto | null>(null);
  const [deleting, setDeleting] = useState<AlertRuleDto | null>(null);

  const { data: rules, isLoading, error, refetch } = useQuery({ queryKey: ['alert-rules'], queryFn: api.getAlertRules });

  const deleteMut = useMutation({
    mutationFn: (id: string) => api.deleteAlertRule(id),
    onSuccess: () => { queryClient.invalidateQueries({ queryKey: ['alert-rules'] }); setDeleting(null); toast.success('Rule deleted'); },
    onError: (e) => toast.error(errorMessage(e)),
  });

  const toggleMut = useMutation({
    mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) => api.updateAlertRule(id, { enabled }),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['alert-rules'] }),
    onError: (e) => toast.error(errorMessage(e)),
  });

  return (
    <Card title="Alert Rules" actions={<><DocsLink page="alerts.md#2-rules" topic="alert rules" /><Button size="small" onClick={() => setShowAdd(true)}><MdiIcon path={mdiPlus} size={14} /> Add Rule</Button></>}>
      {isLoading ? <SkeletonTable cols={7} rows={4} /> : error && !rules ? (
        <LoadError what="alert rules" error={error} onRetry={() => void refetch()} />
      ) : !rules?.length ? (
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
                <th style={{ width: 72 }} aria-label="Actions" />
              </tr>
            </thead>
            <tbody>
              {rules.map((r) => (
                <tr key={r.id}>
                  <td>{r.name}</td>
                  <td>{EVENT_LABELS[r.eventType] ?? r.eventType}</td>
                  <td>{channelLabel(r.channel)}</td>
                  <td>{formatThreshold(r.eventType, r.threshold)}</td>
                  <td>{ONCE_EVENTS.includes(r.eventType) ? '—' : `${r.cooldownMinutes}m`}</td>
                  <td>
                    <Toggle
                      checked={r.enabled}
                      onChange={(enabled) => toggleMut.mutate({ id: r.id, enabled })}
                      aria-label={r.enabled ? 'Disable' : 'Enable'}
                    />
                  </td>
                  <td>
                    <div className={styles.rowActions}>
                      <IconButton icon={mdiPencil} label="Edit" onClick={() => setEditing(r)} />
                      <IconButton icon={mdiDelete} label={`Delete ${r.name}`} danger onClick={() => setDeleting(r)} />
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
      <ConfirmModal
        open={deleting !== null}
        title={`Delete ${deleting?.name ?? 'rule'}?`}
        confirmLabel="Delete rule"
        pending={deleteMut.isPending}
        onConfirm={() => deleting && deleteMut.mutate(deleting.id)}
        onClose={() => setDeleting(null)}
      >
        You won&apos;t get {channelLabel(deleting?.channel ?? '')} alerts from this rule any more. To silence it for a while, turn it off instead.
      </ConfirmModal>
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
    onError: (e) => toast.error(errorMessage(e)),
  });

  const eventHint = [EVENT_HINTS[form.eventType], RECOVERY_EVENTS.includes(form.eventType) ? "You'll also get a message when it recovers." : ''].filter(Boolean).join(' ');
  const thresholdError = form.eventType === 'UploadAnomaly' && form.threshold !== undefined && form.threshold < UPLOAD_FLOOR_MB
    ? `Enter ${UPLOAD_FLOOR_MB} MB or more. Smaller uploads aren't checked.`
    : undefined;

  const handleSubmit = () => {
    if (!form.name.trim() || thresholdError) return;
    saveMut.mutate({ ...form, name: form.name.trim() });
  };

  return (
    <Modal open onClose={onClose} title={rule ? 'Edit Alert Rule' : 'Add Alert Rule'} footer={
      <div className={styles.formActions}>
        <Button variant="secondary" onClick={onClose}>Cancel</Button>
        <Button onClick={handleSubmit} disabled={saveMut.isPending || !form.name.trim() || !!thresholdError}>
          {saveMut.isPending ? 'Saving...' : rule ? 'Save' : 'Create'}
        </Button>
      </div>
    }>
      <div className={styles.form}>
        <Input label="Name" value={form.name} maxLength={200} onChange={(e) => setForm(f => ({ ...f, name: e.target.value }))} placeholder="e.g. Router offline alert" />
        <Select label="Event Type" aria-describedby={eventHint ? 'rule-event-hint' : undefined} value={form.eventType} onChange={(e) => {
          const eventType = e.target.value;
          setForm(f => ({ ...f, eventType, threshold: eventType === 'IdsIncident' ? 2 : SEVERITY_EVENTS.includes(eventType) ? 1 : undefined }));
        }}>
          {EVENT_GROUPS.map(g => (
            <optgroup key={g.label} label={g.label}>
              {g.types.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
            </optgroup>
          ))}
        </Select>
        {eventHint && <span id="rule-event-hint" className={styles.hint}>{eventHint}</span>}
        <Select label="Channel" value={form.channel} onChange={(e) => setForm(f => ({ ...f, channel: e.target.value }))}>
          {CHANNELS.map(c => <option key={c} value={c}>{channelLabel(c)}</option>)}
        </Select>
        {form.eventType === 'IdsIncident' ? (
          <Select label="Minimum severity" value={form.threshold ?? 2} onChange={(e) => setForm(f => ({ ...f, threshold: Number(e.target.value) }))}>
            {IDS_SEVERITY_LEVELS.map(l => <option key={l.value} value={l.value}>{l.label}</option>)}
          </Select>
        ) : SEVERITY_EVENTS.includes(form.eventType) ? (
          <Select label="Minimum severity" value={form.threshold ?? 1} onChange={(e) => setForm(f => ({ ...f, threshold: Number(e.target.value) }))}>
            {INSIGHT_SEVERITY_LEVELS.map(l => <option key={l.value} value={l.value}>{l.label}</option>)}
          </Select>
        ) : NO_THRESHOLD_EVENTS.includes(form.eventType) ? null : (
          <Input label={THRESHOLD_LABELS[form.eventType]?.[0] ?? 'Threshold (optional)'} type="number" min={form.eventType === 'UploadAnomaly' ? UPLOAD_FLOOR_MB : undefined} error={thresholdError} value={form.threshold ?? ''} onChange={(e) => setForm(f => ({ ...f, threshold: e.target.value ? Number(e.target.value) : undefined }))} placeholder={THRESHOLD_LABELS[form.eventType]?.[1] ?? 'e.g. 90'} />
        )}
        {!ONCE_EVENTS.includes(form.eventType) && (
          <Input label="Cooldown (minutes)" type="number" value={form.cooldownMinutes ?? 15} onChange={(e) => setForm(f => ({ ...f, cooldownMinutes: Number(e.target.value) || 15 }))} />
        )}
      </div>
    </Modal>
  );
}

/* ────────────────── Channel Settings ────────────────── */

const SMTP_PASSWORD = 'alert.smtp.password';
const PUBLIC_URL = 'alert.publicUrl';

function ChannelSettingsSection() {
  const queryClient = useQueryClient();
  const toast = useToast();
  const { data: settings, isLoading, error, refetch } = useQuery({ queryKey: ['alert-settings'], queryFn: api.getAlertSettings });
  const { data: rules, isLoading: rulesLoading } = useQuery({ queryKey: ['alert-rules'], queryFn: api.getAlertRules });
  const [local, setLocal] = useState<Record<string, string>>({});
  const [expanded, setExpanded] = useState<string | null>(null);

  const merged = { ...settings, ...local };
  const [passwordError, setPasswordError] = useState<string>();
  const [pushError, setPushError] = useState<{ field: string; message: string }>();
  const set = (key: string, val: string) => {
    if (key === SMTP_PASSWORD) setPasswordError(undefined);
    if (key === pushError?.field) setPushError(undefined);
    setLocal(prev => ({ ...prev, [key]: val }));
  };

  const saveMut = useMutation({
    mutationFn: () => api.updateAlertSettings(merged),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['alert-settings'] });
      setLocal({});
      setPasswordError(undefined);
      setPushError(undefined);
      toast.success('Channel settings saved');
    },
    onError: (e) => {
      if (e instanceof ApiError && e.field === SMTP_PASSWORD) {
        setPasswordError(e.message);
        setExpanded('email');
        setTimeout(() => document.getElementById('smtp-password')?.focus(), 0);
      } else if (e instanceof ApiError && e.field && pushSectionOf(e.field)) {
        const field = e.field;
        setPushError({ field, message: e.message });
        setExpanded(pushSectionOf(field) ?? null);
        setTimeout(() => document.getElementById(fieldId(field))?.focus(), 0);
      } else toast.error(errorMessage(e));
    },
  });

  const testMut = useMutation({
    mutationFn: (channel: string) => api.testAlert(channel),
    onSuccess: (d) => toast.success(d.message),
    onError: (e) => toast.error(errorMessage(e)),
  });

  const toggle = (ch: string) => setExpanded(expanded === ch ? null : ch);
  // Before alert.smtp.encryption, alert.smtp.ssl chose between STARTTLS (the default) and none
  const smtpEncryption = merged['alert.smtp.encryption'] || (merged['alert.smtp.ssl'] === 'false' ? 'none' : 'starttls');

  const messagesWithoutLink = !!settings && !settings[PUBLIC_URL]?.trim() && !!rules?.some(r => r.enabled);
  const addAddress = () => {
    // Most likely the address the alerts should link to, too
    if (!merged[PUBLIC_URL]?.trim()) set(PUBLIC_URL, window.location.origin);
    setExpanded('link');
    setTimeout(() => document.getElementById(fieldId(PUBLIC_URL))?.focus(), 0);
  };

  if (isLoading || rulesLoading) return <Card title="Channel Settings"><SkeletonChart height={120} /></Card>;
  // Blank fields would look like channels that aren't set up
  if (error && !settings) return <Card title="Channel Settings"><LoadError what="the channel settings" error={error} onRetry={() => void refetch()} /></Card>;

  return (
    <Card title="Channel Settings" actions={<DocsLink page="alerts.md#1-channels" topic="alert channels" />}>
      {messagesWithoutLink && (
        <Notice
          className={styles.linkNotice}
          title="Alert messages have no link"
          actions={<Button size="small" variant="secondary" onClick={addAddress}>Add address</Button>}
        >
          Enter the address you open MikroNet at, so each message can link to its incident, problem or device.
        </Notice>
      )}
      {/* Email */}
      <div className={styles.channelSection}>
        <ChannelHeader icon={mdiEmail} title="Email (SMTP)" expanded={expanded === 'email'} onToggle={() => toggle('email')} />
        {expanded === 'email' && (
          <div className={styles.channelBody}>
            <Input label="SMTP Host" value={merged['alert.smtp.host'] ?? ''} onChange={e => set('alert.smtp.host', e.target.value)} />
            <Select label="Encryption" value={smtpEncryption} onChange={e => {
              set('alert.smtp.encryption', e.target.value);
              // A port that was the other mode's default follows the mode
              if (['465', '587'].includes(merged['alert.smtp.port'] ?? '')) set('alert.smtp.port', '');
            }}>
              <option value="starttls">STARTTLS (usually port 587)</option>
              <option value="tls">TLS (usually port 465)</option>
              <option value="none">None (unencrypted)</option>
            </Select>
            {smtpEncryption === 'none' && <span className={styles.hint}>The mail and the SMTP password travel unencrypted. Use this only for a relay on a trusted network.</span>}
            <Input
              label="SMTP Port"
              type="number"
              placeholder={smtpEncryption === 'tls' ? '465' : '587'}
              value={merged['alert.smtp.port'] ?? ''}
              onChange={e => set('alert.smtp.port', e.target.value)}
            />
            <Input label="Username" value={merged['alert.smtp.username'] ?? ''} onChange={e => set('alert.smtp.username', e.target.value)} />
            <Input id="smtp-password" label="Password" type="password" autoComplete="new-password" error={passwordError} onFocus={selectMask} value={merged[SMTP_PASSWORD] ?? ''} onChange={e => set('alert.smtp.password', e.target.value)} />
            <Input label="From Address" value={merged['alert.smtp.from'] ?? ''} onChange={e => set('alert.smtp.from', e.target.value)} />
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
        <ChannelHeader icon={mdiWebhook} title="Webhook" expanded={expanded === 'webhook'} onToggle={() => toggle('webhook')} />
        {expanded === 'webhook' && (
          <div className={styles.channelBody}>
            <Input label="Webhook URL" onFocus={selectMask} value={merged['alert.webhook.url'] ?? ''} onChange={e => set('alert.webhook.url', e.target.value)} placeholder="https://..." />
            <div className={styles.channelActions}>
              <Button size="small" onClick={() => saveMut.mutate()} disabled={saveMut.isPending}>Save</Button>
              <Button size="small" variant="secondary" onClick={() => testMut.mutate('Webhook')} disabled={testMut.isPending}>Test</Button>
            </div>
          </div>
        )}
      </div>

      {/* Telegram */}
      <div className={styles.channelSection}>
        <ChannelHeader icon={mdiSend} title="Telegram" expanded={expanded === 'telegram'} onToggle={() => toggle('telegram')} />
        {expanded === 'telegram' && (
          <div className={styles.channelBody}>
            <Input label="Bot Token" onFocus={selectMask} value={merged['alert.telegram.botToken'] ?? ''} onChange={e => set('alert.telegram.botToken', e.target.value)} />
            <Input label="Chat ID" value={merged['alert.telegram.chatId'] ?? ''} onChange={e => set('alert.telegram.chatId', e.target.value)} />
            <div className={styles.channelActions}>
              <Button size="small" onClick={() => saveMut.mutate()} disabled={saveMut.isPending}>Save</Button>
              <Button size="small" variant="secondary" onClick={() => testMut.mutate('Telegram')} disabled={testMut.isPending}>Test</Button>
            </div>
          </div>
        )}
      </div>

      <PushServiceChannels
        values={merged}
        set={set}
        expanded={expanded}
        toggle={toggle}
        onSave={() => saveMut.mutate()}
        onTest={(c) => testMut.mutate(c)}
        saving={saveMut.isPending}
        testing={testMut.isPending}
        fieldError={pushError}
      />
    </Card>
  );
}

function DeliveryStatus({ n }: { n: AlertNotificationDto }) {
  if (n.delivered) {
    // Told apart from on-time ones: the message reached its reader after the fact
    const late = n.deliveredAt !== null && Date.parse(n.deliveredAt) - Date.parse(n.createdAt) > 120_000;
    return <span className={styles.delivered} title={n.deliveredAt ? `Delivered ${new Date(n.deliveredAt).toLocaleString()}` : undefined}>{late ? 'Delivered late' : 'Delivered'}</span>;
  }
  if (n.nextAttemptAt) {
    return <span className={styles.retrying} title={`Next try ${new Date(n.nextAttemptAt).toLocaleTimeString()}`}>{n.attempts > 0 ? `Retrying (${n.attempts} failed)` : 'Sending'}</span>;
  }
  return <span className={styles.failed}>Failed</span>;
}

/* ────────────────── Notification History ────────────────── */

function NotificationHistorySection() {
  const { data: notifications, isLoading, error, refetch } = useQuery({ queryKey: ['alert-notifications'], queryFn: () => api.getAlertNotifications(50) });

  return (
    <Card title="Notification History">
      {isLoading ? <SkeletonTable cols={6} rows={5} /> : error && !notifications ? (
        <LoadError what="notifications" error={error} onRetry={() => void refetch()} />
      ) : !notifications?.length ? (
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
                  <td>{EVENT_LABELS[n.eventType] ?? n.eventType}</td>
                  <td>{channelLabel(n.channel)}</td>
                  <td><span className={styles.truncated} title={n.message}>{n.link ? <Link to={n.link}>{n.message}</Link> : n.message}</span></td>
                  <td><DeliveryStatus n={n} /></td>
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
