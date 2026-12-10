import { mdiShieldAlertOutline } from '@mdi/js';
import { Tabs } from '../components/ui';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { TimeRangeSelector, useTimeRange } from '../components/TimeRangeSelector';
import { useUrlState } from '../hooks/useUrlState';
import { useAuth } from '../hooks/useAuth';
import styles from './SecurityPage.module.css';
import { FeedsTab } from './security/FeedsTab';
import { IncidentsTab } from './security/IncidentsTab';
import { MutesTab } from './security/MutesTab';
import { RulesTab } from './security/RulesTab';

type Tab = 'incidents' | 'mutes' | 'rules' | 'feeds';

export function SecurityPage() {
  const [hours, setHours] = useTimeRange();
  const [tab, setTab] = useUrlState<Tab>('tab', 'incidents');
  const { role } = useAuth();
  const isAdmin = role === 'admin';

  return (
    <div className={styles.page}>
      <PageHeader title="Security" icon={mdiShieldAlertOutline} subtitle="Intrusion detection — what happened, when">
        {tab === 'incidents' && <TimeRangeSelector value={hours} onChange={setHours} />}
        <RefreshButton queryKeys={['ids']} />
      </PageHeader>

      <Tabs
        value={tab}
        onChange={setTab}
        items={[
          { id: 'incidents', label: 'Incidents' },
          { id: 'mutes', label: 'Mutes' },
          { id: 'rules', label: 'Rules' },
          { id: 'feeds', label: 'Threat intel & sources' },
        ]}
      />

      {tab === 'incidents' && <IncidentsTab hours={hours} isAdmin={isAdmin} />}
      {tab === 'mutes' && <MutesTab isAdmin={isAdmin} />}
      {tab === 'rules' && <RulesTab isAdmin={isAdmin} />}
      {tab === 'feeds' && <FeedsTab isAdmin={isAdmin} />}
    </div>
  );
}
