import { createContext, useContext, useState, useEffect, useCallback, useRef, type ReactNode } from 'react';
import { UserManager, WebStorageStateStore, User } from 'oidc-client-ts';
import { useQueryClient } from '@tanstack/react-query';
import { api, onUnauthorized, SESSION_KEY } from '../api';
import { signInWithPasskey as passkeyAssertion } from '../passkeys';

export interface AuthState {
  /** Whether the app requires authentication */
  authEnabled: boolean;
  /** Whether the user is authenticated */
  authenticated: boolean;
  /** Username from the identity provider */
  username: string | null;
  /** Full display name */
  fullName: string | null;
  /** Email address (used for Gravatar) */
  email: string | null;
  /** User role: 'admin' | 'viewer' | 'none' */
  role: string;
  /** An identity provider is configured (the sign-in screen offers it) */
  oidcEnabled: boolean;
  /** Local accounts exist (the sign-in screen offers a password and passkeys) */
  localSignIn: boolean;
  /** How the user signed in */
  account: 'local' | 'oidc' | 'apiKey' | null;
  /** Whether auth status is still loading */
  loading: boolean;
  /** Still loading because the server didn't answer several times in a row */
  serverUnreachable: boolean;
  /** Sign in via OIDC redirect */
  signIn: () => void;
  /** Sign in with a local account; throws ApiError with the server's reason */
  signInWithPassword: (username: string, password: string) => Promise<void>;
  /** Sign in with a passkey of this site; throws with the reason */
  signInWithPasskey: () => Promise<void>;
  /** Sign out and clear tokens */
  signOut: () => void;
  /** Raw access token for API calls */
  getAccessToken: () => string | null;
  /** Re-check auth config (call after saving OIDC settings) */
  reinitialize: () => void;
}

const AuthContext = createContext<AuthState | null>(null);

// eslint-disable-next-line react-refresh/only-export-components
export function useAuth(): AuthState {
  const ctx = useContext(AuthContext);
  if (!ctx) {
    return {
      authEnabled: false,
      authenticated: true,
      username: null,
      fullName: null,
      email: null,
      role: 'admin',
      oidcEnabled: false,
      localSignIn: false,
      account: null,
      loading: false,
      serverUnreachable: false,
      signIn: () => { },
      signInWithPassword: async () => { },
      signInWithPasskey: async () => { },
      signOut: () => { },
      getAccessToken: () => null,
      reinitialize: () => { },
    };
  }
  return ctx;
}

interface OidcFrontendConfig {
  enabled: boolean;
  authority: string | null;
  clientId: string | null;
}

type AuthStatus = import('../api').AuthStatusDto;
// Computed or functions: not part of the stored state
type NotStored = 'serverUnreachable' | 'signIn' | 'signInWithPassword' | 'signInWithPasskey' | 'signOut' | 'getAccessToken' | 'reinitialize';

/**
 * Drops the API data an older service worker (before mikronet-v3) cached, so the next person on this
 * browser can't read it. The current worker stores no API data.
 */
function clearOfflineData() {
  if ('caches' in window) caches.delete('mikronet-api-v1').catch(() => { /* nothing cached */ });
}

/** Shows another page without a reload. The router lives below this provider, so it learns of it from the event. */
function replacePage(path: string) {
  window.history.replaceState(window.history.state, '', path);
  window.dispatchEvent(new PopStateEvent('popstate', { state: window.history.state }));
}

/** The page the sign-in started on; only a path of this app, never another site. */
function returnPage(user: User): string {
  return typeof user.state === 'string' && /^\/(?![/\\])/.test(user.state) ? user.state : '/';
}

// Module-level singleton so StrictMode double-effects share one callback
let pendingCallback: Promise<User> | null = null;

export function AuthProvider({ children }: { children: ReactNode }) {
  const [state, setState] = useState<Omit<AuthState, NotStored>>({
    authEnabled: false,
    authenticated: true,
    username: null,
    fullName: null,
    email: null,
    role: 'admin',
    oidcEnabled: false,
    localSignIn: false,
    account: null,
    loading: true,
  });
  const [userManager, setUserManager] = useState<UserManager | null>(null);
  const [user, setUser] = useState<User | null>(null);
  const [initVersion, setInitVersion] = useState(0);
  const [retries, setRetries] = useState(0);
  const queryClient = useQueryClient();

  useEffect(() => {
    let cancelled = false;
    let retry: ReturnType<typeof setTimeout> | undefined;

    async function init() {
      try {
        const [oidcConfig, anonymous] = await Promise.all([
          fetch('/api/v1/auth/oidc-config').then(r => r.json() as Promise<OidcFrontendConfig>),
          fetch('/api/v1/auth/status').then(r => r.json() as Promise<AuthStatus>),
        ]);
        const oidcEnabled = !!(oidcConfig.enabled && oidcConfig.authority && oidcConfig.clientId);
        const modes = { oidcEnabled, localSignIn: anonymous.localSignIn };
        const returningFromIdp = new URLSearchParams(window.location.search).has('code');

        // A session from a password or passkey sign-in comes first
        const session = localStorage.getItem(SESSION_KEY);
        if (session && !returningFromIdp) {
          const res = await fetch('/api/v1/auth/status', { headers: { Authorization: `Bearer ${session}` } }).catch(() => null);
          // A server that is restarting doesn't end the session: stay loading and ask again
          if (!res?.ok) {
            if (!cancelled) retry = setTimeout(() => { setRetries(r => r + 1); setInitVersion(v => v + 1); }, 3000);
            return;
          }
          const status: AuthStatus = await res.json();
          if (status.authenticated && status.account === 'local') {
            if (!cancelled) {
              setUserManager(null);
              setState({ ...modes, authEnabled: true, authenticated: true, username: status.username, fullName: status.username, email: null, role: status.role, account: 'local', loading: false });
            }
            return;
          }
          localStorage.removeItem(SESSION_KEY);
        }

        if (oidcEnabled && oidcConfig.authority && oidcConfig.clientId) {
          const mgr = new UserManager({
            authority: oidcConfig.authority,
            client_id: oidcConfig.clientId,
            redirect_uri: `${window.location.origin}/`,
            post_logout_redirect_uri: `${window.location.origin}/`,
            silent_redirect_uri: `${window.location.origin}/silent-renew.html`,
            response_type: 'code',
            // offline_access requests a refresh token so sessions survive past access token expiry
            scope: 'openid profile email groups offline_access',
            userStore: new WebStorageStateStore({ store: window.localStorage }),
            automaticSilentRenew: true,
            // Must be well below the IdP's actual access token lifetime — oidc-client-ts
            // schedules the renew timer as (expires_in - this value). Authentik's default
            // access token validity is 5 minutes, so 300s here made the timer fire instantly
            // on every renewal, causing a tight refresh loop hitting /application/o/token/
            // every few seconds instead of once per token lifetime.
            accessTokenExpiringNotificationTimeInSeconds: 60,
          });

          // Log silent renew failures instead of silently dropping them
          mgr.events.addSilentRenewError((err) => {
            console.warn('[Auth] Silent renew failed:', err);
          });

          if (!cancelled) setUserManager(mgr);

          let currentUser: User | null = null;
          const params = new URLSearchParams(window.location.search);
          const hasCode = params.has('code') && params.has('state');

          if (hasCode) {
            // Deduplicate: first effect creates the promise, second awaits it
            if (!pendingCallback) {
              pendingCallback = mgr.signinRedirectCallback().then(
                signedIn => { replacePage(returnPage(signedIn)); return signedIn; },
                (err: unknown) => { replacePage(window.location.pathname); throw err; },
              );
            }
            try {
              currentUser = await pendingCallback;
            } catch (err) {
              console.warn('[Auth] callback failed:', err);
              currentUser = await mgr.getUser();
            } finally {
              pendingCallback = null;
            }
          } else {
            currentUser = await mgr.getUser();
          }

          // An expired token is renewed with the refresh token. Without one, oidc-client-ts would try a
          // hidden iframe instead, which identity providers that forbid framing block: the page
          // would wait for its timeout and then show the sign-in screen anyway, so show it right away.
          if (currentUser?.expired) {
            if (currentUser.refresh_token) {
              try {
                currentUser = await mgr.signinSilent();
              } catch (err) {
                console.warn('[Auth] Silent renew on load failed:', err);
                currentUser = null;
              }
            } else {
              // Nothing can renew it: forget it, so the next load doesn't take this path again
              await mgr.removeUser();
              currentUser = null;
            }
          }

          if (!cancelled) setUser(currentUser);

          if (currentUser?.access_token && !currentUser.expired) {
            const statusRes = await fetch('/api/v1/auth/status', {
              headers: { Authorization: `Bearer ${currentUser.access_token}` },
            });
            if (statusRes.ok) {
              const status: AuthStatus = await statusRes.json();
              if (!cancelled) {
                const profile = currentUser.profile;
                setState({
                  ...modes,
                  authEnabled: true,
                  authenticated: true,
                  username: status.username,
                  fullName: (profile.name as string) ?? status.username,
                  email: (profile.email as string) ?? null,
                  role: status.role,
                  account: 'oidc',
                  loading: false,
                });
              }
              return;
            }
          }

          // OIDC enabled but not authenticated — show login screen (don't auto-redirect)
          if (!cancelled) {
            setState({
              ...modes,
              account: null,
              authEnabled: true,
              authenticated: false,
              username: null,
              fullName: null,
              email: null,
              role: 'none',
              loading: false,
            });
          }
        } else {
          // No OIDC configured — check auth status (bootstrap or TEST_JWT_KEY mode)
          const existingToken = localStorage.getItem('test_jwt_token');
          const headers: Record<string, string> = existingToken
            ? { Authorization: `Bearer ${existingToken}` }
            : {};
          const statusRes = await fetch('/api/v1/auth/status', { headers });
          const status: AuthStatus = await statusRes.json();

          if (status.authEnabled && !status.authenticated && !existingToken) {
            // Try the test-token endpoint (only available when TEST_JWT_KEY is set)
            try {
              const tokenRes = await fetch('/api/v1/auth/test-token', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({ username: 'auto-admin', role: 'admin' }),
              });
              if (tokenRes.ok) {
                const { token } = await tokenRes.json();
                localStorage.setItem('test_jwt_token', token);
                const recheck = await fetch('/api/v1/auth/status', {
                  headers: { Authorization: `Bearer ${token}` },
                });
                const newStatus: AuthStatus = await recheck.json();
                if (!cancelled) {
                  setState({
                    ...modes,
                    account: newStatus.account,
                    authEnabled: true,
                    authenticated: newStatus.authenticated,
                    username: newStatus.username,
                    fullName: null,
                    email: null,
                    role: newStatus.role,
                    loading: false,
                  });
                }
                return;
              }
            } catch { /* fall through */ }
          }

          if (!cancelled) {
            setUserManager(null);
            setState({
              ...modes,
              account: status.account,
              authEnabled: status.authEnabled,
              authenticated: status.authenticated,
              username: status.username,
              fullName: null,
              email: null,
              role: status.role,
              loading: false,
            });
          }
        }
      } catch {
        // With a stored session, a server that can't be reached doesn't mean sign-in is off: ask again
        if (localStorage.getItem(SESSION_KEY)) {
          if (!cancelled) retry = setTimeout(() => { setRetries(r => r + 1); setInitVersion(v => v + 1); }, 3000);
          return;
        }
        if (!cancelled) {
          setState({
            authEnabled: false,
            authenticated: true,
            username: null,
            fullName: null,
            email: null,
            role: 'admin',
            oidcEnabled: false,
            localSignIn: false,
            account: null,
            loading: false,
          });
        }
      }
    }

    init();
    return () => { cancelled = true; clearTimeout(retry); };
  }, [initVersion]);

  const signIn = useCallback(() => {
    // The provider always returns to "/": remember the page, e.g. the incident an alert linked to
    const { pathname, search, hash } = window.location;
    userManager?.signinRedirect({ state: pathname + search + hash });
  }, [userManager]);

  const reinitialize = useCallback(() => {
    pendingCallback = null;
    setRetries(0);
    setState(s => ({ ...s, loading: true }));
    setInitVersion(v => v + 1);
  }, []);

  const startSession = useCallback((token: string) => {
    localStorage.setItem(SESSION_KEY, token);
    // A test token left from before would otherwise win once the session ends
    localStorage.removeItem('test_jwt_token');
    reinitialize();
  }, [reinitialize]);

  const signInWithPassword = useCallback(async (username: string, password: string) => {
    startSession((await api.signIn(username, password)).token);
  }, [startSession]);

  const signInWithPasskey = useCallback(async () => {
    startSession(await passkeyAssertion());
  }, [startSession]);

  const signOut = useCallback(async () => {
    if (localStorage.getItem(SESSION_KEY)) {
      try { await api.signOut(); } catch { /* the session ends here either way */ }
      localStorage.removeItem(SESSION_KEY);
      clearOfflineData();
      // Without a page load, what this account loaded would still be in memory for the next one
      queryClient.clear();
      reinitialize();
      return;
    }
    if (userManager) {
      // Remove user from store first to prevent redirect loops
      await userManager.removeUser();
      clearOfflineData();
      setUser(null);
      setState(s => ({ ...s, authenticated: false, username: null, fullName: null, email: null, role: 'none' }));
      try {
        await userManager.signoutRedirect();
      } catch {
        // If IdP signout fails, local signout is still done
      }
    }
  }, [userManager, reinitialize, queryClient]);

  const getAccessToken = useCallback(() => {
    return localStorage.getItem(SESSION_KEY) ?? user?.access_token ?? localStorage.getItem('test_jwt_token') ?? null;
  }, [user]);

  // A 401 from any API call means the session is gone: show the login screen right away
  // instead of letting every query fail on its own.
  const latest = useRef({ state, userManager, reinitialize });
  useEffect(() => { latest.current = { state, userManager, reinitialize }; });
  useEffect(() => onUnauthorized(() => {
    const { state: s, userManager: mgr, reinitialize: reinit } = latest.current;
    if (s.loading || !s.authenticated) return;
    clearOfflineData();
    if (localStorage.getItem(SESSION_KEY)) {
      // The session ended (expired, signed out elsewhere, account disabled)
      localStorage.removeItem(SESSION_KEY);
      queryClient.clear();
      latest.current.state = { ...s, loading: true };
      reinit();
    } else if (mgr) {
      setState(prev => ({ ...prev, authEnabled: true, authenticated: false, role: 'none' }));
    } else {
      // Bootstrap/test-token mode: drop the rejected token and ask the server again
      localStorage.removeItem('test_jwt_token');
      latest.current.state = { ...s, loading: true };
      reinit();
    }
  }), [queryClient]);

  return (
    <AuthContext.Provider value={{ ...state, serverUnreachable: state.loading && retries >= 2, signIn, signInWithPassword, signInWithPasskey, signOut, getAccessToken, reinitialize }}>
      {children}
    </AuthContext.Provider>
  );
}
