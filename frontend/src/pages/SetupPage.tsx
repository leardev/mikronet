import { useEffect, useRef } from 'react';
import { Link, Navigate, useNavigate } from 'react-router';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { mdiRocketLaunchOutline, mdiCheck, mdiServerNetwork } from '@mdi/js';
import { api, errorMessage, type DeviceDto, type SetupState } from '../api';
import { Button, Card, EmptyState, Notice, SkeletonTable, StatusBadge, DeviceTypeIcon } from '../components/ui';
import { MdiIcon } from '../components/MdiIcon';
import { PageHeader } from '../components/PageHeader';
import { DeviceManagementProvider, useDeviceManagement } from '../components/device/DeviceManagement';
import { useIsAdmin } from '../components/device/shared';
import { useSetUrlState, useUrlState } from '../hooks/useUrlState';
import { useToast } from '../hooks/useToast';
import { GeoIpSection } from '../components/GeoIpSection';
import { GEOIP_STATUS_KEY } from '../components/geoipStatus';
import { SETUP_STATE_KEY, useSetupState } from '../components/setup/setupState';
import styles from './SetupPage.module.css';

const STEPS = [
  { id: 'welcome', label: 'Welcome' },
  { id: 'device', label: 'First device' },
  { id: 'geoip', label: 'World map' },
  { id: 'alerts', label: 'Alerts' },
  { id: 'done', label: 'Done' },
] as const;
type StepId = typeof STEPS[number]['id'];

/** Guided first-run setup (admins): first device, GeoIP and a pointer to alerts. */
export function SetupPage() {
  const isAdmin = useIsAdmin();
  if (__DEMO__ || !isAdmin) return <Navigate to="/" replace />;
  return <DeviceManagementProvider><SetupWizard /></DeviceManagementProvider>;
}

function SetupWizard() {
  const navigate = useNavigate();
  const toast = useToast();
  const queryClient = useQueryClient();
  const [rawStep] = useUrlState<StepId>('step', 'welcome');
  const setUrl = useSetUrlState();
  const index = Math.max(0, STEPS.findIndex(s => s.id === rawStep));
  const step = STEPS[index].id;
  const { data: devices, isLoading: devicesLoading } = useQuery({ queryKey: ['devices'], queryFn: api.getDevices, refetchInterval: 5_000 });
  const { data: geoip } = useQuery({ queryKey: GEOIP_STATUS_KEY, queryFn: api.getGeoIpStatus });
  // Run again from Settings after it was finished or put off: leaving changes nothing
  const rerun = (useSetupState(true).data?.state ?? 'pending') !== 'pending';
  const hasDevice = (devices?.length ?? 0) > 0;

  // Moves focus to the new step's heading so keyboard and screen-reader users start at its top
  const headingRef = useRef<HTMLHeadingElement>(null);
  const firstRender = useRef(true);
  useEffect(() => {
    if (firstRender.current) { firstRender.current = false; return; }
    headingRef.current?.focus();
  }, [step]);

  const finishMut = useMutation({
    mutationFn: ({ state }: { state: SetupState; to: string }) => api.setSetupState(state),
    onSuccess: (next, { state, to }) => {
      queryClient.setQueryData(SETUP_STATE_KEY, next);
      toast.success(state === 'completed' ? 'Setup complete' : 'Setup put off. Run it again any time from Settings → General.');
      navigate(to);
    },
    onError: (e) => toast.error(`Couldn't save the setup progress: ${errorMessage(e)}`),
  });

  // Each step is a history entry, so the browser's Back goes to the previous step
  const go = (to: number) => setUrl({ step: to === 0 ? null : STEPS[to].id }, { push: true });
  const optional = step === 'geoip' || step === 'alerts';
  const skippable = step === 'geoip' ? geoip?.tokenSource === 'none' : false;

  return (
    <div className={styles.page}>
      <PageHeader title="Set up MikroNet" icon={mdiRocketLaunchOutline} subtitle="A few steps to your first dashboard">
        {step !== 'done' && (
          <Button variant="secondary" disabled={finishMut.isPending} onClick={() => rerun ? navigate('/') : finishMut.mutate({ state: 'dismissed', to: '/' })}>
            {rerun ? 'Exit setup' : 'Set up later'}
          </Button>
        )}
      </PageHeader>

      <div>
        <p className={styles.stepCount}>Step {index + 1} of {STEPS.length}: {STEPS[index].label}</p>
        <ol className={styles.steps} aria-label="Setup progress">
          {STEPS.map((s, i) => (
            <li key={s.id} className={`${styles.step} ${i < index ? styles.stepDone : ''} ${i === index ? styles.stepCurrent : ''}`} aria-current={i === index ? 'step' : undefined}>
              <span className={styles.stepMarker} aria-hidden="true">{i < index ? <MdiIcon path={mdiCheck} size={14} /> : i + 1}</span>
              <span className={styles.stepLabel}>{s.label}{i < index && <span className="sr-only"> (done)</span>}</span>
            </li>
          ))}
        </ol>
      </div>

      <Card>
        <section aria-labelledby="setup-step-heading" className={styles.body}>
          <h2 id="setup-step-heading" ref={headingRef} tabIndex={-1} className={styles.heading}>
            {HEADINGS[step]}{optional && <span className={styles.optional}> (optional)</span>}
          </h2>
          {step === 'welcome' && <WelcomeStep />}
          {step === 'device' && <DeviceStep devices={devices} loading={devicesLoading} />}
          {step === 'geoip' && <GeoIpStep />}
          {step === 'alerts' && <AlertsStep />}
          {step === 'done' && <DoneStep deviceCount={devices?.length ?? 0} geoipReady={!!geoip && geoip.tokenSource !== 'none'} onBackToDevice={() => go(1)} />}
        </section>

        <div className={styles.footer}>
          {index > 0 && <Button variant="secondary" onClick={() => go(index - 1)}>Back</Button>}
          <span className={styles.spacer} />
          {step === 'device' && !hasDevice && !devicesLoading && (
            <span id="setup-next-hint" className={styles.footerHint}>Add a device to continue, or choose Set up later.</span>
          )}
          {step === 'done' ? (
            <>
              <Button variant="secondary" disabled={!hasDevice || finishMut.isPending} onClick={() => finishMut.mutate({ state: 'completed', to: '/devices' })}>
                Finish and open Devices
              </Button>
              <Button disabled={!hasDevice || finishMut.isPending} onClick={() => finishMut.mutate({ state: 'completed', to: '/' })}>
                Finish and open Dashboard
              </Button>
            </>
          ) : (
            <Button
              disabled={step === 'device' && !hasDevice}
              aria-describedby={step === 'device' && !hasDevice ? 'setup-next-hint' : undefined}
              onClick={() => go(index + 1)}
            >
              {step === 'welcome' ? 'Get started' : skippable ? 'Skip for now' : 'Next'}
            </Button>
          )}
        </div>
      </Card>
    </div>
  );
}

const HEADINGS: Record<StepId, string> = {
  welcome: 'Welcome to MikroNet',
  device: 'Add your first device',
  geoip: 'Turn on the world map',
  alerts: 'Get alerts',
  done: "You're all set",
};

function WelcomeStep() {
  return (
    <>
      <p className={styles.text}>
        MikroNet watches your MikroTik routers and switches: device health, clients, traffic by application and country,
        latency and security events, all on this server.
      </p>
      <p className={styles.text}>You'll need:</p>
      <ul className={styles.needs}>
        <li><strong>Your router's address</strong>, for example 192.168.88.1, with the RouterOS API service turned on.</li>
        <li><strong>A RouterOS user for MikroNet</strong>. Read access is enough. The form can create a script that prepares the user and a certificate for you.</li>
        <li><strong>An IPinfo token</strong> for the world map (optional, free).</li>
      </ul>
      <p className={styles.muted}>Takes about five minutes. You can stop any time and continue later from Settings → General.</p>
    </>
  );
}

function DeviceStep({ devices, loading }: { devices: DeviceDto[] | undefined; loading: boolean }) {
  const manage = useDeviceManagement();
  return (
    <>
      <p className={styles.text}>
        Start with your main router. Use <strong>Test connection</strong> in the form to check the address, port and credentials
        before you add it. If the test fails, the form tells you what to change on the router.
      </p>
      {manage?.notices}
      {loading ? <SkeletonTable cols={3} rows={1} /> : devices && devices.length > 0 ? (
        <>
          <ul className={styles.deviceList} aria-label="Added devices">
            {devices.map(d => (
              <li key={d.id} className={styles.deviceRow}>
                <DeviceTypeIcon deviceType={d.deviceType} size={16} />
                <span className={styles.deviceName}>{d.name}</span>
                <span className={`mono ${styles.muted}`}>{d.host}</span>
                <StatusBadge status={d.status} />
              </li>
            ))}
          </ul>
          <div className={styles.addMore}>{manage?.addButton}</div>
        </>
      ) : (
        <EmptyState compact icon={<MdiIcon path={mdiServerNetwork} size={24} />} title="No devices yet" description="Add a RouterOS, SwitchOS or TP-Link device, or connect a UniFi controller.">
          {manage?.addButton}
        </EmptyState>
      )}
    </>
  );
}

function GeoIpStep() {
  return (
    <>
      <GeoIpSection embedded />
      <p className={styles.muted}>Without a token everything else still works; only the country and operator columns stay empty.</p>
    </>
  );
}

function AlertsStep() {
  return (
    <>
      <p className={styles.text}>
        MikroNet can tell you when a device goes offline, the internet connection drops, latency rises or a new client joins.
        Choose what you want to hear about, and how, under Settings → Alerts.
      </p>
      <p className={styles.text}><Link to="/settings?tab=alerts" target="_blank" rel="noopener">Open alert settings (opens in a new tab)</Link></p>
      <p className={styles.muted}>The setup stays open here: continue with Next when you're done.</p>
    </>
  );
}

function DoneStep({ deviceCount, geoipReady, onBackToDevice }: { deviceCount: number; geoipReady: boolean; onBackToDevice: () => void }) {
  return (
    <>
      {deviceCount === 0 ? (
        <Notice tone="warning" title="No device yet" actions={<Button size="small" variant="secondary" onClick={onBackToDevice}>Add a device</Button>}>
          Add at least one device to finish the setup.
        </Notice>
      ) : (
        <p className={styles.text}>MikroNet is collecting data. The first numbers appear within a minute.</p>
      )}
      <dl className={styles.summary}>
        <dt>Devices</dt>
        <dd>{deviceCount === 0 ? 'None yet' : `${deviceCount} added`}</dd>
        <dt>World map</dt>
        <dd>{geoipReady ? 'IPinfo token set' : <>Not set up. Add a token later under <Link to="/settings?tab=traffic">Settings → Traffic</Link>.</>}</dd>
        <dt>Alerts</dt>
        <dd><Link to="/settings?tab=alerts">Settings → Alerts</Link></dd>
      </dl>
    </>
  );
}
