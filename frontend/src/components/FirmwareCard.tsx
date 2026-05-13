import { useQuery } from '@tanstack/react-query';
import { api, type FirmwareStatusDto } from '../api';
import { Card, SkeletonTable } from './ui';
import { MdiIcon } from './MdiIcon';
import { mdiUpdate, mdiCheckCircle } from '@mdi/js';
import styles from './FirmwareCard.module.css';

export function FirmwareCard() {
  const { data, isLoading } = useQuery<FirmwareStatusDto>({
    queryKey: ['firmware-status'],
    queryFn: api.getFirmwareStatus,
  });

  if (isLoading) return <Card title="Firmware"><SkeletonTable cols={3} rows={3} /></Card>;

  if (!data) return null;

  return (
    <Card title="Firmware Status">
      <div className={styles.versions}>
        <div className={styles.versionBox}>
          <div className={styles.versionLabel}>Latest Stable</div>
          <div className={styles.versionValue}>{data.latestStable ?? <span className={styles.versionMissing}>Unknown</span>}</div>
        </div>
        <div className={styles.versionBox}>
          <div className={styles.versionLabel}>Latest LTS</div>
          <div className={styles.versionValue}>{data.latestLts ?? <span className={styles.versionMissing}>Unknown</span>}</div>
        </div>
      </div>

      <div className={styles.outdatedTitle}>Outdated Devices ({data.outdatedDevices.length})</div>

      {data.outdatedDevices.length === 0 ? (
        <div className={styles.noOutdated}>
          <MdiIcon path={mdiCheckCircle} size={16} /> All devices are up to date
        </div>
      ) : (
        <div className={styles.deviceList}>
          {data.outdatedDevices.map((d) => (
            <div key={d.deviceId} className={styles.deviceRow}>
              <span className={styles.deviceName}>
                <MdiIcon path={mdiUpdate} size={14} /> {d.name}
              </span>
              <span className={styles.deviceMeta}>
                <span>v{d.currentVersion}</span>
                {d.model && <span>{d.model}</span>}
              </span>
            </div>
          ))}
        </div>
      )}
    </Card>
  );
}
