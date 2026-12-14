import { useState, type FormEvent } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { mdiAccountMultipleOutline, mdiContentCopy, mdiDelete, mdiKeyOutline, mdiPencil, mdiPlus } from '@mdi/js';
import { api, ApiError, errorMessage, type AccountRole, type ApiKeyDto, type CreatedApiKeyDto, type UserDto } from '../api';
import { formatDateTime } from './device/deviceInsights';
import { useTick } from './device/shared';
import { MdiIcon } from './MdiIcon';
import { Button, Card, ConfirmModal, EmptyState, IconButton, Input, LoadError, Modal, Notice, Select, SkeletonTable, StatusBadge, Toggle } from './ui';
import { useAuth } from '../hooks/useAuth';
import { useToast } from '../hooks/useToast';
import styles from './Accounts.module.css';

const ROLE_LABEL: Record<AccountRole, string> = { admin: 'Admin', viewer: 'Viewer' };

function fieldError(e: unknown, field: string): string | undefined {
  return e instanceof ApiError && e.field === field ? e.message : undefined;
}

/* ────────────── Users ────────────── */

export function UsersCard() {
  const queryClient = useQueryClient();
  const toast = useToast();
  const { data: users, isLoading, error, refetch } = useQuery({ queryKey: ['users'], queryFn: api.getUsers });
  const { data: oidc } = useQuery({ queryKey: ['oidc-admin-config'], queryFn: api.getOidcAdminConfig, staleTime: 60_000 });
  const [editing, setEditing] = useState<UserDto | 'new' | null>(null);
  const [deleting, setDeleting] = useState<UserDto | null>(null);

  const deleteMut = useMutation({
    mutationFn: (id: string) => api.deleteUser(id),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['users'] });
      setDeleting(null);
      toast.success('User deleted');
    },
  });

  return (
    <Card title="Users" actions={<Button size="small" onClick={() => setEditing('new')}><MdiIcon path={mdiPlus} size={14} /> Add user</Button>}>
      <p className={styles.description}>
        People who sign in with a user name and password, or with a passkey. While any user exists, everyone has to
        sign in.
      </p>
      {isLoading ? <SkeletonTable cols={6} rows={2} /> : error && !users ? (
        <LoadError what="users" error={error} onRetry={() => void refetch()} />
      ) : !users?.length ? (
        <EmptyState compact icon={<MdiIcon path={mdiAccountMultipleOutline} size={32} />} title="No users"
          description="Add an administrator to sign in with a password or passkey." />
      ) : (
        <div className={styles.tableWrap}>
          <table className={styles.table}>
            <thead>
              <tr><th>User</th><th>Role</th><th>Status</th><th className={styles.optional}>Passkeys</th><th className={styles.optional}>Last sign-in</th><th aria-label="Actions" /></tr>
            </thead>
            <tbody>
              {users.map(u => (
                <tr key={u.id}>
                  <td><span className={styles.name} title={u.username}>{u.username}</span></td>
                  <td>{ROLE_LABEL[u.role]}</td>
                  <td><StatusBadge status={u.enabled ? 'Active' : 'Disabled'} variant={u.enabled ? 'success' : 'muted'} /></td>
                  <td className={styles.optional}>{u.passkeyCount}</td>
                  <td className={styles.optional}>{u.lastSignInAt ? formatDateTime(u.lastSignInAt) : 'Never'}</td>
                  <td className={styles.actions}>
                    <div className={styles.rowActions}>
                      <IconButton icon={mdiPencil} label={`Edit ${u.username}`} onClick={() => setEditing(u)} />
                      <IconButton icon={mdiDelete} label={`Delete ${u.username}`} danger onClick={() => { deleteMut.reset(); setDeleting(u); }} />
                    </div>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}

      {editing !== null && (
        <UserModal
          user={editing === 'new' ? null : editing}
          firstUser={!users?.length}
          setupCodeRequired={!!oidc?.setupCodeRequired}
          onClose={() => setEditing(null)}
        />
      )}
      <ConfirmModal
        open={deleting !== null}
        title="Delete user?"
        confirmLabel="Delete user"
        pending={deleteMut.isPending}
        error={deleteMut.isError ? errorMessage(deleteMut.error) : undefined}
        onConfirm={() => deleting && deleteMut.mutate(deleting.id)}
        onClose={() => setDeleting(null)}
      >
        &ldquo;{deleting?.username}&rdquo; can no longer sign in, and their passkeys are removed.
      </ConfirmModal>
    </Card>
  );
}

function UserModal({ user, firstUser, setupCodeRequired, onClose }: {
  user: UserDto | null;
  firstUser: boolean;
  setupCodeRequired: boolean;
  onClose: () => void;
}) {
  const queryClient = useQueryClient();
  const toast = useToast();
  const { signInWithPassword, reinitialize, username: signedInAs } = useAuth();
  const [username, setUsername] = useState(user?.username ?? '');
  const [password, setPassword] = useState('');
  const [role, setRole] = useState<AccountRole>(user?.role ?? (firstUser ? 'admin' : 'viewer'));
  const [enabled, setEnabled] = useState(user?.enabled ?? true);
  const [setupCode, setSetupCode] = useState('');

  const mut = useMutation({
    mutationFn: async () => {
      if (user) {
        // Only what changed, so the audit log says what happened
        return api.updateUser(user.id, {
          username: username.trim() !== user.username ? username : undefined,
          role: role !== user.role ? role : undefined,
          enabled: enabled !== user.enabled ? enabled : undefined,
          password: password || undefined,
        });
      }
      return api.createUser({ username, password, role, setupCode: setupCode || undefined });
    },
    onSuccess: async () => {
      queryClient.invalidateQueries({ queryKey: ['users'] });
      queryClient.invalidateQueries({ queryKey: ['oidc-admin-config'] });
      toast.success(user ? 'User saved' : 'User added');
      onClose();
      // Your own role or name changed: the menu and pages follow
      if (user && user.username === signedInAs) reinitialize();
      // The first account turned sign-in on: continue as that account instead of landing on the sign-in screen
      if (!user && setupCodeRequired) await signInWithPassword(username, password).catch(() => { /* the sign-in screen shows */ });
    },
  });
  const known = ['username', 'password', 'setupCode'].some(f => fieldError(mut.error, f));

  function submit(e: FormEvent) {
    e.preventDefault();
    mut.mutate();
  }

  return (
    <Modal
      open
      onClose={onClose}
      title={user ? `Edit ${user.username}` : 'Add user'}
      footer={<>
        <Button variant="secondary" onClick={onClose}>Cancel</Button>
        <Button type="submit" form="user-form" disabled={mut.isPending}>{mut.isPending ? 'Saving…' : user ? 'Save user' : 'Add user'}</Button>
      </>}
    >
      <form id="user-form" className={styles.form} onSubmit={submit}>
        {!user && setupCodeRequired && (
          <Notice tone="info" title="This turns sign-in on">
            Once this user exists, everyone has to sign in. Make the first user an administrator.
          </Notice>
        )}
        <Input label="User name" value={username} onChange={e => setUsername(e.target.value)} autoComplete="off" autoCapitalize="none" spellCheck={false}
          maxLength={64} required error={fieldError(mut.error, 'username')} />
        <Input label={user ? 'New password' : 'Password'} type="password" value={password} onChange={e => setPassword(e.target.value)} autoComplete="new-password"
          minLength={8} required={!user} placeholder={user ? 'Leave empty to keep the current one' : undefined} error={fieldError(mut.error, 'password')} />
        <span className={styles.hint}>
          At least 8 characters.{user ? ' A new password signs the user out everywhere and removes their passkeys.' : ' The user can change it later under Your account.'}
        </span>
        <Select label="Role" value={role} onChange={e => setRole(e.target.value as AccountRole)}>
          <option value="admin">Admin: can change settings and devices</option>
          <option value="viewer">Viewer: can look, but not change anything</option>
        </Select>
        {user && (
          <div className={styles.toggleRow}>
            <Toggle checked={enabled} onChange={setEnabled} aria-labelledby="user-enabled-label" />
            <span id="user-enabled-label">Can sign in</span>
          </div>
        )}
        {!user && setupCodeRequired && (
          <>
            <Input label="Setup code" value={setupCode} onChange={e => setSetupCode(e.target.value)} autoComplete="off" spellCheck={false}
              placeholder="xxxx-xxxx-xxxx" error={fieldError(mut.error, 'setupCode')} />
            <span className={styles.hint}>
              Shows that you have access to the server: run <code>docker compose logs backend</code> and copy the last setup code.
            </span>
          </>
        )}
        {mut.isError && !known && <Notice tone="error">{errorMessage(mut.error)}</Notice>}
      </form>
    </Modal>
  );
}

/* ────────────── API keys ────────────── */

const LIFETIMES: { hours: number | null; label: string }[] = [
  { hours: 1, label: '1 hour' },
  { hours: 24, label: '1 day' },
  { hours: 24 * 7, label: '7 days' },
  { hours: 24 * 30, label: '30 days' },
  { hours: 24 * 90, label: '90 days' },
  { hours: null, label: 'No expiry' },
];

export function ApiKeysCard() {
  const queryClient = useQueryClient();
  const toast = useToast();
  // While sign-in is off anyone is admin, so the server refuses to make keys that would outlast it
  const { authEnabled } = useAuth();
  const { data: keys, isLoading, error, refetch } = useQuery({ queryKey: ['api-keys'], queryFn: api.getApiKeys, enabled: authEnabled });
  const now = useTick(60_000);
  const [creating, setCreating] = useState(false);
  const [revoking, setRevoking] = useState<ApiKeyDto | null>(null);

  const revokeMut = useMutation({
    mutationFn: (id: string) => api.deleteApiKey(id),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['api-keys'] });
      setRevoking(null);
      toast.success('API key revoked');
    },
  });

  return (
    <Card title="API keys" actions={authEnabled && <Button size="small" onClick={() => setCreating(true)}><MdiIcon path={mdiPlus} size={14} /> Create API key</Button>}>
      <p className={styles.description}>
        Keys for scripts, AI assistants and other systems that read or change data through the API.
        A key can&apos;t manage users, keys or sign-in.
      </p>
      {!authEnabled ? (
        <EmptyState compact icon={<MdiIcon path={mdiKeyOutline} size={32} />} title="Sign-in is off"
          description="Add a user or set up single sign-on first. Then you can create API keys." />
      ) : isLoading ? <SkeletonTable cols={6} rows={2} /> : error && !keys ? (
        <LoadError what="API keys" error={error} onRetry={() => void refetch()} />
      ) : !keys?.length ? (
        <EmptyState compact icon={<MdiIcon path={mdiKeyOutline} size={32} />} title="No API keys"
          description="Create one to give a script or an AI assistant access to the API." />
      ) : (
        <div className={styles.tableWrap}>
          <table className={styles.table}>
            <thead>
              <tr><th>Name</th><th>Role</th><th>Expires</th><th className={styles.optional}>Last used</th><th className={styles.optional}>Created by</th><th aria-label="Actions" /></tr>
            </thead>
            <tbody>
              {keys.map(k => {
                const expired = k.expiresAt !== null && Date.parse(k.expiresAt) <= now;
                return (
                  <tr key={k.id}>
                    <td><span className={styles.name} title={k.name}>{k.name}</span></td>
                    <td>{ROLE_LABEL[k.role]}</td>
                    <td>{expired ? <StatusBadge status="Expired" variant="muted" /> : k.expiresAt ? formatDateTime(k.expiresAt) : 'No expiry'}</td>
                    <td className={styles.optional}>{k.lastUsedAt ? formatDateTime(k.lastUsedAt) : 'Never'}</td>
                    <td className={styles.optional}><span className={styles.name} title={k.createdBy ?? undefined}>{k.createdBy ?? '—'}</span></td>
                    <td className={styles.actions}>
                      <IconButton icon={mdiDelete} label={`${expired ? 'Delete' : 'Revoke'} API key ${k.name}`} danger onClick={() => { revokeMut.reset(); setRevoking(k); }} />
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}

      {creating && <CreateApiKeyModal onClose={() => setCreating(false)} />}
      <ConfirmModal
        open={revoking !== null}
        title="Revoke API key?"
        confirmLabel="Revoke API key"
        pendingLabel="Revoking…"
        pending={revokeMut.isPending}
        error={revokeMut.isError ? errorMessage(revokeMut.error) : undefined}
        onConfirm={() => revoking && revokeMut.mutate(revoking.id)}
        onClose={() => setRevoking(null)}
      >
        Anything using &ldquo;{revoking?.name}&rdquo; loses access right away.
      </ConfirmModal>
    </Card>
  );
}

function CreateApiKeyModal({ onClose }: { onClose: () => void }) {
  const queryClient = useQueryClient();
  const toast = useToast();
  const [name, setName] = useState('');
  const [role, setRole] = useState<AccountRole>('viewer');
  const [hours, setHours] = useState<number | null>(24);
  // Only a local account can make a key without expiry: it ends when that account is disabled or deleted
  const { account } = useAuth();
  const lifetimes = LIFETIMES.filter(l => l.hours !== null || account === 'local');
  const [created, setCreated] = useState<CreatedApiKeyDto | null>(null);

  const mut = useMutation({
    mutationFn: () => api.createApiKey({ name, role, expiresInHours: hours }),
    onSuccess: (result) => {
      queryClient.invalidateQueries({ queryKey: ['api-keys'] });
      setCreated(result);
    },
  });

  async function copy() {
    if (!created) return;
    try {
      await navigator.clipboard.writeText(created.token);
      toast.success('API key copied');
    } catch {
      toast.error("Couldn't copy. Select the key and copy it yourself.");
    }
  }

  if (created) {
    return (
      <Modal open onClose={onClose} title={`API key "${created.apiKey.name}"`} footer={<Button onClick={onClose}>Done</Button>}>
        <div className={styles.form}>
          <Notice tone="warning" title="Copy the key now">It isn&apos;t shown again. If you lose it, create a new one.</Notice>
          <div className={styles.tokenRow}>
            <Input label="API key" value={created.token} title={created.token} readOnly spellCheck={false} onFocus={e => e.currentTarget.select()} />
            <Button variant="secondary" onClick={() => void copy()}><MdiIcon path={mdiContentCopy} size={14} /> Copy</Button>
          </div>
          <span className={styles.hint}>
            Send it in the <code>Authorization: Bearer &lt;key&gt;</code> header. {created.apiKey.expiresAt ? `It works until ${formatDateTime(created.apiKey.expiresAt)}.` : 'It works until you revoke it.'}
            The API is described at <a href="/openapi/v1.json" target="_blank" rel="noreferrer">/openapi/v1.json</a>.
          </span>
        </div>
      </Modal>
    );
  }

  return (
    <Modal
      open
      onClose={onClose}
      title="Create API key"
      footer={<>
        <Button variant="secondary" onClick={onClose}>Cancel</Button>
        <Button type="submit" form="api-key-form" disabled={mut.isPending}>{mut.isPending ? 'Creating…' : 'Create API key'}</Button>
      </>}
    >
      <form id="api-key-form" className={styles.form} onSubmit={e => { e.preventDefault(); mut.mutate(); }}>
        <Input label="Name" value={name} onChange={e => setName(e.target.value)} placeholder="AI analysis, Home Assistant…" maxLength={64} required
          error={fieldError(mut.error, 'name')} />
        <Select label="Role" value={role} onChange={e => setRole(e.target.value as AccountRole)}>
          <option value="viewer">Viewer: can read data, but not change anything</option>
          <option value="admin">Admin: can also change settings and devices</option>
        </Select>
        <Select label="Expires after" value={hours ?? 'none'} onChange={e => setHours(e.target.value === 'none' ? null : Number(e.target.value))}>
          {lifetimes.map(l => <option key={l.label} value={l.hours ?? 'none'}>{l.label}</option>)}
        </Select>
        {hours === null && (
          <Notice tone="warning" title="This key doesn't expire">
            It works until you revoke it, or until your account is disabled or deleted. Prefer a lifetime for keys you hand to an AI assistant.
          </Notice>
        )}
        {mut.isError && !fieldError(mut.error, 'name') && <Notice tone="error">{errorMessage(mut.error)}</Notice>}
      </form>
    </Modal>
  );
}
