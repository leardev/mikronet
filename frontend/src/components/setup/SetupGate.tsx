import type { ReactNode } from 'react';
import { Navigate } from 'react-router';
import { useQuery } from '@tanstack/react-query';
import { mdiServerNetwork, mdiViewDashboard } from '@mdi/js';
import { api } from '../../api';
import { Card, EmptyState, SkeletonChart } from '../ui';
import { MdiIcon } from '../MdiIcon';
import { PageHeader } from '../PageHeader';
import { useAuth } from '../../hooks/useAuth';
import { useSetupState } from './setupState';
import styles from '../../pages/DashboardPage.module.css';

/**
 * Stands in front of the dashboard while MikroNet has no devices: admins go to the guided setup
 * (until they finish it or put it off), viewers learn that an admin has to set it up first.
 * While the devices load, the dashboard renders as usual, so the common case never waits; with no devices,
 * an admin sees a placeholder until the setup state is known, instead of an empty dashboard that then moves.
 */
export function SetupGate({ children }: { children: ReactNode }) {
  const { role } = useAuth();
  const isAdmin = role === 'admin';
  const { data: devices } = useQuery({ queryKey: ['devices'], queryFn: api.getDevices, enabled: !__DEMO__ });
  const empty = devices !== undefined && devices.length === 0;
  const { data: setup, isError } = useSetupState(isAdmin && empty && !__DEMO__);

  if (__DEMO__ || !empty) return children;
  if (isAdmin) {
    if (setup === undefined && !isError) return (
      <div className={styles.page}>
        <PageHeader title="Dashboard" icon={mdiViewDashboard} subtitle="Network overview" />
        <Card><SkeletonChart height={320} /></Card>
      </div>
    );
    return setup?.state === 'pending' ? <Navigate to="/setup" replace /> : children;
  }
  return (
    <div className={styles.page}>
      <PageHeader title="Dashboard" icon={mdiViewDashboard} subtitle="Network overview" />
      <Card>
        <EmptyState
          icon={<MdiIcon path={mdiServerNetwork} size={24} />}
          title="MikroNet isn't set up yet"
          description="An administrator needs to add the first router or switch. The dashboard fills in once it's polled."
        />
      </Card>
    </div>
  );
}
