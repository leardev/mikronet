import { useQuery } from '@tanstack/react-query';
import { api, type GeoTrafficCountryDto } from '../api';
import { Card, EmptyState } from '../components/ui';
import { formatBytes } from '../utils';
import { Globe } from 'lucide-react';
import styles from './MapPage.module.css';

export function MapPage() {
  const { data: geoData, isLoading } = useQuery({ queryKey: ['geo-traffic'], queryFn: () => api.getGeoTraffic(24) });

  const maxBytes = geoData ? Math.max(...geoData.map((g) => g.txBytes + g.rxBytes), 1) : 1;

  return (
    <div className={styles.page}>
      <h1 className={styles.title}>Traffic Map</h1>

      {isLoading ? (
        <div className={styles.loading}>Loading...</div>
      ) : !geoData || geoData.length === 0 ? (
        <Card>
          <EmptyState icon={<Globe size={24} />} title="No geo traffic data" description="Country-level traffic data will appear once traffic analysis is running." />
        </Card>
      ) : (
        <>
          <Card title="Traffic by Country">
            <div className={styles.mapContainer}>
              <div className={styles.mapPlaceholder}>
                <Globe size={48} />
                <p>World map visualization</p>
                <p className={styles.mapHint}>
                  {geoData.length} {geoData.length === 1 ? 'country' : 'countries'} with traffic
                </p>
              </div>
              <div className={styles.countryBubbles}>
                {geoData.slice(0, 20).map((g) => (
                  <CountryBubble key={g.countryCode} data={g} maxBytes={maxBytes} />
                ))}
              </div>
            </div>
          </Card>

          <Card title="Country Breakdown">
            <div className={styles.tableWrap}>
              <table className={styles.table}>
                <thead>
                  <tr>
                    <th>Country</th>
                    <th>Upload</th>
                    <th>Download</th>
                    <th>Connections</th>
                    <th>Total</th>
                  </tr>
                </thead>
                <tbody>
                  {geoData.map((g) => (
                    <tr key={g.countryCode}>
                      <td className={styles.country}>
                        <span className={styles.countryCode}>{g.countryCode}</span>
                        {g.countryName ?? g.countryCode}
                      </td>
                      <td>{formatBytes(g.txBytes)}</td>
                      <td>{formatBytes(g.rxBytes)}</td>
                      <td>{g.connectionCount.toLocaleString()}</td>
                      <td className={styles.totalCell}>
                        <div className={styles.barWrap}>
                          <div
                            className={styles.bar}
                            style={{ width: `${((g.txBytes + g.rxBytes) / maxBytes) * 100}%` }}
                          />
                        </div>
                        {formatBytes(g.txBytes + g.rxBytes)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </Card>
        </>
      )}
    </div>
  );
}

function CountryBubble({ data, maxBytes }: { data: GeoTrafficCountryDto; maxBytes: number }) {
  const ratio = (data.txBytes + data.rxBytes) / maxBytes;
  const size = Math.max(24, Math.round(ratio * 64));

  return (
    <div className={styles.bubble} style={{ width: size, height: size }} title={`${data.countryName ?? data.countryCode}: ${formatBytes(data.txBytes + data.rxBytes)}`}>
      <span>{data.countryCode}</span>
    </div>
  );
}
