import { type IdsSeverity } from '../../api';
import { MdiIcon } from '../../components/MdiIcon';
import styles from '../SecurityPage.module.css';
import { SEVERITY_META } from './shared';

export function SeverityIcon({ severity, size = 14 }: { severity: IdsSeverity; size?: number }) {
  const meta = SEVERITY_META[severity];
  return (
    <span className={`${styles.sevIcon} ${meta.className}`} title={meta.label} aria-label={meta.label}>
      <MdiIcon path={meta.icon} size={size} />
    </span>
  );
}
