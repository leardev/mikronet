import { BrowserRouter, Routes, Route } from 'react-router-dom';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { Layout } from './components/Layout';
import { DashboardPage } from './pages/DashboardPage';
import { DevicesPage } from './pages/DevicesPage';
import { ClientsPage } from './pages/ClientsPage';
import { TrafficPage } from './pages/TrafficPage';
import { LatencyPage } from './pages/LatencyPage';
import { MapPage } from './pages/MapPage';
import { UnifiPage } from './pages/UnifiPage';

const queryClient = new QueryClient({
  defaultOptions: { queries: { refetchInterval: 5_000, staleTime: 3_000 } },
});

export default function App() {
  return (
    <QueryClientProvider client={queryClient}>
      <BrowserRouter>
        <Routes>
          <Route element={<Layout />}>
            <Route index element={<DashboardPage />} />
            <Route path="devices" element={<DevicesPage />} />
            <Route path="clients" element={<ClientsPage />} />
            <Route path="traffic" element={<TrafficPage />} />
            <Route path="latency" element={<LatencyPage />} />
            <Route path="map" element={<MapPage />} />
            <Route path="settings" element={<UnifiPage />} />
          </Route>
        </Routes>
      </BrowserRouter>
    </QueryClientProvider>
  );
}
