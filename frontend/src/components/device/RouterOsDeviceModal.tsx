import { useEffect, useRef, useState, type ReactNode } from 'react';
import { useMutation } from '@tanstack/react-query';
import { mdiCheckCircle } from '@mdi/js';
import { api, errorMessage, ApiError, type DeviceCreateDto, type DeviceDto, type TestConnectionResult, type TlsVerifyMode } from '../../api';
import { Button, Input, Modal, Notice, SegmentedControl, Textarea } from '../ui';
import { MdiIcon } from '../MdiIcon';
import { DeviceTypes } from '../../deviceTypes';
import { useToast } from '../../hooks/useToast';
import { Fingerprint, CopyButton } from './shared';
import { PrepareRouterView, buildScript, randomPassword, type PrepareOptions } from './PrepareRouterView';
import { copyText, errorCopy, formatDate } from './deviceInsights';
import styles from './RouterOsDeviceModal.module.css';

export interface RouterOsForm {
  name: string;
  host: string;
  port: number;
  deviceType: string;
  useTls: boolean;
  portTouched: boolean;
  tlsVerifyMode: TlsVerifyMode;
  tlsCaCertificate: string;
  username: string;
  password: string;
  pollingIntervalSeconds: number;
  lanInterfaceList: string;
  wanInterfaceList: string;
  forgetPin: boolean;
}

const PLAIN_PORT = 8728;
const TLS_PORT = 8729;

function initialForm(device: DeviceDto | null, preferTls: boolean): RouterOsForm {
  if (!device) {
    return {
      name: '', host: '', port: TLS_PORT, deviceType: DeviceTypes.RouterOsRouter, useTls: true, portTouched: false,
      tlsVerifyMode: 'Pinned', tlsCaCertificate: '', username: 'mikronet', password: '', pollingIntervalSeconds: 5,
      lanInterfaceList: '', wanInterfaceList: '', forgetPin: false,
    };
  }
  const useTls = device.useTls || preferTls;
  return {
    name: device.name, host: device.host, port: preferTls && !device.useTls ? TLS_PORT : device.port, deviceType: device.deviceType,
    useTls, portTouched: device.port !== (device.useTls ? TLS_PORT : PLAIN_PORT),
    tlsVerifyMode: device.tlsVerifyMode === 'Ca' ? 'Ca' : 'Pinned', tlsCaCertificate: device.tlsCaCertificate ?? '',
    username: device.username, password: '', pollingIntervalSeconds: device.pollingIntervalSeconds || 5,
    lanInterfaceList: device.lanInterfaceList ?? '', wanInterfaceList: device.wanInterfaceList ?? '', forgetPin: false,
  };
}

const DEFAULT_PREPARE: Omit<PrepareOptions, 'password'> = {
  user: true, username: 'mikronet', group: 'mikronet-read', allowFrom: '', cert: true, certName: 'mikronet-api', disablePlain: false,
};

/**
 * Add / Edit RouterOS device (§2.13): connection security, credentials, polling, interface lists and a
 * connection test. Every save sends the whole form (PUT replaces the interface lists).
 */
export function RouterOsDeviceModal({ open, device, preferTls, onClose, onSaved, renderInterfaceLists }: {
  open: boolean;
  /** null = add */
  device: DeviceDto | null;
  /** Preselect Encrypted (from "Switch to encrypted") */
  preferTls?: boolean;
  onClose: () => void;
  onSaved: (saved: DeviceDto, listsChanged: boolean) => void;
  renderInterfaceLists: (form: RouterOsForm, set: (patch: Partial<RouterOsForm>) => void) => ReactNode;
}) {
  const toast = useToast();
  const [form, setForm] = useState<RouterOsForm>(() => initialForm(device, !!preferTls));
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [apiError, setApiError] = useState<string | null>(null);
  const [test, setTest] = useState<TestConnectionResult | null>(null);
  const [helper, setHelper] = useState<null | 'all' | 'cert'>(null);
  const [prepare, setPrepare] = useState<PrepareOptions>(() => ({ ...DEFAULT_PREPARE, password: randomPassword() }));
  const [confirmForget, setConfirmForget] = useState(false);
  const bodyRef = useRef<HTMLDivElement>(null);
  const editing = device !== null;

  // Reset whenever the dialog opens for another device
  const key = open ? `${device?.id ?? 'new'}:${preferTls ? 1 : 0}` : '';
  const [lastKey, setLastKey] = useState(key);
  if (key !== lastKey) {
    setLastKey(key);
    if (open) {
      setForm(initialForm(device, !!preferTls));
      setErrors({});
      setApiError(null);
      setTest(null);
      setHelper(null);
      setConfirmForget(false);
      setPrepare({ ...DEFAULT_PREPARE, password: randomPassword() });
    }
  }

  function set(patch: Partial<RouterOsForm>) {
    setForm(f => {
      const next = { ...f, ...patch };
      // The port follows the encryption choice unless the user picked one
      if ('useTls' in patch && !f.portTouched) next.port = patch.useTls ? TLS_PORT : PLAIN_PORT;
      return next;
    });
    if (['host', 'port', 'useTls', 'tlsVerifyMode', 'tlsCaCertificate'].some(k => k in patch)) setTest(null);
    for (const k of Object.keys(patch)) if (errors[k]) setErrors(e => { const n = { ...e }; delete n[k]; return n; });
  }

  const testMut = useMutation({
    mutationFn: () => api.testConnection({
      deviceId: device?.id, host: form.host.trim(), port: form.port, useTls: form.useTls, tlsVerifyMode: form.tlsVerifyMode,
      tlsCaCertificate: form.tlsVerifyMode === 'Ca' ? form.tlsCaCertificate : null, username: form.username, password: form.password || undefined,
    }),
    onSuccess: setTest,
    onError: (e) => {
      if (e instanceof ApiError && e.field === 'password') {
        setErrors({ password: e.message });
        focusField('password');
      } else setTest({ ok: false, error: { code: 'other', message: errorMessage(e), detail: null }, certificate: null });
    },
  });

  const pinFromTest = form.useTls && form.tlsVerifyMode === 'Pinned' && test?.ok && test.certificate ? test.certificate.fingerprintSha256 : null;

  const saveMut = useMutation({
    mutationFn: (): Promise<DeviceDto> => {
      const dto: DeviceCreateDto = {
        name: form.name.trim(), host: form.host.trim(), port: form.port, deviceType: form.deviceType,
        username: form.username, password: form.password,
        pollingIntervalSeconds: form.pollingIntervalSeconds,
        lanInterfaceList: form.lanInterfaceList || null,
        wanInterfaceList: form.wanInterfaceList || null,
        useTls: form.useTls,
        tlsVerifyMode: form.tlsVerifyMode,
        tlsCaCertificate: form.useTls && form.tlsVerifyMode === 'Ca' ? form.tlsCaCertificate : null,
        expectedFingerprint: pinFromTest,
      };
      if (!device) return api.createDevice(dto);
      const { password, ...rest } = dto;
      return api.updateDevice(device.id, { ...rest, ...(password ? { password } : {}), forgetPin: form.forgetPin || undefined });
    },
    onSuccess: (saved) => {
      const listsChanged = !!device && ((device.lanInterfaceList ?? '') !== form.lanInterfaceList || (device.wanInterfaceList ?? '') !== form.wanInterfaceList);
      onSaved(saved, listsChanged);
    },
    onError: (e) => {
      if (e instanceof ApiError && e.field) {
        setErrors({ [e.field]: e.message });
        focusField(e.field);
      } else {
        setApiError(errorMessage(e));
        bodyRef.current?.closest('[role="dialog"]')?.querySelector('[data-modal-top]')?.scrollIntoView({ block: 'nearest' });
      }
    },
  });

  function focusField(field: string) {
    setTimeout(() => document.getElementById(`ros-${field}`)?.focus(), 0);
  }

  function submit() {
    const e: Record<string, string> = {};
    if (!form.name.trim()) e.name = 'Enter a name.';
    if (!form.host.trim()) e.host = 'Enter the host name or IP address.';
    if (!Number.isInteger(form.port) || form.port < 1 || form.port > 65535) e.port = 'Enter a port between 1 and 65535.';
    if (form.useTls && form.tlsVerifyMode === 'Ca' && !form.tlsCaCertificate.includes('BEGIN CERTIFICATE')) {
      e.tlsCaCertificate = 'Paste a PEM certificate (it starts with -----BEGIN CERTIFICATE-----).';
    }
    setErrors(e);
    setApiError(null);
    const first = Object.keys(e)[0];
    if (first) { focusField(first); return; }
    saveMut.mutate();
  }

  useEffect(() => {
    if (helper && bodyRef.current) bodyRef.current.closest('[class*="modalBody"]')?.scrollTo({ top: 0 });
  }, [helper]);

  const wasTls = device?.useTls ?? false;
  // As the server: the saved password stays with the saved address and encryption
  const trustChanged = device !== null && (form.tlsVerifyMode === 'Ca'
    ? (device.tlsVerifyMode === 'Ca' ? form.tlsCaCertificate.trim() !== (device.tlsCaCertificate ?? '').trim() : !!device.tlsFingerprint)
    : !pinFromTest && (device.tlsVerifyMode === 'Ca' || form.forgetPin));
  const passwordAgain = device !== null && (
    form.host.trim().toLowerCase() !== device.host.toLowerCase()
    || (form.port !== device.port && !(!wasTls && form.useTls && form.port === TLS_PORT))
    || (wasTls && (!form.useTls || trustChanged))
  );
  const primaryText = saveMut.isPending ? 'Saving…'
    : pinFromTest ? (editing ? 'Trust certificate & save' : 'Trust certificate & add')
    : editing && wasTls && !form.useTls ? 'Save without encryption'
    : editing ? 'Save changes' : 'Add device';

  const title = helper ? 'Prepare router for MikroNet' : editing ? `Edit RouterOS Device — ${device.name}` : 'Add RouterOS Device';

  const footer = helper ? (
    <>
      <Button variant="secondary" onClick={() => setHelper(null)}>Back</Button>
      <Button variant="secondary" onClick={() => {
        set({ username: prepare.user ? prepare.username : form.username, password: prepare.user ? prepare.password : form.password, ...(prepare.cert ? { useTls: true } : {}) });
        setHelper(null);
        toast.info('Credentials filled in. Run the script on the router, then test the connection.');
      }}>Use these credentials</Button>
      <Button
        disabled={!prepare.user && !prepare.cert}
        title={!prepare.user && !prepare.cert ? 'Select at least one part.' : undefined}
        onClick={async () => {
          if (await copyText(buildScript(prepare, form.host))) toast.success('Script copied');
          else toast.info('Press Ctrl+C to copy');
        }}
      >Copy script</Button>
    </>
  ) : (
    <>
      <Button variant="secondary" onClick={onClose}>Cancel</Button>
      <Button onClick={submit} disabled={saveMut.isPending}>{primaryText}</Button>
    </>
  );

  const pinned = editing && device.useTls && device.tlsVerifyMode === 'Pinned' && device.tlsFingerprint && !form.forgetPin;

  return (
    <Modal open={open} onClose={onClose} title={title} size="wide" footer={footer}>
      <div ref={bodyRef} data-modal-top />
      {helper ? (
        <PrepareRouterView options={prepare} onChange={setPrepare} host={form.host} onBack={() => setHelper(null)} />
      ) : (
        <div className={styles.form}>
          {apiError && <Notice tone="error" title="Couldn't save the device">{apiError}</Notice>}
          <div className={styles.row2}>
            <Input id="ros-name" label="Name" placeholder="Core Router" value={form.name} error={errors.name} onChange={e => set({ name: e.target.value })} />
            <Input id="ros-host" label="Host / IP" placeholder="192.168.88.1" value={form.host} error={errors.host} onChange={e => set({ host: e.target.value })} />
          </div>
          {editing && pinned && device.host !== form.host.trim() && form.host.trim() && (
            <Notice tone="info">The pinned certificate is kept. If the router at the new address presents a different certificate, polling stops and you'll be asked to review it.</Notice>
          )}
          <div className={styles.field}>
            <span className={styles.label} id="ros-mode-label">Mode</span>
            <SegmentedControl
              aria-label="Mode"
              options={[{ value: DeviceTypes.RouterOsRouter as string, label: 'Router' }, { value: DeviceTypes.RouterOsSwitch as string, label: 'Switch' }]}
              value={form.deviceType}
              onChange={v => set({ deviceType: v })}
            />
            <span className={styles.help}>Mode decides what MikroNet collects: Switch skips VPN, routing, queues and firewall.</span>
          </div>

          <h3 className={styles.section}>Connection</h3>
          <div className={styles.field}>
            <span className={styles.label}>Encryption</span>
            <SegmentedControl
              aria-label="Encryption"
              options={[{ value: true, label: 'Encrypted (API-SSL)' }, { value: false, label: 'Unencrypted (API)' }].map(o => ({ value: o.value ? 'tls' : 'plain', label: o.label }))}
              value={form.useTls ? 'tls' : 'plain'}
              onChange={v => set({ useTls: v === 'tls' })}
            />
          </div>
          <div className={styles.portRow}>
            <Input id="ros-port" label="API Port" type="number" value={form.port} error={errors.port} onChange={e => setForm(f => ({ ...f, port: Number(e.target.value), portTouched: true }))} />
            <span className={styles.help}>
              {form.portTouched && form.useTls && form.port !== TLS_PORT ? 'Custom port kept. API-SSL usually runs on 8729.' : 'Follows the encryption choice.'}
            </span>
          </div>
          {form.useTls ? <>
            <div className={styles.field}>
              <span className={styles.label}>Certificate</span>
              <SegmentedControl
                aria-label="Certificate"
                options={[{ value: 'Pinned' as TlsVerifyMode, label: 'Pin on first use' }, { value: 'Ca' as TlsVerifyMode, label: 'My own CA' }]}
                value={form.tlsVerifyMode}
                onChange={v => set({ tlsVerifyMode: v })}
              />
              {form.tlsVerifyMode === 'Pinned' && <span className={styles.help}>MikroNet remembers the router's certificate the first time it connects and refuses any other certificate afterwards.</span>}
            </div>
            {form.tlsVerifyMode === 'Ca' && (
              <Textarea
                id="ros-tlsCaCertificate"
                label="CA certificate (PEM)"
                value={form.tlsCaCertificate}
                error={errors.tlsCaCertificate}
                hint="MikroNet accepts certificates signed by this CA that are issued for the Host above (name or IP)."
                placeholder="-----BEGIN CERTIFICATE-----"
                onChange={e => set({ tlsCaCertificate: e.target.value })}
              />
            )}
            {pinned && form.tlsVerifyMode === 'Pinned' && (
              <div className={styles.pinBox}>
                <span className={styles.label}>Pinned certificate · Pinned {formatDate(device.tlsPinnedAt)}</span>
                <Fingerprint hex={device.tlsFingerprint!} />
                {confirmForget ? (
                  <div className={styles.inlineConfirm} role="group" aria-label="Forget pinned certificate">
                    <span className={styles.help}>The next certificate the router presents will be trusted automatically.</span>
                    <Button variant="secondary" size="small" onClick={() => setConfirmForget(false)}>Cancel</Button>
                    <Button variant="danger" size="small" onClick={() => { set({ forgetPin: true }); setConfirmForget(false); }}>Forget</Button>
                  </div>
                ) : (
                  <div><Button variant="secondary" size="small" onClick={() => setConfirmForget(true)}>Forget pinned certificate</Button></div>
                )}
              </div>
            )}
            {form.forgetPin && <Notice tone="info">The pinned certificate will be forgotten when you save.</Notice>}
          </> : (
            <Notice tone="warning">The password and all data will be sent unencrypted. Use this only on a trusted management network.</Notice>
          )}

          <h3 className={styles.section}>Credentials</h3>
          <div className={styles.row2}>
            <Input id="ros-username" label="Username" value={form.username} onChange={e => set({ username: e.target.value })} autoComplete="off" />
            <Input id="ros-password" label="Password" type="password" placeholder={passwordAgain ? 'Enter it again for this change' : editing ? 'Leave blank to keep current' : undefined} value={form.password} error={errors.password} onChange={e => set({ password: e.target.value })} autoComplete="new-password" />
          </div>
          <p className={styles.help}>Router not prepared yet? <button type="button" className={styles.linkButton} onClick={() => { setPrepare(p => ({ ...p, user: true, cert: true })); setHelper('all'); }}>Prepare router for MikroNet…</button></p>

          <h3 className={styles.section}>Polling</h3>
          <Input id="ros-pollingIntervalSeconds" label="Polling Interval (seconds)" type="number" min={1} value={form.pollingIntervalSeconds} onChange={e => set({ pollingIntervalSeconds: Math.max(1, Number(e.target.value)) })} />
          {renderInterfaceLists(form, set)}

          <h3 className={styles.section}>Test</h3>
          <div>
            <Button variant="secondary" onClick={() => testMut.mutate()} disabled={testMut.isPending || !form.host.trim()}>{testMut.isPending ? 'Testing…' : 'Test connection'}</Button>
          </div>
          <div aria-live="polite">
            {test && <TestResult result={test} form={form} onPrepare={() => { setPrepare(p => ({ ...p, user: false, cert: true })); setHelper('cert'); }} onFix={(fix) => fix === 'port8729' ? setForm(f => ({ ...f, port: TLS_PORT, portTouched: false })) : set({ useTls: true })} />}
          </div>
          {!pinFromTest && form.useTls && form.tlsVerifyMode === 'Pinned' && !pinned && (
            <p className={styles.tip}>Tip: test the connection first to see and confirm the certificate.</p>
          )}
        </div>
      )}
    </Modal>
  );
}

function TestResult({ result, form, onPrepare, onFix }: { result: TestConnectionResult; form: RouterOsForm; onPrepare: () => void; onFix: (fix: 'port8729' | 'switchTls') => void }) {
  if (result.ok) {
    const c = result.certificate;
    const head = result.tlsVersion
      ? `Connected over ${result.tlsVersion} · RouterOS ${result.routerOsVersion ?? '?'} · "${result.identity ?? '?'}"`
      : `Connected · RouterOS ${result.routerOsVersion ?? '?'} · "${result.identity ?? '?'}"`;
    return (
      <div className={styles.testOk}>
        <div className={styles.testHead}><MdiIcon path={mdiCheckCircle} size={16} /> {head}</div>
        {c && <>
          <dl className={styles.certKv}>
            <dt>Subject</dt><dd>{c.subject || '—'}</dd>
            <dt>Issuer</dt><dd>{c.selfSigned ? 'self-signed' : c.issuer || '—'}</dd>
            <dt>Valid</dt><dd>{formatDate(c.notBefore)} – {formatDate(c.notAfter)}</dd>
            {c.sans.length > 0 && <><dt>Names</dt><dd>{c.sans.join(', ')}</dd></>}
          </dl>
          <Fingerprint hex={c.fingerprintSha256} />
          <span className={styles.help}>Compare with the router: <code>/certificate print detail</code> (same digits, without colons)</span>
        </>}
      </div>
    );
  }
  const copy = errorCopy(result.error.code, { host: form.host, port: form.port, useTls: form.useTls });
  const action = copy.action === 'prepare' ? <Button variant="secondary" size="small" onClick={onPrepare}>Prepare router for MikroNet…</Button>
    : copy.action === 'port8729' ? <Button variant="secondary" size="small" onClick={() => onFix('port8729')}>Use port 8729</Button>
    : copy.action === 'switchTls' ? <Button variant="secondary" size="small" onClick={() => onFix('switchTls')}>Switch to encrypted</Button>
    : undefined;
  return (
    <Notice tone="error" title={copy.title} actions={action}>
      {copy.body}
      {result.error.code === 'hostname_mismatch' && result.certificate?.sans.length ? <> The certificate is issued for {result.certificate.sans.join(', ')}.</> : null}
      <code className={styles.raw}>{(result.error.detail ?? result.error.message).slice(0, 300)}</code>
      {result.certificate && <span className={styles.rawCopy}><CopyButton text={result.certificate.fingerprintSha256} label="Copy presented fingerprint" /></span>}
    </Notice>
  );
}
