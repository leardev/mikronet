import { useMemo, useState, type ReactNode } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { mdiBellOffOutline, mdiDelete, mdiPlus, mdiPencil } from '@mdi/js';
import { api, errorMessage, type ClientDto, type IdsMuteDirection, type IdsRuleDto, type IdsSeverity, type IdsSuppressionDto, type IdsSuppressionSaveDto } from '../../api';
import { Card, Button, Modal, EmptyState, SkeletonTable, SegmentedControl, IconButton, Input, Toggle, Select, LoadError } from '../../components/ui';
import { FilterCombobox, type FilterComboboxOption } from '../../components/FilterCombobox';
import { ClientIcon, useClientDirectory, clientDisplayName } from '../../components/ClientIcon';
import { MdiIcon } from '../../components/MdiIcon';
import { useToast } from '../../hooks/useToast';
import styles from '../SecurityPage.module.css';
import { SEVERITY_META, MUTE_DURATIONS, formatDateTime, useUndo } from './shared';

const MUTE_PROTOCOLS = ['TCP', 'UDP', 'ICMP', 'GRE', 'ESP'];

const PORT_SPEC = /^\s*\d{1,5}(\s*-\s*\d{1,5})?(\s*,\s*\d{1,5}(\s*-\s*\d{1,5})?)*\s*,?\s*$/;

function portSpecError(spec: string): string | undefined {
  if (!spec.trim()) return undefined;
  if (!PORT_SPEC.test(spec)) return 'Ports and ranges, e.g. 22, 80, 6000-6100';
  for (const part of spec.split(',').filter(p => p.trim())) {
    const [from, to = from] = part.split('-').map(p => Number(p.trim()));
    if (from > 65535 || to > 65535 || from > to) return `${part.trim()} is not a valid port or range`;
  }
  return undefined;
}

const MAC = /^([0-9a-f]{2}:){5}[0-9a-f]{2}$/i;

const splitList = (list: string) => list.split(',').map(p => p.trim()).filter(Boolean);

/** The address as 8 (IPv4) or 32 (IPv6) hex digits, so that addresses of one family sort like their text. */
function addressDigits(address: string): string | undefined {
  if (/^(0|[1-9]\d{0,2})(\.(0|[1-9]\d{0,2})){3}$/.test(address)) {
    const bytes = address.split('.').map(Number);
    return bytes.every(b => b <= 255) ? bytes.map(b => b.toString(16).padStart(2, '0')).join('') : undefined;
  }
  if (!/^[0-9a-f:.]*:[0-9a-f:.]*$/i.test(address) || !URL.canParse(`http://[${address}]`)) return undefined;
  const [head, tail = ''] = new URL(`http://[${address}]`).hostname.slice(1, -1).split('::')
    .map(part => part.split(':').filter(Boolean).map(group => group.padStart(4, '0')).join(''));
  return head + tail.padStart(32 - head.length, '0');
}

function isAddressSpec(spec: string): boolean {
  const [, first, prefix, last] = /^([^\s/-]+)(?:\/(\d{1,3})|\s*-\s*([^\s/-]+))?$/.exec(spec) ?? [];
  const from = first && addressDigits(first);
  if (!from) return false;
  if (prefix) return Number(prefix) <= from.length * 4;
  const to = last ? addressDigits(last) : from;
  return to?.length === from.length && from <= to;
}

function addressesError(list: string): string | undefined {
  const wrong = splitList(list).find(a => !isAddressSpec(a));
  return wrong && `${wrong} is not an address, a network like 10.0.0.0/24 or a range like 10.0.0.5-10.0.0.9`;
}

function toSaveDto(s: IdsSuppressionDto): IdsSuppressionSaveDto {
  return {
    name: s.name, enabled: s.enabled, ruleIds: s.ruleIds, clients: s.clients, peer: s.peer, ports: s.ports,
    sourcePorts: s.sourcePorts, protocol: s.protocol, direction: s.direction, maxSeverity: s.maxSeverity, reason: s.reason,
  };
}

function clientLabel(key: string, clientsByKey: Map<string, ClientDto>): string {
  const c = clientsByKey.get(key.toUpperCase());
  return c ? c.displayName ?? c.hostname ?? c.ipAddress ?? c.macAddress : key;
}

function trafficText(s: IdsSuppressionDto): string | null {
  const parts = [
    s.peer,
    s.ports && `dst ${s.ports}`,
    s.sourcePorts && `src ${s.sourcePorts}`,
    s.protocol,
    s.direction,
  ].filter(Boolean);
  return parts.length ? parts.join(' · ') : null;
}

function useMuteClients() {
  const { clients: list } = useClientDirectory();
  return useMemo(() => ({ list, byKey: new Map(list.map(c => [c.macAddress.toUpperCase(), c])) }), [list]);
}

export function MutesTab({ isAdmin }: { isAdmin: boolean }) {
  const queryClient = useQueryClient();
  const toast = useToast();
  const undo = useUndo();
  const { data, isLoading, dataUpdatedAt, error, refetch } = useQuery({ queryKey: ['ids', 'suppressions'], queryFn: () => api.getIdsSuppressions() });
  const { data: rules } = useQuery({ queryKey: ['ids', 'rules'], queryFn: () => api.getIdsRules(), staleTime: 60_000 });
  const clients = useMuteClients();
  const [editing, setEditing] = useState<IdsSuppressionDto | 'new' | null>(null);

  const remove = useMutation({
    mutationFn: (s: IdsSuppressionDto) => api.deleteIdsSuppression(s.id),
    onSuccess: (_result, s) => {
      void queryClient.invalidateQueries({ queryKey: ['ids'] });
      // Expiry is set in whole hours, so a restored mute may last up to an hour longer
      const hoursLeft = s.expiresAt === null ? null : Math.ceil((Date.parse(s.expiresAt) - Date.now()) / 3_600_000);
      toast.success('Mute removed', hoursLeft !== null && hoursLeft <= 0 ? undefined : {
        label: 'Undo',
        onClick: () => undo(() => api.createIdsSuppression({ ...toSaveDto(s), durationHours: hoursLeft, acknowledgeOpen: false })),
      });
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  const setEnabled = useMutation({
    mutationFn: ({ s, enabled }: { s: IdsSuppressionDto; enabled: boolean }) =>
      api.updateIdsSuppression(s.id, { ...toSaveDto(s), enabled, keepExpiry: true, acknowledgeOpen: false }),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['ids'] });
      void queryClient.invalidateQueries({ queryKey: ['ids-live'] });
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  const ruleTitle = (id: string) => rules?.find(r => r.id === id)?.title ?? id;
  const now = dataUpdatedAt;
  return (
    <Card
      title="Mutes"
      actions={isAdmin && (
        <Button size="small" onClick={() => setEditing('new')}>
          <MdiIcon path={mdiPlus} size={14} /> Add mute
        </Button>
      )}
    >
      {isLoading ? <SkeletonTable cols={7} rows={4} /> : error && !data ? (
        <LoadError what="mutes" error={error} onRetry={() => void refetch()} />
      ) : (data?.length ?? 0) === 0 ? (
        <EmptyState
          icon={<MdiIcon path={mdiBellOffOutline} size={32} />}
          title="Nothing is muted"
          description="Mute a false positive from its incident panel, or add a mute that matches rules, clients, a peer, ports, protocol or direction."
        />
      ) : (
        <div className={styles.tableWrap}>
          <table className={styles.table}>
            <thead>
              <tr>
                <th style={{ width: 48 }}>On</th>
                <th>Name</th>
                <th>Rules</th>
                <th>Clients</th>
                <th>Traffic</th>
                <th>Severity</th>
                <th>Expires</th>
                {isAdmin && <th style={{ width: 72 }} aria-label="Actions" />}
              </tr>
            </thead>
            <tbody>
              {data!.map(s => {
                const expired = s.expiresAt !== null && new Date(s.expiresAt).getTime() < now;
                const traffic = trafficText(s);
                return (
                  <tr key={s.id} className={`${styles.staticRow} ${expired || !s.enabled ? styles.ackRow : ''}`}>
                    <td>
                      <Toggle
                        checked={s.enabled}
                        disabled={!isAdmin || setEnabled.isPending}
                        aria-label={s.enabled ? 'Disable mute' : 'Enable mute'}
                        onChange={enabled => setEnabled.mutate({ s, enabled })}
                      />
                    </td>
                    <td className={styles.noteCell} title={`Created ${formatDateTime(s.createdAt)}${s.createdBy ? ` by ${s.createdBy}` : ''}`}>
                      {s.name ?? <span className={styles.muted}>Unnamed</span>}
                      {s.reason && <div className={styles.muted} title={s.reason}>{s.reason}</div>}
                    </td>
                    <td className={styles.wrapCell}>{s.ruleIds.length ? s.ruleIds.map(ruleTitle).join(', ') : <span className={styles.muted}>Any rule</span>}</td>
                    <td className={styles.wrapCell}>{s.clients.length ? s.clients.map(c => clientLabel(c, clients.byKey)).join(', ') : <span className={styles.muted}>Any</span>}</td>
                    <td className="mono">{traffic ?? <span className={styles.muted}>Any</span>}</td>
                    <td>{s.maxSeverity ? `Up to ${SEVERITY_META[s.maxSeverity].label.toLowerCase()}` : <span className={styles.muted}>All</span>}</td>
                    <td>{s.expiresAt ? (expired ? 'Expired' : formatDateTime(s.expiresAt)) : 'Never'}</td>
                    {isAdmin && (
                      <td className={styles.rowActions}>
                        <IconButton icon={mdiPencil} label="Edit mute" onClick={() => setEditing(s)} />
                        <IconButton icon={mdiDelete} label="Remove mute" danger disabled={remove.isPending} onClick={() => remove.mutate(s)} />
                      </td>
                    )}
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
      {editing && (
        <MuteEditor
          mute={editing === 'new' ? null : editing}
          rules={rules ?? []}
          clients={clients.list}
          onClose={() => setEditing(null)}
        />
      )}
    </Card>
  );
}

function Field({ label, hint, wide, children }: { label: string; hint?: string; wide?: boolean; children: ReactNode }) {
  return (
    <div className={`${styles.field} ${wide ? styles.fieldWide : ''}`}>
      <span className={styles.fieldLabel}>{label}</span>
      {children}
      {hint && <span className={styles.muted}>{hint}</span>}
    </div>
  );
}

function SelectedChips({ values, label, emptyText, onRemove }: {
  values: Set<string>;
  label: (value: string) => string;
  emptyText: string;
  onRemove: (value: string) => void;
}) {
  return (
    <div className={styles.chipList}>
      {values.size === 0 ? <span className={styles.muted}>{emptyText}</span> : [...values].map(v => (
        <button key={v} type="button" className={styles.chip} onClick={() => onRemove(v)} title="Remove">
          {label(v)} ×
        </button>
      ))}
    </div>
  );
}

function MuteEditor({ mute, rules, clients, onClose }: {
  mute: IdsSuppressionDto | null;
  rules: IdsRuleDto[];
  clients: ClientDto[];
  onClose: () => void;
}) {
  const queryClient = useQueryClient();
  const toast = useToast();
  const [name, setName] = useState(mute?.name ?? '');
  const [enabled, setEnabled] = useState(mute?.enabled ?? true);
  const [ruleIds, setRuleIds] = useState(() => new Set(mute?.ruleIds ?? []));
  const [clientKeys, setClientKeys] = useState(() => new Set(mute?.clients.filter(c => MAC.test(c)) ?? []));
  const [addresses, setAddresses] = useState(() => mute?.clients.filter(c => !MAC.test(c)).join(', ') ?? '');
  const [peer, setPeer] = useState(mute?.peer ?? '');
  const [ports, setPorts] = useState(mute?.ports ?? '');
  const [sourcePorts, setSourcePorts] = useState(mute?.sourcePorts ?? '');
  const [protocol, setProtocol] = useState(mute?.protocol ?? '');
  const [direction, setDirection] = useState<IdsMuteDirection | null>(mute?.direction ?? null);
  const [maxSeverity, setMaxSeverity] = useState<IdsSeverity | null>(mute?.maxSeverity ?? null);
  const [reason, setReason] = useState(mute?.reason ?? '');
  const [expiry, setExpiry] = useState<number | null | 'keep'>(mute ? 'keep' : null);
  const [acknowledge, setAcknowledge] = useState(true);

  const ruleOptions = useMemo(() => rules.map(r => ({ value: r.id, label: r.title, sublabel: r.source })), [rules]);
  const clientsByKey = useMemo(() => new Map(clients.map(c => [c.macAddress.toUpperCase(), c])), [clients]);
  const clientOptions = useMemo(() => {
    const options: FilterComboboxOption[] = clients.map(c => ({
      value: c.macAddress.toUpperCase(),
      label: clientDisplayName(c),
      sublabel: [c.ipAddress, c.macAddress].filter(Boolean).join(' · '),
      icon: <ClientIcon client={c} size={14} />,
    }));
    // A client since removed stays selectable
    for (const key of mute?.clients ?? [])
      if (MAC.test(key) && !clientsByKey.has(key.toUpperCase())) options.push({ value: key, label: key, sublabel: '' });
    return options;
  }, [clients, clientsByKey, mute]);

  const portsError = portSpecError(ports);
  const sourcePortsError = portSpecError(sourcePorts);
  const addressError = addressesError(addresses);
  const hasCriteria = ruleIds.size > 0 || clientKeys.size > 0 || splitList(addresses).length > 0 || !!peer.trim() || !!ports.trim() || !!sourcePorts.trim()
    || !!protocol || !!direction || !!maxSeverity;

  const save = useMutation({
    mutationFn: () => {
      const dto: IdsSuppressionSaveDto = {
        name: name.trim() || null,
        enabled,
        ruleIds: [...ruleIds],
        clients: [...clientKeys, ...splitList(addresses)],
        peer: peer.trim() || null,
        ports: ports.trim() || null,
        sourcePorts: sourcePorts.trim() || null,
        protocol: protocol || null,
        direction,
        maxSeverity,
        reason: reason.trim() || null,
        durationHours: expiry === 'keep' ? null : expiry,
        keepExpiry: expiry === 'keep',
        acknowledgeOpen: acknowledge,
      };
      return mute ? api.updateIdsSuppression(mute.id, dto) : api.createIdsSuppression(dto);
    },
    onSuccess: () => {
      toast.success(mute ? 'Mute updated' : 'Mute added');
      void queryClient.invalidateQueries({ queryKey: ['ids'] });
      void queryClient.invalidateQueries({ queryKey: ['ids-live'] });
      onClose();
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  const expiryOptions: { value: number | null | 'keep'; label: string }[] = [
    ...(mute ? [{ value: 'keep' as const, label: mute.expiresAt ? `Keep (${formatDateTime(mute.expiresAt)})` : 'Keep (never)' }] : []),
    ...MUTE_DURATIONS.map(d => ({ value: d.hours, label: d.label })),
  ];

  function without(set: Set<string>, value: string): Set<string> {
    const next = new Set(set);
    next.delete(value);
    return next;
  }

  return (
    <Modal
      open
      onClose={onClose}
      title={mute ? 'Edit mute' : 'Add mute'}
      className={styles.muteEditor}
      footer={
        <>
          <Button variant="secondary" onClick={onClose}>Cancel</Button>
          <Button disabled={save.isPending || !hasCriteria || !!addressError || !!portsError || !!sourcePortsError} onClick={() => save.mutate()}>
            {mute ? 'Save' : 'Add mute'}
          </Button>
        </>
      }
    >
      <div className={styles.editorGrid}>
        <Field label="Name">
          <Input value={name} maxLength={100} onChange={e => setName(e.target.value)} placeholder="e.g. Backup server SSH" />
        </Field>
        <Field label="Enabled">
          <Toggle checked={enabled} onChange={setEnabled} aria-label="Enabled" />
        </Field>

        <Field label="Rules">
          <div className={styles.pickerRow}>
            <FilterCombobox label="Rules" options={ruleOptions} selected={ruleIds} onChange={setRuleIds} />
            <SelectedChips
              values={ruleIds}
              label={id => rules.find(r => r.id === id)?.title ?? id}
              emptyText="Any rule"
              onRemove={id => setRuleIds(without(ruleIds, id))}
            />
          </div>
        </Field>

        <Field label="Clients">
          <div className={styles.pickerRow}>
            <FilterCombobox label="Clients" options={clientOptions} selected={clientKeys} onChange={setClientKeys} />
            <SelectedChips
              values={clientKeys}
              label={key => clientLabel(key, clientsByKey)}
              emptyText={splitList(addresses).length > 0 ? 'Only the addresses below' : 'Any client'}
              onRemove={key => setClientKeys(without(clientKeys, key))}
            />
          </div>
        </Field>

        <Field label="Client addresses" hint={addressError ? undefined : 'Single ones, networks and ranges like 10.0.0.50-10.0.0.69, for addresses that move between hosts, such as those of a load balancer. Combined with Clients, either may match.'} wide>
          <Input value={addresses} onChange={e => setAddresses(e.target.value)} placeholder="e.g. 10.0.0.5, 2001:db8::/64" aria-label="Client addresses" error={addressError} />
        </Field>

        <Field label="Peer" hint="IP address or hostname; a hostname also covers its subdomains" wide>
          <Input value={peer} maxLength={255} onChange={e => setPeer(e.target.value)} placeholder="Any" />
        </Field>

        <Field label="Destination port">
          <Input value={ports} onChange={e => setPorts(e.target.value)} placeholder="Any, e.g. 22, 6000-6100" error={portsError} />
        </Field>
        <Field label="Source port" hint={sourcePortsError ? undefined : 'Flows spanning many source ports still match'}>
          <Input value={sourcePorts} onChange={e => setSourcePorts(e.target.value)} placeholder="Any" error={sourcePortsError} />
        </Field>

        <Field label="Protocol">
          <Select value={protocol} onChange={e => setProtocol(e.target.value)} aria-label="Protocol">
            <option value="">Any</option>
            {MUTE_PROTOCOLS.map(p => <option key={p} value={p}>{p}</option>)}
          </Select>
        </Field>
        <Field label="Direction">
          <SegmentedControl
            aria-label="Direction"
            value={direction}
            onChange={setDirection}
            options={[{ value: null, label: 'Both' }, { value: 'outbound', label: 'Outbound' }, { value: 'inbound', label: 'Inbound' }]}
          />
        </Field>

        <Field label="Severity muted" hint="Worse findings still raise incidents" wide>
          <SegmentedControl
            aria-label="Severity muted"
            value={maxSeverity}
            onChange={setMaxSeverity}
            options={[{ value: null, label: 'All' }, { value: 'warning', label: 'Up to warning' }, { value: 'info', label: 'Info only' }]}
          />
        </Field>

        <Field label="Expires" wide>
          <SegmentedControl aria-label="Expires" value={expiry} onChange={setExpiry} options={expiryOptions} />
        </Field>

        <Field label="Notes" wide>
          <Input value={reason} maxLength={500} onChange={e => setReason(e.target.value)} placeholder="Why this is muted" />
        </Field>

        <label className={`${styles.checkLabel} ${styles.fieldWide}`}>
          <input type="checkbox" checked={acknowledge} onChange={e => setAcknowledge(e.target.checked)} />
          Acknowledge and close matching open incidents
        </label>
        {!hasCriteria && <p className={`${styles.muted} ${styles.fieldWide}`}>Set at least one rule, client, peer, port, protocol, direction or severity.</p>}
      </div>
    </Modal>
  );
}
