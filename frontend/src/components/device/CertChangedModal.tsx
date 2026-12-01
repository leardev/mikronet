import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { api, ApiError, type DeviceDto } from '../../api';
import { Button, Modal, Notice, Skeleton } from '../ui';
import { useToast } from '../../hooks/useToast';
import { Fingerprint } from './shared';
import { formatDate, formatDateTime } from './deviceInsights';
import styles from './CertChangedModal.module.css';

/** Review a pinned device's new certificate and trust it, or keep polling blocked (§2.15). */
export function CertChangedModal({ device, open, onClose }: { device: Pick<DeviceDto, 'id' | 'name'>; open: boolean; onClose: () => void }) {
  const toast = useToast();
  const queryClient = useQueryClient();
  const [checked, setChecked] = useState(false);
  const [conflict, setConflict] = useState(false);
  const { data, isLoading, refetch } = useQuery({ queryKey: ['device-tls', device.id], queryFn: () => api.getDeviceTls(device.id), enabled: open });

  const trust = useMutation({
    mutationFn: (fp: string) => api.trustDeviceCertificate(device.id, fp),
    onSuccess: () => {
      toast.success(`New certificate trusted. Polling ${device.name} again.`);
      for (const k of ['devices', 'device', 'device-tls']) queryClient.invalidateQueries({ queryKey: [k] });
      close();
    },
    onError: (e) => {
      if (e instanceof ApiError && e.status === 409) {
        setConflict(true);
        setChecked(false);
        void refetch();
      } else {
        toast.error(e instanceof Error ? e.message : 'Couldn\'t trust the certificate');
      }
    },
  });

  function close() {
    setChecked(false);
    setConflict(false);
    onClose();
  }

  const presented = data?.presented;
  return (
    <Modal
      open={open}
      onClose={close}
      title={`Certificate changed — ${device.name}`}
      size="wide"
      footer={<>
        <Button variant="secondary" onClick={close}>Keep blocked</Button>
        <Button onClick={() => presented && trust.mutate(presented.fingerprintSha256)} disabled={!checked || !presented || trust.isPending}>
          {trust.isPending ? 'Trusting…' : 'Trust new certificate'}
        </Button>
      </>}
    >
      <div className={styles.body}>
        <Notice tone="error">
          MikroNet stopped polling {device.name} because it presented a different certificate than the one MikroNet trusts.
          This is expected after the certificate was recreated, or the router was reset or replaced. It can also mean someone is intercepting the connection.
        </Notice>
        {conflict && (
          <Notice tone="warning">The router presented yet another certificate while you were reviewing. Check the new details below.</Notice>
        )}
        {isLoading ? <Skeleton height={120} /> : (
          <div className={styles.compare}>
            <section className={styles.box} aria-label="Trusted until now">
              <h3 className={styles.boxTitle}>Trusted until now</h3>
              {data?.pinned ? <>
                <Fingerprint hex={data.pinned.fingerprintSha256} />
                <div className={styles.boxMeta}>Pinned {formatDate(data.pinned.pinnedAt)}</div>
              </> : <div className={styles.boxMeta}>No certificate pinned.</div>}
            </section>
            <section className={styles.box} aria-label="Presented now">
              <h3 className={styles.boxTitle}>Presented now</h3>
              {presented ? <>
                <Fingerprint hex={presented.fingerprintSha256} />
                <div className={styles.boxMeta}>First seen {formatDateTime(presented.firstSeenAt)}</div>
                {presented.subject && <div className={styles.boxMeta}>Subject {presented.subject}{presented.selfSigned ? ' · self-signed' : presented.issuer ? ` · issued by ${presented.issuer}` : ''}</div>}
              </> : <div className={styles.boxMeta}>Not available. The router hasn't answered since.</div>}
            </section>
          </div>
        )}
        <p className={styles.hint}>
          Check on the router before you continue: <code>/certificate print detail</code> (the fingerprint must match "Presented now"; RouterOS shows it without colons).
        </p>
        <label className={styles.check}>
          <input type="checkbox" checked={checked} onChange={e => setChecked(e.target.checked)} disabled={!presented} />
          I checked the new fingerprint on the router
        </label>
      </div>
    </Modal>
  );
}
