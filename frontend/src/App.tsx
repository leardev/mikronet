import { lazy, Suspense, useEffect } from 'react';
import type { ComponentType, ReactNode } from 'react';
import { BrowserRouter, Navigate, Routes, Route, useLocation } from 'react-router';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { AuthProvider } from './hooks/useAuth';
import { ThemeProvider } from './components/ThemeProvider';
import { ToastProvider } from './components/Toast';
import { Layout } from './components/Layout';
import { TrafficArea } from './components/TrafficArea';
import { SkeletonPage, EmptyState } from './components/ui';
import { MdiIcon } from './components/MdiIcon';
import { mdiPuzzleRemoveOutline } from '@mdi/js';
import { useModules } from './hooks/useModules';
import { ApiError, type ModuleId } from './api';
import { SetupGate } from './components/setup/SetupGate';

/*
 * Each page is its own chunk: the first load no longer downloads every page (the Map page's 3D
 * globe alone is most of the bundle). The rest are prefetched once the browser is idle, so
 * clicking through the sidebar never waits on a download.
 */
type PageLoader = () => Promise<{ default: ComponentType }>;

// Declared loader types: with `satisfies`, TS 7 may infer a union for entries that lazy() rejects
const definePages = <K extends string>(loaders: Record<K, PageLoader>) => loaders;

const pageLoaders = definePages({
  dashboard: () => import('./pages/DashboardPage').then(m => ({ default: m.DashboardPage })),
  devices: () => import('./pages/DevicesPage').then(m => ({ default: m.DevicesPage })),
  device: () => import('./pages/DevicePage').then(m => ({ default: m.DevicePage })),
  clients: () => import('./pages/ClientsPage').then(m => ({ default: m.ClientsPage })),
  presence: () => import('./pages/PresencePage').then(m => ({ default: m.PresencePage })),
  traffic: () => import('./pages/TrafficPage').then(m => ({ default: m.TrafficPage })),
  connections: () => import('./pages/ConnectionsPage').then(m => ({ default: m.ConnectionsPage })),
  security: () => import('./pages/SecurityPage').then(m => ({ default: m.SecurityPage })),
  problems: () => import('./pages/ProblemsPage').then(m => ({ default: m.ProblemsPage })),
  map: () => import('./pages/MapPage').then(m => ({ default: m.MapPage })),
  topology: () => import('./pages/TopologyPage').then(m => ({ default: m.TopologyPage })),
  dns: () => import('./pages/DnsPage').then(m => ({ default: m.DnsPage })),
  watchdog: () => import('./pages/WatchdogPage').then(m => ({ default: m.WatchdogPage })),
  logs: () => import('./pages/LogsPage').then(m => ({ default: m.LogsPage })),
  reports: () => import('./pages/ReportsPage').then(m => ({ default: m.ReportsPage })),
  settings: () => import('./pages/SettingsPage').then(m => ({ default: m.SettingsPage })),
  account: () => import('./pages/AccountPage').then(m => ({ default: m.AccountPage })),
  setup: () => import('./pages/SetupPage').then(m => ({ default: m.SetupPage })),
});

const DashboardPage = lazy(pageLoaders.dashboard);
const DevicesPage = lazy(pageLoaders.devices);
const DevicePage = lazy(pageLoaders.device);
const ClientsPage = lazy(pageLoaders.clients);
const PresencePage = lazy(pageLoaders.presence);
const TrafficPage = lazy(pageLoaders.traffic);
const ConnectionsPage = lazy(pageLoaders.connections);
const SecurityPage = lazy(pageLoaders.security);
const ProblemsPage = lazy(pageLoaders.problems);
const MapPage = lazy(pageLoaders.map);
const TopologyPage = lazy(pageLoaders.topology);
const DnsPage = lazy(pageLoaders.dns);
const WatchdogPage = lazy(pageLoaders.watchdog);
const LogsPage = lazy(pageLoaders.logs);
const ReportsPage = lazy(pageLoaders.reports);
const SettingsPage = lazy(pageLoaders.settings);
const AccountPage = lazy(pageLoaders.account);
const SetupPage = lazy(pageLoaders.setup);

/** Suspense per route, inside the layout, so the sidebar never blanks while a page chunk loads. */
function Page({ children }: { children: ReactNode }) {
  return <Suspense fallback={<SkeletonPage />}>{children}</Suspense>;
}

/** A page belonging to a switchable module; bookmarked links to a disabled one explain why it is gone. */
function ModulePage({ module, children }: { module: ModuleId; children: ReactNode }) {
  const enabled = useModules().isEnabled(module);
  if (enabled === undefined) return <SkeletonPage />;
  if (!enabled) {
    return (
      <EmptyState
        icon={<MdiIcon path={mdiPuzzleRemoveOutline} size={24} />}
        title="Module disabled"
        description="This section is turned off. An administrator can enable it under Settings → Modules."
      />
    );
  }
  return <Page>{children}</Page>;
}

/** The Problems page used to be called Incidents: keeps old bookmarks working. */
function IncidentsRedirect() {
  const params = new URLSearchParams(useLocation().search);
  const id = params.get('incident');
  if (id) {
    params.delete('incident');
    params.set('problem', id);
  }
  const search = params.toString();
  return <Navigate to={`/problems${search ? `?${search}` : ''}`} replace />;
}

function usePrefetchPages() {
  useEffect(() => {
    const prefetch = () => { for (const load of Object.values(pageLoaders)) void load(); };
    if ('requestIdleCallback' in window) {
      const id = window.requestIdleCallback(prefetch, { timeout: 4000 });
      return () => window.cancelIdleCallback(id);
    }
    const id = setTimeout(prefetch, 2000);
    return () => clearTimeout(id);
  }, []);
}

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      staleTime: 3_000,
      // React Query's default (3 retries, 1s/2s/4s backoff) kept skeletons up ~7s before showing an
      // error. A 4xx won't change on retry; a network/5xx blip gets one quick second chance.
      retry: (failureCount, error) =>
        !(error instanceof ApiError && error.status < 500) && failureCount < 1,
      retryDelay: 500,
    },
  },
});

export default function App() {
  usePrefetchPages();
  return (
    <QueryClientProvider client={queryClient}>
      <ThemeProvider>
        <ToastProvider>
          <AuthProvider>
            <BrowserRouter>
              <Routes>
                <Route element={<Layout />}>
                  <Route index element={<Page><SetupGate><DashboardPage /></SetupGate></Page>} />
                  <Route path="devices" element={<Page><DevicesPage /></Page>} />
                  <Route path="devices/:id" element={<Page><DevicePage /></Page>} />
                  <Route path="clients" element={<ModulePage module="clients"><ClientsPage /></ModulePage>} />
                  <Route path="presence" element={<ModulePage module="clients"><PresencePage /></ModulePage>} />
                  <Route element={<TrafficArea />}>
                    <Route path="traffic" element={<ModulePage module="traffic"><TrafficPage /></ModulePage>} />
                    <Route path="connections" element={<ModulePage module="connections"><ConnectionsPage /></ModulePage>} />
                    <Route path="map" element={<ModulePage module="map"><MapPage /></ModulePage>} />
                  </Route>
                  <Route path="security" element={<ModulePage module="security"><SecurityPage /></ModulePage>} />
                  <Route path="problems" element={<Page><ProblemsPage /></Page>} />
                  <Route path="incidents" element={<IncidentsRedirect />} />
                  <Route path="topology" element={<ModulePage module="topology"><TopologyPage /></ModulePage>} />
                  <Route path="dns" element={<ModulePage module="dns"><DnsPage /></ModulePage>} />
                  <Route path="watchdog" element={<ModulePage module="watchdog"><WatchdogPage /></ModulePage>} />
                  <Route path="logs" element={<ModulePage module="logs"><LogsPage /></ModulePage>} />
                  <Route path="reports" element={<ModulePage module="reports"><ReportsPage /></ModulePage>} />
                  <Route path="settings" element={<Page><SettingsPage /></Page>} />
                  <Route path="account" element={<Page><AccountPage /></Page>} />
                  <Route path="setup" element={<Page><SetupPage /></Page>} />
                </Route>
              </Routes>
            </BrowserRouter>
          </AuthProvider>
        </ToastProvider>
      </ThemeProvider>
    </QueryClientProvider>
  );
}
