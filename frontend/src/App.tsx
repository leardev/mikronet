import { lazy, Suspense, useEffect } from 'react';
import type { ComponentType, ReactNode } from 'react';
import { BrowserRouter, Routes, Route } from 'react-router';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { AuthProvider } from './hooks/useAuth';
import { ThemeProvider } from './hooks/useTheme';
import { ToastProvider } from './components/Toast';
import { Layout } from './components/Layout';
import { SkeletonChart } from './components/ui';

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
  clients: () => import('./pages/ClientsPage').then(m => ({ default: m.ClientsPage })),
  traffic: () => import('./pages/TrafficPage').then(m => ({ default: m.TrafficPage })),
  connections: () => import('./pages/ConnectionsPage').then(m => ({ default: m.ConnectionsPage })),
  security: () => import('./pages/SecurityPage').then(m => ({ default: m.SecurityPage })),
  map: () => import('./pages/MapPage').then(m => ({ default: m.MapPage })),
  topology: () => import('./pages/TopologyPage').then(m => ({ default: m.TopologyPage })),
  dns: () => import('./pages/DnsPage').then(m => ({ default: m.DnsPage })),
  watchdog: () => import('./pages/WatchdogPage').then(m => ({ default: m.WatchdogPage })),
  logs: () => import('./pages/LogsPage').then(m => ({ default: m.LogsPage })),
  reports: () => import('./pages/ReportsPage').then(m => ({ default: m.ReportsPage })),
  settings: () => import('./pages/SettingsPage').then(m => ({ default: m.SettingsPage })),
});

const DashboardPage = lazy(pageLoaders.dashboard);
const ClientsPage = lazy(pageLoaders.clients);
const TrafficPage = lazy(pageLoaders.traffic);
const ConnectionsPage = lazy(pageLoaders.connections);
const SecurityPage = lazy(pageLoaders.security);
const MapPage = lazy(pageLoaders.map);
const TopologyPage = lazy(pageLoaders.topology);
const DnsPage = lazy(pageLoaders.dns);
const WatchdogPage = lazy(pageLoaders.watchdog);
const LogsPage = lazy(pageLoaders.logs);
const ReportsPage = lazy(pageLoaders.reports);
const SettingsPage = lazy(pageLoaders.settings);

/** Suspense per route, inside the layout, so the sidebar never blanks while a page chunk loads. */
function Page({ children }: { children: ReactNode }) {
  return <Suspense fallback={<SkeletonChart height={320} />}>{children}</Suspense>;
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
  defaultOptions: { queries: { staleTime: 3_000 } },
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
                  <Route index element={<Page><DashboardPage /></Page>} />
                  <Route path="clients" element={<Page><ClientsPage /></Page>} />
                  <Route path="traffic" element={<Page><TrafficPage /></Page>} />
                  <Route path="connections" element={<Page><ConnectionsPage /></Page>} />
                  <Route path="security" element={<Page><SecurityPage /></Page>} />
                  <Route path="map" element={<Page><MapPage /></Page>} />
                  <Route path="topology" element={<Page><TopologyPage /></Page>} />
                  <Route path="dns" element={<Page><DnsPage /></Page>} />
                  <Route path="watchdog" element={<Page><WatchdogPage /></Page>} />
                  <Route path="logs" element={<Page><LogsPage /></Page>} />
                  <Route path="reports" element={<Page><ReportsPage /></Page>} />
                  <Route path="settings" element={<Page><SettingsPage /></Page>} />
                </Route>
              </Routes>
            </BrowserRouter>
          </AuthProvider>
        </ToastProvider>
      </ThemeProvider>
    </QueryClientProvider>
  );
}
