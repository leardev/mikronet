import { useState, type FormEvent } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { mdiAccountCircleOutline, mdiDelete, mdiFingerprint, mdiPlus } from '@mdi/js';
import { api, ApiError, errorMessage, type PasskeyDto } from '../api';
import { formatDateTime } from '../components/device/deviceInsights';
import { MdiIcon } from '../components/MdiIcon';
import { PageHeader } from '../components/PageHeader';
import { Button, Card, ConfirmModal, EmptyState, IconButton, Input, LoadError, Modal, Notice, SkeletonTable } from '../components/ui';
import { useAuth } from '../hooks/useAuth';
import { useToast } from '../hooks/useToast';
import { addPasskey, passkeysSupported } from '../passkeys';
import styles from '../components/Accounts.module.css';

export function AccountPage() {
  const { account, username } = useAuth();
  return (
    <div className={styles.page}>
      <PageHeader title="Your account" icon={mdiAccountCircleOutline} subtitle={username ?? undefined} />
      {account === 'local' ? (
        <>
          <PasswordCard />
          <PasskeysCard />
        </>
      ) : (
        <Card>
          <EmptyState
            icon={<MdiIcon path={mdiAccountCircleOutline} size={32} />}
            title={account === 'oidc' ? 'Managed by your identity provider' : 'No account to manage'}
            description={account === 'oidc'
              ? 'You signed in with single sign-on. Change your password and sign-in methods there.'
              : 'Sign-in is off. An administrator can add users under Settings → Authentication.'}
          />
        </Card>
      )}
    </div>
  );
}

function PasswordCard() {
  const toast = useToast();
  const { username } = useAuth();
  const [current, setCurrent] = useState('');
  const [next, setNext] = useState('');
  const [repeat, setRepeat] = useState('');
  const mismatch = repeat !== '' && repeat !== next ? "The passwords don't match." : undefined;
  const mut = useMutation({
    mutationFn: () => api.changePassword(current, next),
    onSuccess: () => {
      setCurrent(''); setNext(''); setRepeat('');
      toast.success('Password changed. Your other sessions were signed out.');
    },
  });
  const fieldError = (field: string) => (mut.error instanceof ApiError && mut.error.field === field ? mut.error.message : undefined);

  function submit(e: FormEvent) {
    e.preventDefault();
    if (!mismatch) mut.mutate();
  }

  return (
    <Card title="Password">
      <form className={styles.form} onSubmit={submit} aria-label="Change password">
        {/* Lets password managers file the new password under the right account */}
        <input type="text" name="username" autoComplete="username" value={username ?? ''} readOnly hidden />
        <Input label="Current password" type="password" autoComplete="current-password" value={current} onChange={e => setCurrent(e.target.value)} error={fieldError('currentPassword')} required />
        <Input label="New password" type="password" autoComplete="new-password" value={next} onChange={e => setNext(e.target.value)} error={fieldError('newPassword')} minLength={8} required />
        <Input label="Repeat new password" type="password" autoComplete="new-password" value={repeat} onChange={e => setRepeat(e.target.value)} error={mismatch} required />
        <span className={styles.hint}>At least 8 characters. Changing it signs you out on your other devices.</span>
        {mut.isError && !fieldError('currentPassword') && !fieldError('newPassword') && <Notice tone="error">{errorMessage(mut.error)}</Notice>}
        <div>
          <Button type="submit" disabled={mut.isPending || !!mismatch}>{mut.isPending ? 'Changing…' : 'Change password'}</Button>
        </div>
      </form>
    </Card>
  );
}

function PasskeysCard() {
  const queryClient = useQueryClient();
  const toast = useToast();
  const { data: passkeys, isLoading, error, refetch } = useQuery({ queryKey: ['my-passkeys'], queryFn: api.getMyPasskeys });
  const [adding, setAdding] = useState(false);
  const [name, setName] = useState('');
  const [password, setPassword] = useState('');
  const [removing, setRemoving] = useState<PasskeyDto | null>(null);
  const supported = passkeysSupported();

  const addMut = useMutation({
    mutationFn: () => addPasskey(name.trim() || 'Passkey', password),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['my-passkeys'] });
      setAdding(false);
      setName('');
      setPassword('');
      toast.success('Passkey added');
    },
  });
  const removeMut = useMutation({
    mutationFn: (id: string) => api.deletePasskey(id),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['my-passkeys'] });
      setRemoving(null);
      toast.success('Passkey removed');
    },
  });

  const addButton = supported && (
    <Button size="small" onClick={() => { addMut.reset(); setName(''); setPassword(''); setAdding(true); }}><MdiIcon path={mdiPlus} size={14} /> Add passkey</Button>
  );

  return (
    <Card title="Passkeys" actions={addButton}>
      <p className={styles.description}>
        Sign in with your fingerprint, face or device PIN instead of your password. A passkey works only at the
        address where you added it.
      </p>
      {!supported && (
        <Notice tone="warning">
          {window.isSecureContext ? "This browser doesn't support passkeys." : 'Passkeys need a secure connection. Open MikroNet with https:// to add one.'}
        </Notice>
      )}
      {isLoading ? <SkeletonTable cols={4} rows={2} /> : error && !passkeys ? (
        <LoadError what="your passkeys" error={error} onRetry={() => void refetch()} />
      ) : !passkeys?.length ? (
        <EmptyState compact icon={<MdiIcon path={mdiFingerprint} size={32} />} title="No passkeys" description="Add one to sign in without typing your password." />
      ) : (
        <div className={styles.tableWrap}>
          <table className={styles.table}>
            <thead>
              <tr><th>Name</th><th className={styles.optional}>Works at</th><th className={styles.optional}>Added</th><th>Last used</th><th aria-label="Actions" /></tr>
            </thead>
            <tbody>
              {passkeys.map(p => (
                <tr key={p.id}>
                  <td><span className={styles.name} title={p.name}>{p.name}</span></td>
                  <td className={`${styles.mono} ${styles.optional}`}>{p.host}</td>
                  <td className={styles.optional}>{formatDateTime(p.createdAt)}</td>
                  <td>{p.lastUsedAt ? formatDateTime(p.lastUsedAt) : 'Never'}</td>
                  <td className={styles.actions}><IconButton icon={mdiDelete} label={`Remove passkey ${p.name}`} danger onClick={() => { removeMut.reset(); setRemoving(p); }} /></td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}

      <Modal
        open={adding}
        onClose={() => { setAdding(false); setPassword(''); }}
        title="Add passkey"
        footer={<>
          <Button variant="secondary" onClick={() => { setAdding(false); setPassword(''); }}>Cancel</Button>
          <Button type="submit" form="add-passkey" disabled={addMut.isPending}>{addMut.isPending ? 'Waiting for your passkey…' : 'Add passkey'}</Button>
        </>}
      >
        <form id="add-passkey" className={styles.form} onSubmit={e => { e.preventDefault(); addMut.mutate(); }}>
          <Input label="Name" value={name} onChange={e => setName(e.target.value)} placeholder="Phone, laptop, security key…" maxLength={64} />
          <span className={styles.hint}>So you can tell your passkeys apart.</span>
          <Input label="Current password" type="password" autoComplete="current-password" value={password} onChange={e => setPassword(e.target.value)} required
            error={addMut.error instanceof ApiError && addMut.error.field === 'currentPassword' ? addMut.error.message : undefined} />
          <span className={styles.hint}>Confirms it&apos;s you. Your browser then asks where to save the passkey.</span>
          {addMut.isError && !(addMut.error instanceof ApiError && addMut.error.field === 'currentPassword') && <Notice tone="error">{errorMessage(addMut.error)}</Notice>}
        </form>
      </Modal>

      <ConfirmModal
        open={removing !== null}
        title="Remove passkey?"
        confirmLabel="Remove passkey"
        pendingLabel="Removing…"
        pending={removeMut.isPending}
        error={removeMut.isError ? errorMessage(removeMut.error) : undefined}
        onConfirm={() => removing && removeMut.mutate(removing.id)}
        onClose={() => setRemoving(null)}
      >
        &ldquo;{removing?.name}&rdquo; no longer signs you in. Also delete it from your device or password manager.
      </ConfirmModal>
    </Card>
  );
}
