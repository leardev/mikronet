import { Link } from 'react-router';
import { useQuery } from '@tanstack/react-query';
import { api, type FirmwareStatusDto } from '../api';
import { Card, SkeletonChart } from './ui';
import { MdiIcon } from './MdiIcon';
import { mdiArrowRight, mdiCheckCircle, mdiUpdate } from '@mdi/js';
import styles from './FirmwareCard.module.css';

/** RouterOS releases and the devices behind them: one line when all are current, a row per outdated device otherwise. */
export function FirmwareCard() {
  const { data, isLoading } = useQuery<FirmwareStatusDto>({
    queryKey: ['firmware-status'],
    queryFn: api.getFirmwareStatus,
  });

  if (isLoading) return <Card title="Firmware"><SkeletonChart height={60} /></Card>;
  if (!data) return null;

  const latest = data.latestStable;
  return (
    <Card title="Firmware">
      <div className={styles.releases}>
        <span>Stable <span className={styles.version}>{data.latestStable ?? 'unknown'}</span></span>
        <span>LTS <span className={styles.version}>{data.latestLts ?? 'unknown'}</span></span>
      </div>
      {data.outdatedDevices.length === 0 ? (
        <div className={styles.noOutdated}>
          <MdiIcon path={mdiCheckCircle} size={16} /> All devices are up to date
        </div>
      ) : (
        <div className={styles.deviceList}>
          {data.outdatedDevices.map((d) => (
            <Link key={d.deviceId} to={`/devices/${d.deviceId}`} className={styles.deviceRow}>
              <span className={styles.deviceName}>
                <MdiIcon path={mdiUpdate} size={14} /> {d.name}
              </span>
              <span className={styles.deviceMeta}>
                <span className={styles.version}>{d.currentVersion}</span>
                {latest && <><MdiIcon path={mdiArrowRight} size={12} /><span className={styles.version}>{latest}</span></>}
              </span>
            </Link>
          ))}
        </div>
      )}
    </Card>
  );
}
