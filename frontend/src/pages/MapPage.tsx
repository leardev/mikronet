import { useState, useEffect, useMemo, useRef, useCallback } from 'react';
import { useQuery } from '@tanstack/react-query';
import Globe from 'react-globe.gl';
import { feature } from 'topojson-client';
import type { Topology } from 'topojson-specification';
import { api, type GeoTrafficCountryDto } from '../api';
import { Card, EmptyState } from '../components/ui';
import { formatBytes } from '../utils';
import { Globe as GlobeIcon, ChevronUp, ChevronDown } from 'lucide-react';
import { numericToAlpha2 } from '../countryCodeMap';
import styles from './MapPage.module.css';

const TOPO_URL = 'https://unpkg.com/world-atlas@2/countries-110m.json';

/** Convert ISO 3166-1 alpha-2 code to flag emoji via regional indicator symbols. */
function countryFlag(code: string): string {
  return [...code.toUpperCase()].map(c => String.fromCodePoint(0x1F1E6 - 65 + c.charCodeAt(0))).join('');
}

type GeoSortKey = 'country' | 'txBytes' | 'rxBytes' | 'connectionCount' | 'total';
type SortDir = 'asc' | 'desc';

function getGeoSortValue(g: GeoTrafficCountryDto, key: GeoSortKey): string | number {
  switch (key) {
    case 'country': return (g.countryName ?? g.countryCode).toLowerCase();
    case 'txBytes': return g.txBytes;
    case 'rxBytes': return g.rxBytes;
    case 'connectionCount': return g.connectionCount;
    case 'total': return g.txBytes + g.rxBytes;
    default: return 0;
  }
}

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type GlobeFeature = any;

export function MapPage() {
  const globeRef = useRef<any>(null);    // eslint-disable-line @typescript-eslint/no-explicit-any
  const containerRef = useRef<HTMLDivElement>(null);
  const [globeWidth, setGlobeWidth] = useState(800);
  const [countries, setCountries] = useState<GlobeFeature[]>([]);

  const [sortKey, setSortKey] = useState<GeoSortKey>('total');
  const [sortDir, setSortDir] = useState<SortDir>('desc');

  const { data: geoData, isLoading } = useQuery({
    queryKey: ['geo-traffic'],
    queryFn: () => api.getGeoTraffic(24),
    refetchInterval: 5_000,
  });

  // Load world polygons from TopoJSON
  useEffect(() => {
    fetch(TOPO_URL)
      .then(r => r.json())
      .then((topo: Topology) => {
        const geo = feature(topo, topo.objects.countries as any);    // eslint-disable-line @typescript-eslint/no-explicit-any
        const feats = (geo as any).features.map((f: GlobeFeature) => ({    // eslint-disable-line @typescript-eslint/no-explicit-any
          ...f,
          properties: { ...f.properties, alpha2: numericToAlpha2[f.id] ?? undefined },
        }));
        setCountries(feats);
      });
  }, []);

  // Center on Europe once polygons are ready
  useEffect(() => {
    if (globeRef.current && countries.length > 0) {
      globeRef.current.pointOfView({ lat: 50, lng: 10, altitude: 2.0 }, 0);
      const ctrl = globeRef.current.controls?.();
      if (ctrl) ctrl.autoRotate = false;
    }
  }, [countries]);

  // Track container width for responsive sizing
  useEffect(() => {
    const el = containerRef.current;
    if (!el) return;
    const obs = new ResizeObserver(([entry]) => setGlobeWidth(entry.contentRect.width));
    obs.observe(el);
    return () => obs.disconnect();
  }, []);

  // Build lookup maps from traffic data
  const { trafficMap, dataMap, maxConns } = useMemo(() => {
    const tMap = new Map<string, number>();
    const dMap = new Map<string, GeoTrafficCountryDto>();
    let max = 1;
    for (const g of geoData ?? []) {
      tMap.set(g.countryCode, g.connectionCount);
      dMap.set(g.countryCode, g);
      if (g.connectionCount > max) max = g.connectionCount;
    }
    return { trafficMap: tMap, dataMap: dMap, maxConns: max };
  }, [geoData]);

  // Polygon color — blue intensity by connection count
  const capColor = useCallback((feat: GlobeFeature) => {
    const a2 = feat.properties?.alpha2 as string | undefined;
    if (!a2) return '#1a1d21';
    const c = trafficMap.get(a2);
    if (!c) return '#1a1d21';
    const t = Math.log(1 + c) / Math.log(1 + maxConns);
    // Dark navy (#143c6e) → bright blue (#4da6ff)
    const r = Math.round(20 + t * (77 - 20));
    const g = Math.round(60 + t * (166 - 60));
    const b = Math.round(110 + t * (255 - 110));
    return `rgb(${r},${g},${b})`;
  }, [trafficMap, maxConns]);

  // Tooltip HTML
  const labelFn = useCallback((feat: GlobeFeature) => {
    const a2 = feat.properties?.alpha2 as string | undefined;
    const name = feat.properties?.name || a2 || 'Unknown';
    const d = a2 ? dataMap.get(a2) : null;
    const wrap = 'padding:8px 12px;background:#1c1e21;border:1px solid #2e3035;border-radius:6px;font-family:Inter,sans-serif;font-size:12px;color:#f0f1f2;line-height:1.7;min-width:160px';
    if (!d) return `<div style="${wrap}">${name}</div>`;
    return `<div style="${wrap}">` +
      `<div style="font-weight:600;font-size:13px;margin-bottom:2px">${d.countryName ?? name}</div>` +
      `<div style="color:#9ea3ad">Connections: <span style="color:#f0f1f2">${d.connectionCount.toLocaleString()}</span></div>` +
      `<div style="color:#9ea3ad">Download: <span style="color:#a78bfa">${formatBytes(d.rxBytes)}</span></div>` +
      `<div style="color:#9ea3ad">Upload: <span style="color:#4da6ff">${formatBytes(d.txBytes)}</span></div>` +
      `</div>`;
  }, [dataMap]);

  // Slightly raise highlighted countries
  const altFn = useCallback((feat: GlobeFeature) => {
    const a2 = feat.properties?.alpha2 as string | undefined;
    return a2 && trafficMap.has(a2) ? 0.01 : 0.004;
  }, [trafficMap]);

  // Table sorting
  const sorted = useMemo(() => {
    if (!geoData) return [];
    return [...geoData].sort((a, b) => {
      const av = getGeoSortValue(a, sortKey);
      const bv = getGeoSortValue(b, sortKey);
      let cmp = 0;
      if (typeof av === 'number' && typeof bv === 'number') cmp = av - bv;
      else cmp = String(av).localeCompare(String(bv));
      return sortDir === 'asc' ? cmp : -cmp;
    });
  }, [geoData, sortKey, sortDir]);

  function toggleSort(key: GeoSortKey) {
    if (sortKey === key) setSortDir(d => d === 'asc' ? 'desc' : 'asc');
    else { setSortKey(key); setSortDir(key === 'country' ? 'asc' : 'desc'); }
  }

  function SortHeader({ label, sortId, align }: { label: string; sortId: GeoSortKey; align?: 'right' }) {
    const active = sortKey === sortId;
    return (
      <th
        className={`${styles.sortable} ${align === 'right' ? styles.thRight : ''}`}
        onClick={() => toggleSort(sortId)}
      >
        <span className={styles.thContent}>
          {label}
          {active && (sortDir === 'asc' ? <ChevronUp size={12} /> : <ChevronDown size={12} />)}
        </span>
      </th>
    );
  }

  const maxBytes = geoData?.length ? Math.max(...geoData.map(g => g.txBytes + g.rxBytes), 1) : 1;

  return (
    <div className={styles.page}>
      <h1 className={styles.title}>Traffic Map</h1>

      {isLoading ? (
        <div className={styles.loading}>Loading...</div>
      ) : !geoData || geoData.length === 0 ? (
        <Card>
          <EmptyState icon={<GlobeIcon size={24} />} title="No geo traffic data" description="Country-level traffic data will appear once traffic analysis is running." />
        </Card>
      ) : (
        <>
          <div className={styles.globeWrapper}>
            <div ref={containerRef} className={styles.globeContainer}>
              <Globe
                ref={globeRef}
                width={globeWidth}
                height={500}
                backgroundColor="rgba(0,0,0,0)"
                globeImageUrl="//unpkg.com/three-globe/example/img/earth-night.jpg"
                showAtmosphere={true}
                atmosphereColor="#006fff"
                atmosphereAltitude={0.15}
                polygonsData={countries}
                polygonCapColor={capColor}
                polygonSideColor={() => 'rgba(0,20,50,0.6)'}
                polygonStrokeColor={() => '#2e3035'}
                polygonLabel={labelFn}
                polygonAltitude={altFn}
                polygonsTransitionDuration={300}
              />
            </div>
            <div className={styles.legend}>
              <span>Fewer</span>
              <div className={styles.legendGradient} />
              <span>More connections</span>
            </div>
          </div>

          <Card title="Country Breakdown">
            <div className={styles.tableWrap}>
              <table className={styles.table}>
                <colgroup>
                  <col />
                  <col style={{ width: '16%' }} />
                  <col style={{ width: '16%' }} />
                  <col style={{ width: '14%' }} />
                  <col style={{ width: '20%' }} />
                </colgroup>
                <thead>
                  <tr>
                    <SortHeader label="Country" sortId="country" />
                    <SortHeader label="Download" sortId="rxBytes" align="right" />
                    <SortHeader label="Upload" sortId="txBytes" align="right" />
                    <SortHeader label="Connections" sortId="connectionCount" align="right" />
                    <SortHeader label="Total" sortId="total" align="right" />
                  </tr>
                </thead>
                <tbody>
                  {sorted.map((g) => (
                    <tr key={g.countryCode}>
                      <td className={styles.country}>
                        <span className={styles.flag}>{countryFlag(g.countryCode)}</span>
                        <span className={styles.countryCode}>{g.countryCode}</span>
                        {g.countryName ?? g.countryCode}
                      </td>
                      <td className={styles.thRight}>{formatBytes(g.rxBytes)}</td>
                      <td className={styles.thRight}>{formatBytes(g.txBytes)}</td>
                      <td className={styles.thRight}>{g.connectionCount.toLocaleString()}</td>
                      <td className={`${styles.totalCell} ${styles.thRight}`}>
                        <span className={styles.totalCellInner}>
                          <span className={styles.barWrap}>
                            <span
                              className={styles.bar}
                              style={{ width: `${((g.txBytes + g.rxBytes) / maxBytes) * 100}%` }}
                            />
                          </span>
                          {formatBytes(g.txBytes + g.rxBytes)}
                        </span>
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
