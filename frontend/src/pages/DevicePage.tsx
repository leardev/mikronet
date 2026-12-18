import { useEffect, useMemo, useRef, useState } from 'react';
import { Link, useLocation, useNavigate, useParams, useSearchParams } from 'react-router';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import {
  mdiArrowLeft, mdiServerNetwork, mdiInformationOutline, mdiHeartPulse, mdiEthernet, mdiVpn, mdiSitemap, mdiSpeedometer,
  mdiWallFire, mdiHistory, mdiAlert, mdiAlertOctagon,
} from '@mdi/js';
import { api, ApiError, type DeviceDto, type InsightTab, type Issue } from '../api';
import { LIVE_FALLBACK_MS } from '../liveEvents';
import { Button, Card, EmptyState, Notice, Skeleton, SkeletonChart, StatusBadge, Tabs, DeviceTypeIcon, type TabItem } from '../components/ui';
import { MdiIcon } from '../components/MdiIcon';
import { HeaderActions } from '../components/HeaderOverflow';
import { RefreshButton } from '../components/RefreshButton';
import { usePageTitle } from '../hooks/usePageTitle';
import { formatUptime } from '../utils';
import { ConnectionCell } from '../components/device/DeviceCells';
import { useIsAdmin } from '../components/device/shared';
import { connectionState, errorCopy, formatDateTime, isRouterOs, TAB_OF_AREA } from '../components/device/deviceInsights';
import { CertChangedModal } from '../components/device/CertChangedModal';
import { OverviewTab } from '../components/device/tabs/OverviewTab';
import { HealthTab } from '../components/device/tabs/HealthTab';
import { PortsTab } from '../components/device/tabs/PortsTab';
import { VpnTab } from '../components/device/tabs/VpnTab';
import { RoutingTab } from '../components/device/tabs/RoutingTab';
import { QueuesTab } from '../components/device/tabs/QueuesTab';
import { FirewallTab } from '../components/device/tabs/FirewallTab';
import { ChangesTab } from '../components/device/tabs/ChangesTab';
import { MaintenanceBadge, MaintenanceButton } from '../components/Maintenance';
import styles from '../components/device/device.module.css';
import pageStyles from './DevicePage.module.css';

type Tab = 'overview' | InsightTab | 'changes';

const TAB_META: Record<Tab, { label: string; icon: string }> = {
  overview: { label: 'Overview', icon: mdiInformationOutline },
  health: { label: 'Health', icon: mdiHeartPulse },
  ports: { label: 'Ports', icon: mdiEthernet },
  vpn: { label: 'VPN', icon: mdiVpn },
  routing: { label: 'Routing', icon: mdiSitemap },
  queues: { label: 'Queues', icon: mdiSpeedometer },
  firewall: { label: 'Firewall', icon: mdiWallFire },
  changes: { label: 'Changes', icon: mdiHistory },
};

const ALL_TABS: Tab[] = ['overview', 'health', 'ports', 'vpn', 'routing', 'queues', 'firewall', 'changes'];

/** Tabs shown for a device: insight tabs only where they apply (§1.3). */
function visibleTabs(d: DeviceDto): Tab[] {
  if (!isRouterOs(d.deviceType)) return ['overview'];
  return ALL_TABS.filter(t => {
    if (t === 'overview' || t === 'changes') return true;
    const a = d.areas[t];
    if (t === 'health' || t === 'ports') return a !== 'unsupported';
    return a === 'available' || a === 'unavailable' || a === 'waiting';
  });
}

export function DevicePage() {
  const { id = '' } = useParams();
  const isAdmin = useIsAdmin();
  const navigate = useNavigate();
  const location = useLocation();
  const queryClient = useQueryClient();
  const [params, setParams] = useSearchParams();
  const tab = (params.get('tab') as Tab | null) ?? 'overview';
  const [certOpen, setCertOpen] = useState(false);

  const { data: device, isLoading, error, refetch } = useQuery({
    queryKey: ['device', id],
    queryFn: () => api.getDevice(id),
    refetchInterval: LIVE_FALLBACK_MS,
    retry: (count, e) => !(e instanceof ApiError && e.status === 404) && count < 2,
  });
  const routerOs = device ? isRouterOs(device.deviceType) : false;
  const { data: issues } = useQuery({
    queryKey: ['device-issues', id],
    queryFn: () => api.getDeviceIssues(id),
    enabled: routerOs,
    refetchInterval: 30_000,
  });
  usePageTitle(device?.name);

  // Keep the active tab visible in the scrolling tab strip after a deep link. Only the strip scrolls:
  // scrollIntoView would also scroll the page's own scroll containers sideways.
  const tabsRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const list = tabsRef.current?.querySelector<HTMLElement>('[role="tablist"]');
    const active = list?.querySelector<HTMLElement>('[aria-selected="true"]');
    if (!list || !active) return;
    const left = active.offsetLeft - list.offsetLeft;
    if (left < list.scrollLeft || left + active.offsetWidth > list.scrollLeft + list.clientWidth) list.scrollLeft = Math.max(0, left - 16);
  }, [tab, device?.id]);

  const tabItems = useMemo((): TabItem<Tab>[] => {
    if (!device) return [];
    const byTab = new Map<Tab, Issue[]>();
    for (const i of issues ?? []) {
      const t = TAB_OF_AREA[i.area];
      byTab.set(t, [...(byTab.get(t) ?? []), i]);
    }
    return visibleTabs(device).map(t => {
      const tabIssues = byTab.get(t) ?? [];
      const critical = tabIssues.some(i => i.severity === 'critical');
      const count = t === 'overview' || t === 'changes' ? undefined : device.areaCounts?.[t];
      return {
        id: t,
        label: TAB_META[t].label,
        icon: tabIssues.length ? (critical ? mdiAlertOctagon : mdiAlert) : TAB_META[t].icon,
        tone: tabIssues.length ? (critical ? 'error' : 'warning') : undefined,
        srText: tabIssues.length ? `, ${tabIssues.length} issue${tabIssues.length === 1 ? '' : 's'}` : undefined,
        count: count || undefined,
      };
    });
  }, [device, issues]);

  function setTab(next: Tab) {
    // Changing tab clears the tab-specific parameters
    setParams(next === 'overview' ? {} : { tab: next }, { replace: false });
    window.scrollTo({ top: 0 });
  }

  const backTo = (location.state as { from?: string } | null)?.from ?? '/devices';

  if (isLoading) {
    return (
      <div className={styles.page}>
        <Link to={backTo} className={pageStyles.back}><MdiIcon path={mdiArrowLeft} size={14} /> Devices</Link>
        <div className={pageStyles.header}>
          <div className={pageStyles.titleBlock}>
            <Skeleton width={260} height={28} />
            <Skeleton width={180} height={20} />
            <Skeleton width={320} height={14} />
          </div>
        </div>
        <div className={pageStyles.tabsSkeleton}>
          {[72, 64, 56, 48, 64, 56, 72].map((w, i) => <Skeleton key={i} width={w} height={24} style={{ borderRadius: 'var(--radius-sm)' }} />)}
        </div>
        <Card><SkeletonChart height={240} /></Card>
      </div>
    );
  }
  if (error && !device) {
    const notFound = error instanceof ApiError && error.status === 404;
    return (
      <EmptyState
        icon={<MdiIcon path={mdiServerNetwork} size={24} />}
        title={notFound ? 'Device not found' : 'Couldn\'t load this device'}
        description={notFound ? 'It may have been deleted.' : error.message}
      >
        {notFound
          ? <Button variant="secondary" size="small" onClick={() => navigate('/devices')}>Back to devices</Button>
          : <Button variant="secondary" size="small" onClick={() => refetch()}>Try again</Button>}
      </EmptyState>
    );
  }
  if (!device) return null;

  const conn = connectionState(device);
  const lastData = device.lastSeenAt;
  const issueCount = issues?.length ?? device.issues.count;
  const worst = device.issues.worst;
  const offline = device.status === 'Offline';
  const certChanged = conn === 'cert_changed';
  const otherError = device.status === 'Error' && !certChanged;

  return (
    <div className={styles.page}>
      <Link to={backTo} className={pageStyles.back}><MdiIcon path={mdiArrowLeft} size={14} /> Devices</Link>

      <div className={pageStyles.header}>
        <div className={pageStyles.titleBlock}>
          <div className={pageStyles.titleRow}>
            <DeviceTypeIcon deviceType={device.deviceType} size={24} className={pageStyles.typeIcon} />
            <h1 className={pageStyles.title}>{device.name}</h1>
          </div>
          <div className={pageStyles.badges}>
            <StatusBadge status={device.status} />
            {device.source !== 'UniFi' && <MaintenanceBadge deviceId={device.id} />}
            {routerOs && device.insightsState === 'ok' && issueCount > 0 && worst && (
              <Link to={`/devices/${id}`} className={pageStyles.badgeLink}>
                <StatusBadge status={`${issueCount} issue${issueCount === 1 ? '' : 's'}`} variant={worst === 'critical' ? 'error' : 'warning'} icon={worst === 'critical' ? mdiAlertOctagon : mdiAlert} />
              </Link>
            )}
            {isAdmin && certChanged
              ? <button type="button" className={pageStyles.badgeButton} onClick={() => setCertOpen(true)} aria-label={`Cert changed: review certificate for ${device.name}`}><ConnectionCell device={device} /></button>
              : <ConnectionCell device={device} />}
          </div>
          <div className={pageStyles.meta}>
            {[device.model, device.firmwareVersion && (routerOs ? `RouterOS ${device.firmwareVersion}` : device.firmwareVersion)].filter(Boolean).join(' · ')}
            {device.host && <> · <span className="mono">{device.host}</span></>}
            {device.uptimeSeconds ? <> · up {formatUptime(device.uptimeSeconds)}</> : null}
          </div>
        </div>
        <div className={pageStyles.actions}>
          {isAdmin && device.source !== 'UniFi' && <MaintenanceButton deviceId={device.id} />}
          {isAdmin && device.source !== 'UniFi' && (
            <Button variant="secondary" size="small" onClick={() => navigate(`/devices?edit=${device.id}`)}>Edit device</Button>
          )}
          {/* On mobile, Refresh goes into the top bar's menu */}
          <HeaderActions>
            <RefreshButton onRefresh={() => {
              for (const k of ['device', 'device-issues', 'device-health', 'device-ports', 'device-vpn', 'device-routing', 'device-queues', 'device-firewall', 'device-events', 'device-config']) {
                queryClient.invalidateQueries({ queryKey: [k, id] });
              }
            }} queryKeys={['device']} />
          </HeaderActions>
        </div>
      </div>

      {offline && !certChanged && (
        <Notice tone="info">{device.name} is offline. Showing the last data from {formatDateTime(lastData)}.</Notice>
      )}
      {certChanged && (
        <Notice
          tone="error"
          title="Certificate changed: polling stopped"
          actions={isAdmin ? <Button size="small" onClick={() => setCertOpen(true)}>Review certificate</Button> : undefined}
        >
          {device.name} presented a different certificate than the one MikroNet trusts. No data is collected until an administrator reviews it.
          {!isAdmin && <> Ask an administrator to review the new certificate.</>}
        </Notice>
      )}
      {otherError && device.lastErrorKind && (
        <DeviceErrorNotice device={device} isAdmin={isAdmin} />
      )}

      <div ref={tabsRef} className={pageStyles.tabsWrap}>
        <Tabs items={tabItems} value={tabItems.some(t => t.id === tab) ? tab : (ALL_TABS.includes(tab) ? null : 'overview')} onChange={setTab} />
      </div>

      <div role="tabpanel" aria-label={TAB_META[tab]?.label ?? 'Overview'}>
        {tab === 'health' ? <HealthTab device={device} />
          : tab === 'ports' ? <PortsTab device={device} />
          : tab === 'vpn' ? <VpnTab device={device} />
          : tab === 'routing' ? <RoutingTab device={device} />
          : tab === 'queues' ? <QueuesTab device={device} />
          : tab === 'firewall' ? <FirewallTab device={device} />
          : tab === 'changes' ? <ChangesTab device={device} />
          : <OverviewTab device={device} issues={issues} onReviewCert={() => setCertOpen(true)} />}
      </div>

      {isAdmin && <CertChangedModal device={device} open={certOpen} onClose={() => setCertOpen(false)} />}
    </div>
  );
}

function DeviceErrorNotice({ device, isAdmin }: { device: DeviceDto; isAdmin: boolean }) {
  const navigate = useNavigate();
  const copy = errorCopy(device.lastErrorKind, { host: device.host, port: device.port, useTls: device.useTls });
  return (
    <Notice
      tone="error"
      title={copy.title}
      actions={isAdmin ? <Button variant="secondary" size="small" onClick={() => navigate(`/devices?edit=${device.id}`)}>Edit connection</Button> : undefined}
    >
      {copy.body}
      {device.lastError && <code className={pageStyles.rawError}>{device.lastError.slice(0, 300)}</code>}
    </Notice>
  );
}
