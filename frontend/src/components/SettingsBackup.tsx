import { useState } from 'react';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { mdiDownload, mdiUpload } from '@mdi/js';
import { api, ApiError, errorMessage, type SettingsExportResultDto, type SettingsImportResultDto } from '../api';
import { Button, Card, Input, Modal, Notice } from './ui';
import { MdiIcon } from './MdiIcon';
import { useToast } from '../hooks/useToast';
import { useAuth } from '../hooks/useAuth';
import styles from './SettingsBackup.module.css';
import { DocsLink } from './DocsLink';

const MIN_PASSWORD = 12;
const NOT_A_BACKUP = "This file isn't a MikroNet settings backup.";

/** Export and import of the configuration as one password-encrypted file; admins only (the API enforces it too). */
export function SettingsBackup() {
  const [dialog, setDialog] = useState<'export' | 'import' | null>(null);
  if (useAuth().role !== 'admin') return null;
  return (
    <Card title="Backup" actions={<DocsLink page="backup-and-export.md" topic="backups" />}>
      <p className={styles.intro}>
        Save your configuration in one encrypted file, to restore this installation or move it to another server: devices,
        the UniFi console, all settings, alerts, shared addresses, targets, mutes, maintenance windows, client names and
        dashboards. With sign-in on, the file also includes passwords, tokens, users and API keys. Collected data isn't included.
      </p>
      <div className={styles.row}>
        <div className={styles.info}>
          <span className={styles.label}>Export settings</span>
          <p className={styles.desc}>Downloads a file protected by a password you choose. Without the password, the file can't be opened.</p>
        </div>
        <Button variant="secondary" onClick={() => setDialog('export')}>
          <MdiIcon path={mdiDownload} size={14} /> Export
        </Button>
      </div>
      <div className={styles.divider} />
      <div className={styles.row}>
        <div className={styles.info}>
          <span className={styles.label}>Import settings</span>
          <p className={styles.desc}>
            Replaces the settings with the file's. Adds its devices, alert rules, users and other entries, and updates the
            ones that already exist. Entries that aren't in the file stay as they are.
          </p>
        </div>
        <Button variant="secondary" onClick={() => setDialog('import')}>
          <MdiIcon path={mdiUpload} size={14} /> Import
        </Button>
      </div>
      {dialog === 'export' && <ExportDialog onClose={() => setDialog(null)} />}
      {dialog === 'import' && <ImportDialog onClose={() => setDialog(null)} />}
    </Card>
  );
}

function saveFile(content: unknown) {
  const url = URL.createObjectURL(new Blob([JSON.stringify(content, null, 2)], { type: 'application/json' }));
  try {
    const a = document.createElement('a');
    a.href = url;
    a.download = `mikronet-settings-${new Date().toISOString().slice(0, 10)}.json`;
    document.body.appendChild(a);
    a.click();
    a.remove();
  } finally {
    URL.revokeObjectURL(url);
  }
}

/** What the export toast says: anything the file lacks, since an admin would otherwise notice only after a restore. */
function exported({ secretsIncluded, unreadablePasswords, leftOut }: SettingsExportResultDto): string {
  const some = (names: string[]) => (names.length > 3 ? `${names.slice(0, 3).join(', ')} and ${names.length - 3} more` : names.join(', '));
  const text = [secretsIncluded ? 'Settings exported.' : 'Settings exported without passwords, tokens, users and API keys, because sign-in is off.'];
  if (unreadablePasswords.length > 0) {
    text.push(`The passwords or keys of ${some(unreadablePasswords)} can't be decrypted and were left out. Enter them again after importing.`);
  }
  if (leftOut.length > 0) text.push(`Left out as not valid: ${some(leftOut)}.`);
  if (Math.max(unreadablePasswords.length, leftOut.length) > 3) text.push('The audit log names the others.');
  if (text.length === 1 && secretsIncluded) text.push('Keep the password somewhere safe.');
  return text.join(' ');
}

function ExportDialog({ onClose }: { onClose: () => void }) {
  const toast = useToast();
  const { authEnabled } = useAuth();
  const [password, setPassword] = useState('');
  const [confirm, setConfirm] = useState('');
  const [submitted, setSubmitted] = useState(false);
  const exportMut = useMutation({
    mutationFn: () => api.exportSettings(password),
    onSuccess: (r) => {
      saveFile(r.backup);
      const incomplete = r.unreadablePasswords.length > 0 || r.leftOut.length > 0;
      toast[incomplete ? 'warning' : r.secretsIncluded ? 'success' : 'info'](exported(r));
      onClose();
    },
  });
  // Code points, as the server counts them
  const tooShort = [...password].length < MIN_PASSWORD;
  const mismatch = confirm !== password;
  const err = exportMut.error;
  const passwordError = err instanceof ApiError && err.field === 'password' ? err.message : undefined;

  function submit(e: React.FormEvent) {
    e.preventDefault();
    setSubmitted(true);
    if (!tooShort && !mismatch) exportMut.mutate();
  }

  return (
    <Modal
      open
      onClose={onClose}
      title="Export settings"
      footer={<>
        <Button variant="secondary" onClick={onClose}>Cancel</Button>
        <Button type="submit" form="settings-export" disabled={exportMut.isPending}>
          {exportMut.isPending ? 'Exporting…' : 'Export'}
        </Button>
      </>}
    >
      <form id="settings-export" className={styles.form} onSubmit={submit} noValidate>
        {authEnabled ? (
          <Notice tone="warning">
            The file contains your device passwords, tokens, users and API keys. Choose a strong password and store the file safely.
          </Notice>
        ) : (
          <Notice tone="info" title="Sign-in is off">
            Passwords, tokens, users and API keys are left out, because anyone on your network could export them, unless
            the server was started with EXPORT_SECRETS_WITHOUT_SIGN_IN=true. Importing the file keeps the ones
            already stored. To include them, turn on sign-in under Settings → Authentication.
          </Notice>
        )}
        <Input
          label="Password"
          type="password"
          autoComplete="new-password"
          value={password}
          onChange={(e) => { setPassword(e.target.value); exportMut.reset(); }}
          error={submitted && tooShort ? `Use at least ${MIN_PASSWORD} characters.` : passwordError}
        />
        <Input
          label="Confirm password"
          type="password"
          autoComplete="new-password"
          value={confirm}
          onChange={(e) => setConfirm(e.target.value)}
          error={submitted && !tooShort && mismatch ? "The passwords don't match." : undefined}
        />
        {err && !passwordError && <Notice tone="error">{errorMessage(err)}</Notice>}
      </form>
    </Modal>
  );
}

function summary(r: SettingsImportResultDto): string {
  const n = (count: number, one: string, many: string) => `${count} ${count === 1 ? one : many}`;
  const parts = [
    r.devicesAdded + r.devicesUpdated > 0 && `${n(r.devicesAdded + r.devicesUpdated, 'device', 'devices')} (${r.devicesAdded} new)`,
    r.alertRulesRestored > 0 && n(r.alertRulesRestored, 'alert rule', 'alert rules'),
    r.settingsRestored > 0 && n(r.settingsRestored, 'setting', 'settings'),
    r.usersRestored > 0 && n(r.usersRestored, 'user', 'users'),
    r.otherEntriesRestored > 0 && n(r.otherEntriesRestored, 'other entry', 'other entries'),
  ].filter(p => p !== false);
  const last = parts.pop();
  if (!last) return 'Import finished. The file had no settings or entries.';
  const text = `Imported ${parts.length > 0 ? `${parts.join(', ')} and ${last}` : last}.`;
  if (r.secretsIncluded) return text;
  return r.devicesAdded > 0
    ? `${text} The file had no passwords: enter them for the new devices.`
    : `${text} The file had no passwords; the stored ones were kept.`;
}

function ImportDialog({ onClose }: { onClose: () => void }) {
  const toast = useToast();
  const queryClient = useQueryClient();
  const { reinitialize } = useAuth();
  const [file, setFile] = useState<File | null>(null);
  const [password, setPassword] = useState('');
  const [fileError, setFileError] = useState<string>();
  const [passwordMissing, setPasswordMissing] = useState(false);
  const [setupCode, setSetupCode] = useState('');
  const [needsSetupCode, setNeedsSetupCode] = useState(false);
  const importMut = useMutation({
    mutationFn: async (allowSignInOff: boolean) => {
      let backup: unknown;
      try {
        backup = JSON.parse(await file!.text());
      } catch {
        throw new ApiError(NOT_A_BACKUP, 400, 'file');
      }
      return api.importSettings(password, backup, allowSignInOff, setupCode || undefined);
    },
    onError: (e) => { if (e instanceof ApiError && e.code === 'setup_code') setNeedsSetupCode(true); },
    onSuccess: (r) => {
      // Anything may have changed
      queryClient.invalidateQueries();
      toast.success(summary(r));
      onClose();
      // Your own role or name may have changed: the menu and pages follow
      if (r.usersRestored > 0) reinitialize();
    },
  });
  const err = importMut.error;
  const errField = err instanceof ApiError ? err.field : undefined;
  const signInOff = err instanceof ApiError && err.code === 'sign_in_off';

  function submit(e: React.FormEvent) {
    e.preventDefault();
    if (!file) setFileError('Choose a backup file.');
    setPasswordMissing(password === '');
    if (file && password !== '') importMut.mutate(false);
  }

  return (
    <Modal
      open
      onClose={onClose}
      title="Import settings"
      footer={<>
        <Button variant="secondary" onClick={onClose}>Cancel</Button>
        <Button type="submit" form="settings-import" disabled={importMut.isPending || signInOff}>
          {importMut.isPending ? 'Importing…' : 'Import'}
        </Button>
      </>}
    >
      <form id="settings-import" className={styles.form} onSubmit={submit} noValidate>
        <Notice tone="warning">
          All settings are replaced by the file's, including sign-in, so you may have to sign in again. Users you deleted
          or disabled, passkeys you removed and API keys you revoked since the export work again, and users get back the
          password and role they had.
        </Notice>
        <Input
          label="Backup file"
          type="file"
          accept=".json,application/json"
          onChange={(e) => { setFile(e.target.files?.[0] ?? null); setFileError(undefined); importMut.reset(); }}
          error={fileError ?? (errField === 'file' ? errorMessage(err) : undefined)}
        />
        <Input
          label="Password"
          type="password"
          autoComplete="current-password"
          value={password}
          onChange={(e) => { setPassword(e.target.value); setPasswordMissing(false); importMut.reset(); }}
          error={passwordMissing ? 'Enter the password the backup was exported with.' : errField === 'password' ? errorMessage(err) : undefined}
        />
        {needsSetupCode && (
          <>
            <Input
              label="Setup code"
              autoFocus
              value={setupCode}
              autoComplete="off"
              spellCheck={false}
              placeholder="xxxx-xxxx-xxxx"
              onChange={(e) => { setSetupCode(e.target.value); importMut.reset(); }}
              error={errField === 'setupCode' ? errorMessage(err) : undefined}
            />
            <p className={styles.desc}>
              This backup changes who can sign in, and sign-in is off. Run <code>docker compose logs backend</code> on
              the server and copy the last setup code.
            </p>
          </>
        )}
        {signInOff && (
          <Notice
            tone="error"
            title="This backup turns sign-in off"
            actions={
              <Button type="button" variant="danger" size="small" onClick={() => importMut.mutate(true)} disabled={importMut.isPending}>
                Import and turn sign-in off
              </Button>
            }
          >
            Anyone on your network could then open MikroNet, and export these passwords, without signing in.
          </Notice>
        )}
        {err && !signInOff && errField !== 'file' && errField !== 'password' && errField !== 'setupCode' && <Notice tone="error">{errorMessage(err)}</Notice>}
      </form>
    </Modal>
  );
}
