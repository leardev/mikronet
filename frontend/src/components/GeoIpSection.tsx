import { useState, type ReactNode } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { api, errorMessage } from '../api';
import { Card, Button, Input, Skeleton, LoadError, Notice } from './ui';
import { DocsLink } from './DocsLink';
import { useAuth } from '../hooks/useAuth';
import { useToast } from '../hooks/useToast';
import { formatRelative } from '../utils';
import { GEOIP_STATUS_KEY } from './geoipStatus';
import styles from '../pages/SettingsPage.module.css';

/**
 * The IPinfo token: from the server environment (read-only here) or saved by an admin, encrypted.
 * `embedded` leaves out the card, for the guided setup.
 */
export function GeoIpSection({ embedded = false }: { embedded?: boolean }) {
  const queryClient = useQueryClient();
  const toast = useToast();
  const isAdmin = useAuth().role === 'admin';
  const { data: status, error, refetch } = useQuery({
    queryKey: GEOIP_STATUS_KEY,
    queryFn: api.getGeoIpStatus,
    enabled: isAdmin,
    // While the first download with a token is under way
    refetchInterval: (q) => {
      const s = q.state.data;
      return s && s.tokenSource !== 'none' && !s.databaseLoaded && !s.downloadError ? 5000 : false;
    },
  });
  const [draft, setDraft] = useState('');
  const saveMut = useMutation({
    mutationFn: (token: string) => api.setGeoIpToken(token),
    onSuccess: (next, token) => {
      queryClient.setQueryData(GEOIP_STATUS_KEY, next);
      setDraft('');
      toast.success(token ? 'IPinfo token saved. Downloading the database…' : 'IPinfo token removed. The current database stays in use.');
    },
  });
  if (!isAdmin) return null;

  const downloading = status && status.tokenSource !== 'none' && !status.databaseLoaded && !status.downloadError;
  const frame = (body: ReactNode) => embedded ? body : <Card title="GeoIP" actions={<DocsLink page="geoip.md" topic="GeoIP" />}>{body}</Card>;
  return frame(
    <>
      <p className={`${styles.settingDesc} ${styles.cardIntro}`}>
        Country and network operator of every public address, for the Map, the Connections page and traffic
        classification. MikroNet downloads the free IPinfo Lite database once a week; lookups stay on this server.
      </p>
      {error ? <LoadError what="the GeoIP status" error={error} onRetry={() => void refetch()} /> : !status ? <Skeleton height={72} /> : (
        <>
          <p className={`${styles.settingDesc} ${styles.cardIntro}`}>
            <strong>Database:</strong>{' '}
            {status.databaseLoaded
              ? `loaded${status.databaseUpdatedAt ? `, updated ${formatRelative(status.databaseUpdatedAt)}` : ''}`
              : downloading ? 'downloading…' : status.tokenSource === 'none' ? 'not loaded. The map stays empty until you add a token.' : 'not loaded.'}
          </p>
          {status.downloadError && <Notice tone="error" className={styles.cardIntro}>{status.downloadError}</Notice>}
          {status.tokenSource === 'env' ? (
            <p className={styles.settingDesc}>
              The token is set in the server environment (<code>IPINFO_TOKEN</code>). Change or remove it there and restart the backend.
            </p>
          ) : (
            <>
              <p className={`${styles.settingDesc} ${styles.cardIntro}`}>
                {status.tokenSource === 'settings' ? 'A token is saved. ' : 'Get a free token at '}
                {status.tokenSource === 'none' && <><a href="https://ipinfo.io/signup" target="_blank" rel="noopener noreferrer">ipinfo.io/signup</a>. </>}
                It's stored encrypted and never shown again. You can also set it as <code>IPINFO_TOKEN</code> in the server environment.
              </p>
              <div className={styles.tokenField}>
                <Input
                  label="IPinfo token"
                  type="password"
                  autoComplete="off"
                  value={draft}
                  placeholder={status.tokenSource === 'settings' ? 'Enter a new token to replace it' : 'Paste your token'}
                  onChange={(e) => setDraft(e.target.value)}
                  error={saveMut.isError ? errorMessage(saveMut.error) : undefined}
                />
              </div>
              <div className={styles.tokenActions}>
                <Button disabled={!draft.trim() || saveMut.isPending} onClick={() => saveMut.mutate(draft.trim())}>
                  Save token
                </Button>
                {status.tokenSource === 'settings' && (
                  <Button variant="secondary" disabled={saveMut.isPending} onClick={() => saveMut.mutate('')}>
                    Remove token
                  </Button>
                )}
              </div>
            </>
          )}
        </>
      )}
    </>
  );
}
