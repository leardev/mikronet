import { Button, Notice, SegmentedControl } from '../ui';
import { Fingerprint } from './shared';
import { DocsLink } from '../DocsLink';
import styles from './RouterOsDeviceModal.module.css';

/**
 * How MikroNet trusts the UniFi console's HTTPS certificate: a trusted CA, or a pinned self-signed
 * certificate. Shows the certificate seen while fetching the sites, or the one already pinned.
 */
export function UnifiCertificateField({ pinned, onPinnedChange, seen, unconfirmed, mustFetch, saved, forgetting, onForget, onKeep }: {
  pinned: boolean;
  onPinnedChange: (pinned: boolean) => void;
  /** Fingerprint the console presented when the sites were fetched */
  seen: string | null;
  /** The saved API key was withheld until `seen` is confirmed */
  unconfirmed?: boolean;
  /** Saving needs a fetched certificate first */
  mustFetch?: boolean;
  /** Fingerprint already pinned (editing) */
  saved?: string | null;
  forgetting?: boolean;
  onForget?: () => void;
  /** Undo `onForget` */
  onKeep?: () => void;
}) {
  const current = saved && !forgetting ? saved : null;
  return (
    <div className={styles.field}>
      <span className={styles.label}>Certificate</span>
      <SegmentedControl
        aria-label="Certificate"
        options={[{ value: 'ca', label: 'Signed by a trusted CA' }, { value: 'pinned', label: 'Self-signed' }]}
        value={pinned ? 'pinned' : 'ca'}
        onChange={v => onPinnedChange(v === 'pinned')}
      />
      <DocsLink page="unifi.md#certificates" topic="UniFi certificates" />
      {!pinned && <p className={styles.help}>The console's certificate must be signed by a CA this server trusts and name the API host.</p>}
      {pinned && current && <>
        <Fingerprint hex={current} label="Pinned SHA-256" />
        {onForget && <Button variant="secondary" size="small" onClick={onForget}>Forget pinned certificate</Button>}
      </>}
      {pinned && !current && seen && <>
        <Fingerprint hex={seen} label="Presented SHA-256" />
        {unconfirmed ? (
          <p className={styles.help}>
            MikroNet hasn't sent the saved API key yet. Compare this with the certificate on the console. If it matches,
            click Fetch again to trust it and load the sites.
          </p>
        ) : (
          <p className={styles.help}>Compare this with the certificate on the console before you save. MikroNet will refuse any other certificate.</p>
        )}
      </>}
      {pinned && mustFetch && <Notice tone="info">Click Fetch to check the console's certificate, then save to pin it.</Notice>}
      {pinned && !current && !seen && !mustFetch && (
        <p className={styles.help}>
          MikroNet remembers the console's certificate the first time it connects and refuses any other certificate afterwards.
          Click Fetch to see it now.
        </p>
      )}
      {pinned && forgetting && onKeep && <Button variant="secondary" size="small" onClick={onKeep}>Keep pinned certificate</Button>}
    </div>
  );
}

/** Shown when the console presented another certificate than the pinned one. */
export function UnifiCertificateChangedNotice() {
  return (
    <Notice tone="error" title="Certificate changed">
      The console presented a different certificate than the pinned one, so MikroNet can't poll it. If you renewed the
      console's certificate, forget the pinned one and click Fetch to check and pin the new one. Otherwise someone may be
      intercepting the connection.
    </Notice>
  );
}
