import { useMutation, useQueryClient } from '@tanstack/react-query';
import { api, errorMessage, type UpdateStatusDto } from '../api';
import { Button, Card, LoadError, Notice, Skeleton, Toggle } from './ui';
import { DOCS_URL, DocsLink } from './DocsLink';
import { UPDATE_STATUS_KEY, useUpdateStatus } from '../hooks/useUpdateStatus';
import { useToast } from '../hooks/useToast';
import { formatRelative } from '../utils';
import styles from '../pages/SettingsPage.module.css';

function installed({ currentVersion, commit }: UpdateStatusDto): string {
  if (currentVersion) return `v${currentVersion}`;
  return commit ? `development build (commit ${commit})` : 'development build';
}

/** Settings → General: the installed and the latest release, and whether MikroNet may ask GitHub for it. */
export function UpdatesCard() {
  const queryClient = useQueryClient();
  const toast = useToast();
  const { data: status, error, refetch } = useUpdateStatus();
  const store = (next: UpdateStatusDto) => queryClient.setQueryData(UPDATE_STATUS_KEY, next);
  const checkMut = useMutation({
    mutationFn: api.checkForUpdates,
    onSuccess: store,
    onError: (e) => toast.error(errorMessage(e)),
  });
  const toggleMut = useMutation({
    mutationFn: api.setUpdateChecks,
    onSuccess: (next) => {
      store(next);
      if (next.enabled) checkMut.mutate();
    },
    onError: (e) => toast.error(errorMessage(e)),
  });
  const busy = checkMut.isPending || toggleMut.isPending;

  return (
    <Card title="Updates" actions={<DocsLink page="settings.md#updates" topic="update checks" />}>
      {error && !status ? <LoadError what="the update status" error={error} onRetry={() => void refetch()} /> : !status ? <Skeleton height={240} /> : (
        <>
          <p className={`${styles.settingDesc} ${styles.cardIntro}`}>
            <strong>Installed:</strong> {installed(status)}
            {status.latestVersion && (
              <>
                <br />
                <strong>Latest release:</strong> v{status.latestVersion}
                {status.releasedAt && <span title={new Date(status.releasedAt).toLocaleString()}>, released {formatRelative(status.releasedAt)}</span>}
                {status.status === 'current' && '. This server is up to date.'}
              </>
            )}
          </p>
          {status.status === 'available' && (
            <Notice
              title={`MikroNet v${status.latestVersion} is available`}
              className={styles.updateNotice}
              actions={
                <>
                  <a href={status.releaseUrl!} target="_blank" rel="noopener noreferrer">Release notes<span className="sr-only"> (opens in a new tab)</span></a>
                  <a href={`${DOCS_URL}/installation.md#upgrading`} target="_blank" rel="noopener noreferrer">How to update<span className="sr-only"> (opens in a new tab)</span></a>
                </>
              }
            >
              Install it on the server. Reloading this page doesn't update MikroNet.
            </Notice>
          )}
          {status.status === 'unknown' && (
            <Notice title="Can't tell if this build is up to date" className={styles.updateNotice}>
              {status.commit
                ? "GitHub doesn't know the commit this build was made from."
                : <>This build doesn't know the commit it was made from. Build it with <code>scripts/compose.sh</code> to include it.</>}
            </Notice>
          )}
          {status.error && <Notice tone="error" title="The last update check failed" className={styles.updateNotice}>{status.error}</Notice>}
          <div className={styles.settingItem}>
            <div className={styles.settingInfo}>
              <div className={styles.settingHeader}>
                <span className={styles.settingLabel}>Check for updates</span>
                <span className={`${styles.settingStatus} ${status.enabled ? styles.enabled : styles.disabled}`}>{status.enabled ? 'On' : 'Off'}</span>
              </div>
              <p className={styles.settingDesc}>
                Asks GitHub for the latest release every 6 hours. GitHub sees this server's public IP address and
                MikroNet version, and for a development build possibly its commit. Nothing about your network or
                devices is sent, and nothing is installed. When off, no update checks are made.
              </p>
            </div>
            <Toggle aria-label="Check for updates" checked={status.enabled} disabled={busy} onChange={(on) => toggleMut.mutate(on)} />
          </div>
          {status.enabled && (
            <div className={styles.updateActions}>
              <Button variant="secondary" disabled={busy} onClick={() => checkMut.mutate()}>{checkMut.isPending ? 'Checking…' : 'Check now'}</Button>
              <span className={styles.settingDesc} role="status">
                {status.checkedAt
                  ? `${status.error ? 'Last successful check' : 'Last checked'} ${formatRelative(status.checkedAt)}`
                  : status.error ? 'No successful check yet' : 'Not checked yet'}
              </span>
            </div>
          )}
        </>
      )}
    </Card>
  );
}
