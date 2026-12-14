import { useState, type FormEvent } from 'react';
import { mdiFingerprint, mdiLogin } from '@mdi/js';
import { errorMessage } from '../api';
import { useAuth } from '../hooks/useAuth';
import { passkeysSupported } from '../passkeys';
import { AppLogo } from './AppLogo';
import { MdiIcon } from './MdiIcon';
import { Button, Input, Notice } from './ui';
import styles from './LoginScreen.module.css';

/** The sign-in screen: a password and passkeys for local accounts, and the identity provider when one is set up. */
export function LoginScreen({ instanceName }: { instanceName: string }) {
  const { oidcEnabled, localSignIn, signIn, signInWithPassword, signInWithPasskey } = useAuth();
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [pending, setPending] = useState<'password' | 'passkey' | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function run(kind: 'password' | 'passkey', action: () => Promise<void>) {
    setPending(kind);
    setError(null);
    try {
      await action();
    } catch (e) {
      setError(errorMessage(e));
      setPending(null);
    }
  }

  function submit(e: FormEvent) {
    e.preventDefault();
    void run('password', async () => {
      try {
        await signInWithPassword(username, password);
      } catch (err) {
        // Most often a typo: ready for the next try, and the error above the keyboard is announced
        setPassword('');
        document.getElementById('login-password')?.focus();
        throw err;
      }
    });
  }

  return (
    <div className={styles.login}>
      <AppLogo size={56} />
      <h2>{instanceName}</h2>
      <p>Sign in to access the network dashboard.</p>
      <div className={styles.methods}>
        {error && <Notice tone="error">{error}</Notice>}
        {localSignIn && (
          <form className={styles.form} onSubmit={submit} aria-label="Sign in with a password">
            <Input label="User name" value={username} onChange={e => setUsername(e.target.value)} autoComplete="username webauthn" autoCapitalize="none" spellCheck={false} required />
            <Input id="login-password" label="Password" type="password" value={password} onChange={e => setPassword(e.target.value)} autoComplete="current-password" required />
            <Button type="submit" size="large" disabled={pending !== null}>{pending === 'password' ? 'Signing in…' : 'Sign in'}</Button>
          </form>
        )}
        {!localSignIn && !oidcEnabled && (
          <Notice tone="warning">No way to sign in is set up. Ask an administrator, or check the server&apos;s sign-in settings.</Notice>
        )}
        {localSignIn && (passkeysSupported() || oidcEnabled) && <div className={styles.or} aria-hidden="true">or</div>}
        {localSignIn && passkeysSupported() && (
          <Button variant="secondary" size="large" disabled={pending !== null} onClick={() => void run('passkey', signInWithPasskey)}>
            <MdiIcon path={mdiFingerprint} size={18} />
            {pending === 'passkey' ? 'Waiting for your passkey…' : 'Sign in with a passkey'}
          </Button>
        )}
        {oidcEnabled && (
          <Button variant={localSignIn ? 'secondary' : 'primary'} size="large" disabled={pending !== null} onClick={signIn}>
            <MdiIcon path={mdiLogin} size={18} />
            {localSignIn ? 'Sign in with single sign-on' : 'Sign in'}
          </Button>
        )}
      </div>
    </div>
  );
}
