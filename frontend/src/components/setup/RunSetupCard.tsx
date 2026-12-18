import { useNavigate } from 'react-router';
import { Button, Card } from '../ui';
import styles from '../../pages/SettingsPage.module.css';

/** Settings → General: opens the guided setup again (admins; the Settings page is admin-only). */
export function RunSetupCard() {
  const navigate = useNavigate();
  if (__DEMO__) return null;
  return (
    <Card title="Guided setup">
      <div className={styles.settingItem}>
        <div className={styles.settingInfo}>
          <p className={styles.settingDesc}>
            Walks you through adding a device, the world map and alerts. Nothing you've set up is changed.
          </p>
        </div>
        <Button variant="secondary" onClick={() => navigate('/setup')}>Run setup again</Button>
      </div>
    </Card>
  );
}
