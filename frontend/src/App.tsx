import { BrowserRouter, Routes, Route } from 'react-router';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { AuthProvider } from './hooks/useAuth';
import { ThemeProvider } from './hooks/useTheme';
import { ToastProvider } from './components/Toast';
import { Layout } from './components/Layout';
import { DashboardPage } from './pages/DashboardPage';
import { ClientsPage } from './pages/ClientsPage';
import { TrafficPage } from './pages/TrafficPage';
import { ConnectionsPage } from './pages/ConnectionsPage';
import { MapPage } from './pages/MapPage';
import { TopologyPage } from './pages/TopologyPage';
import { DnsPage } from './pages/DnsPage';
import { WatchdogPage } from './pages/WatchdogPage';
import { LogsPage } from './pages/LogsPage';
import { ReportsPage } from './pages/ReportsPage';
import { SettingsPage } from './pages/SettingsPage';

const queryClient = new QueryClient({
  defaultOptions: { queries: { staleTime: 3_000 } },
});

export default function App() {
  return (
    <QueryClientProvider client={queryClient}>
      <ThemeProvider>
        <ToastProvider>
          <AuthProvider>
            <BrowserRouter>
              <Routes>
                <Route element={<Layout />}>
                  <Route index element={<DashboardPage />} />
                  <Route path="clients" element={<ClientsPage />} />
                  <Route path="traffic" element={<TrafficPage />} />
                  <Route path="connections" element={<ConnectionsPage />} />
                  <Route path="map" element={<MapPage />} />
                  <Route path="topology" element={<TopologyPage />} />
                  <Route path="dns" element={<DnsPage />} />
                  <Route path="watchdog" element={<WatchdogPage />} />
                  <Route path="logs" element={<LogsPage />} />
                  <Route path="reports" element={<ReportsPage />} />
                  <Route path="settings" element={<SettingsPage />} />
                </Route>
              </Routes>
            </BrowserRouter>
          </AuthProvider>
        </ToastProvider>
      </ThemeProvider>
    </QueryClientProvider>
  );
}
