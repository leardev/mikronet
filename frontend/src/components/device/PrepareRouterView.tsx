/* eslint-disable react-refresh/only-export-components */
import { useMemo, useState } from 'react';
import { mdiArrowLeft, mdiDiceMultiple } from '@mdi/js';
import { Button, Input, Notice } from '../ui';
import { MdiIcon } from '../MdiIcon';
import styles from './RouterOsDeviceModal.module.css';

export interface PrepareOptions {
  user: boolean;
  username: string;
  group: string;
  password: string;
  allowFrom: string;
  cert: boolean;
  certName: string;
  disablePlain: boolean;
}

/** 24 random characters [A-Za-z0-9]. */
export function randomPassword(): string {
  const chars = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789';
  const out: string[] = [];
  const buf = new Uint32Array(24);
  crypto.getRandomValues(buf);
  for (const n of buf) out.push(chars[n % chars.length]);
  return out.join('');
}

const IPV4 = /^(25[0-5]|2[0-4]\d|1?\d?\d)(\.(25[0-5]|2[0-4]\d|1?\d?\d)){3}$/;

export const isIpv4 = (h: string) => IPV4.test(h.trim());
export const isIp = (h: string) => isIpv4(h) || /^[0-9a-f:]+$/i.test(h.trim()) && h.includes(':');

/** "10.0.0.5" → "10.0.0.5/32"; invalid → null; empty → "". */
export function normalizeAllowFrom(v: string): string | null {
  const t = v.trim();
  if (!t) return '';
  const [addr, prefix] = t.split('/');
  const v4 = isIpv4(addr);
  const v6 = !v4 && /^[0-9a-f:]+$/i.test(addr) && addr.includes(':');
  if (!v4 && !v6) return null;
  if (prefix === undefined) return `${addr}/${v4 ? 32 : 128}`;
  const n = Number(prefix);
  if (!Number.isInteger(n) || n < 0 || n > (v4 ? 32 : 128)) return null;
  return `${addr}/${n}`;
}

export function buildScript(o: PrepareOptions, host: string, today = new Date()): string {
  const date = today.toISOString().slice(0, 10);
  const lines = [`# MikroNet: prepare router (generated ${date})`, '# Paste into a RouterOS terminal as an administrator.', ''];
  if (o.user) {
    const allow = normalizeAllowFrom(o.allowFrom);
    lines.push('# 1) Read-only API user');
    lines.push(`/user group add name=${o.group} policy=read,api,test comment="MikroNet read-only"`);
    lines.push(`/user add name=${o.username} group=${o.group} password="${o.password}" ${allow ? `address=${allow} ` : ''}comment="MikroNet monitoring"`);
    lines.push('');
  }
  if (o.cert) {
    const h = host.trim();
    const san = h ? `subject-alt-name=${isIp(h) ? 'IP' : 'DNS'}:${h} ` : '';
    lines.push('# 2) Certificate for API-SSL');
    lines.push(`/certificate add name=${o.certName} common-name=${h || 'mikronet-api'} ${san}key-size=2048 days-valid=3650 key-usage=digital-signature,key-encipherment,key-cert-sign,tls-server`);
    lines.push(`/certificate sign ${o.certName}`);
    lines.push(`/ip service set api-ssl certificate=${o.certName} tls-version=only-1.2 disabled=no`);
    lines.push('# Fingerprint to compare with MikroNet:');
    lines.push(`/certificate print detail where name=${o.certName}`);
    lines.push('');
    if (o.disablePlain) {
      lines.push('# 3) Turn off the plain API');
      lines.push('/ip service set api disabled=yes');
      lines.push('');
    }
  }
  return lines.join('\n').trimEnd() + '\n';
}

export function PrepareRouterView({ options, onChange, host, onBack }: {
  options: PrepareOptions;
  onChange: (o: PrepareOptions) => void;
  host: string;
  onBack: () => void;
}) {
  const [allowTouched, setAllowTouched] = useState(false);
  const script = useMemo(() => buildScript(options, host), [options, host]);
  const allowInvalid = options.user && normalizeAllowFrom(options.allowFrom) === null;
  const set = (patch: Partial<PrepareOptions>) => onChange({ ...options, ...patch });
  return (
    <div className={styles.form}>
      <div><Button variant="secondary" size="small" onClick={onBack}><MdiIcon path={mdiArrowLeft} size={14} /> Back</Button></div>
      <p className={styles.help}>Run this once in a RouterOS terminal (WinBox → New Terminal, or SSH) as an administrator.</p>

      <label className={styles.checkRow}>
        <input type="checkbox" checked={options.user} onChange={e => set({ user: e.target.checked })} />
        Create a read-only user for MikroNet
      </label>
      <fieldset className={styles.subFields} disabled={!options.user}>
        <div className={styles.row2}>
          <Input label="Username" value={options.username} onChange={e => set({ username: e.target.value })} />
          <Input label="Group" value={options.group} onChange={e => set({ group: e.target.value })} />
        </div>
        <div className={styles.passwordRow}>
          <Input label="Password" value={options.password} onChange={e => set({ password: e.target.value })} />
          <Button variant="secondary" size="small" onClick={() => set({ password: randomPassword() })}><MdiIcon path={mdiDiceMultiple} size={14} /> New password</Button>
        </div>
        <Input
          label="Only allow logins from (optional)"
          placeholder="10.0.0.5"
          value={options.allowFrom}
          onChange={e => set({ allowFrom: e.target.value })}
          onBlur={() => setAllowTouched(true)}
          error={allowTouched && allowInvalid ? 'Enter an IPv4 or IPv6 address or network, like 10.0.0.5 or 10.0.0.0/24.' : undefined}
        />
      </fieldset>

      <label className={styles.checkRow}>
        <input type="checkbox" checked={options.cert} onChange={e => set({ cert: e.target.checked, disablePlain: e.target.checked && options.disablePlain })} />
        Create a certificate and turn on API-SSL
      </label>
      <fieldset className={styles.subFields} disabled={!options.cert}>
        <Input label="Certificate name" value={options.certName} onChange={e => set({ certName: e.target.value })} />
        <span className={styles.help}>
          {host.trim() ? `Issued for ${host.trim()} (from Host) · valid 10 years` : 'Enter the router\'s host above first, so the certificate names it.'}
        </span>
      </fieldset>

      {options.cert && <>
        <label className={styles.checkRow}>
          <input type="checkbox" checked={options.disablePlain} onChange={e => set({ disablePlain: e.target.checked })} />
          Turn off the unencrypted API (port 8728)
        </label>
        {options.disablePlain && <Notice tone="warning">Other tools using port 8728 will stop working.</Notice>}
      </>}

      <pre className={styles.script} aria-label="RouterOS script" tabIndex={0}>{script}</pre>
      <p className={styles.help}>The password appears only here. MikroNet stores it encrypted once you save the device.</p>
      <p className={styles.help}>Already ran this before? RouterOS will report "CA not found" and that names already exist. That's fine.</p>
      {options.user && (
        <p className={styles.help}>
          A user that already exists keeps its old password. To use the one above, run <code>/user set {options.username} password="{'<password>'}"</code>.
        </p>
      )}
      {options.cert && (
        <p className={styles.help}>
          If the <code>api-ssl</code> line fails with "input does not match any value of certificate", the certificate from an earlier script can't be used. Run <code>/certificate remove {options.certName}</code>, then the script again.
        </p>
      )}
    </div>
  );
}
