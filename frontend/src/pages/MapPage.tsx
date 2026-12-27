import { useState, useEffect, useMemo, useRef, useCallback } from 'react';
import { useQuery } from '@tanstack/react-query';
import Globe from 'react-globe.gl';
import * as THREE from 'three';
import { feature } from 'topojson-client';
import type { Topology } from 'topojson-specification';
import { api, type GeoTrafficCountryDto, type GeoCountryDetailDto, type TrafficDestinationDto } from '../api';
import { Card, EmptyState, SkeletonStatRow, SkeletonChart, SkeletonTable, LoadError, RowButton } from '../components/ui';
import { AppIcon, DestinationIcon, AsnIcon } from '../components/AppIcons';
import { formatBytes, compareSortValues, destinationLabel, splitByDirection, themeColor } from '../utils';
import { MdiIcon } from '../components/MdiIcon';
import { mdiEarth, mdiChevronRight, mdiArrowBottomRight, mdiArrowTopRight, mdiFlash, mdiMapMarker, mdiPulse, mdiLoading } from '@mdi/js';
import { TimeRangeSelector, ExternalTrafficToggle, useExternalOnly, useTimeRange, pollIntervalFor } from '../components/TimeRangeSelector';
import { numericToAlpha2 } from '../countryCodeMap';
import { useIsMobile } from '../hooks/useIsMobile';
import { MobileList, MobileListRow, MobileSortBar, Facts } from '../components/MobileList';
import { SortableHeader } from '../components/SortableHeader';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { useUrlState } from '../hooks/useUrlState';
import { useTheme } from '../hooks/useTheme';
import { usePrefersReducedMotion } from '../hooks/usePrefersReducedMotion';
import { useTableSort } from '../hooks/useTableSort';
import styles from './MapPage.module.css';

const TOPO_URL = 'https://unpkg.com/world-atlas@2/countries-110m.json';

type GeoSortKey = 'country' | 'txBytes' | 'rxBytes' | 'connectionCount' | 'total';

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

/** Country centroids (lat, lng) for arc endpoints and ring placement. */
const COUNTRY_CENTROIDS: Record<string, [number, number]> = {
  AF: [33, 65], AL: [41, 20], DZ: [28, 3], AO: [-12.5, 18.5], AR: [-34, -64], AM: [40, 45], AU: [-25, 134],
  AT: [47.5, 13.5], AZ: [40.5, 47.5], BS: [24.25, -76], BH: [26, 50.5], BD: [24, 90], BY: [53, 28],
  BE: [50.8, 4], BT: [27.5, 90.5], BO: [-17, -65], BA: [44, 17.8], BW: [-22, 24], BR: [-10, -55],
  BN: [4.5, 114.7], BG: [43, 25], MM: [22, 98], KH: [13, 105], CM: [6, 12], CA: [60, -96], CL: [-30, -71],
  CN: [35, 105], CO: [4, -72], CD: [-3, 24], CG: [-1, 15.5], CR: [10, -84], HR: [45.2, 15.5], CU: [22, -79.5],
  CY: [35, 33], CZ: [49.8, 15.5], DK: [56, 10], DO: [19, -70.7], EC: [-2, -77.5], EG: [27, 30], SV: [13.8, -88.9],
  EE: [59, 26], ET: [8, 38], FI: [64, 26], FR: [46, 2], GA: [-1, 11.8], GE: [42, 43.5], DE: [51, 9],
  GH: [7.9, -1.2], GR: [39, 22], GT: [15.5, -90.3], GN: [11, -12], GY: [5, -59], HT: [19, -72.3],
  HN: [15, -86.5], HK: [22.3, 114.2], HU: [47, 20], IS: [65, -18], IN: [22, 79], ID: [-5, 120],
  IR: [32, 53], IQ: [33, 44], IE: [53.4, -8], IL: [31.5, 34.8], IT: [42.8, 12.8], JM: [18.2, -77.5],
  JP: [36, 138], JO: [31.3, 36.8], KZ: [48, 68], KE: [-1, 38], KP: [40, 127], KR: [37, 127.5],
  KW: [29.5, 47.8], KG: [41.5, 75], LA: [18, 105], LV: [57, 25], LB: [33.8, 35.8], LY: [25, 17],
  LT: [56, 24], LU: [49.8, 6.2], MG: [-20, 47], MY: [2.5, 112.5], ML: [17, -4], MT: [35.9, 14.4],
  MX: [23, -102], MD: [47, 28.8], MN: [46, 105], ME: [42.8, 19.3], MA: [32, -5], MZ: [-18.3, 35],
  NA: [-22, 17], NP: [28, 84], NL: [52.5, 5.8], NZ: [-42, 174], NI: [13, -85], NE: [16, 8], NG: [10, 8],
  NO: [62, 10], OM: [21, 57], PK: [30, 70], PA: [9, -80], PG: [-6, 147], PY: [-23, -58], PE: [-10, -76],
  PH: [12, 122], PL: [52, 20], PT: [39.5, -8], QA: [25.5, 51.3], RO: [46, 25], RU: [60, 100], RW: [-2, 30],
  SA: [24, 45], SN: [14, -14.5], RS: [44, 21], SG: [1.35, 103.8], SK: [48.7, 19.7], SI: [46.1, 14.8],
  SO: [6, 48], ZA: [-29, 24], SS: [7.5, 30], ES: [40, -4], LK: [7, 81], SD: [16, 30], SR: [4, -56],
  SE: [62, 15], CH: [47, 8.2], SY: [35, 38], TW: [24, 121], TJ: [39, 71], TZ: [-6, 35], TH: [15, 100],
  TN: [34, 9], TR: [39, 35], TM: [40, 60], UG: [1, 32], UA: [49, 32], AE: [24, 54], GB: [54, -2],
  US: [39, -98], UY: [-33, -56], UZ: [41.5, 65], VE: [8, -66], VN: [16, 108], YE: [15.5, 48], ZM: [-15, 28],
  ZW: [-20, 30],
};

/** Central Europe, while the country of the internet connection is unknown. */
const DEFAULT_HOME: [number, number] = [50, 10];

interface ArcDatum {
  startLat: number;
  startLng: number;
  endLat: number;
  endLng: number;
  color: [string, string];
  stroke: number;
  dashAnimateTime: number;
  label: string;
  txBytes: number;
  rxBytes: number;
}

/*
 * Globe accessors live outside the component on purpose: globe.gl rebuilds a whole layer (every
 * country polygon, every arc) when an accessor prop changes identity, so an inline arrow function
 * made each re-render — a row click, every poll — re-tessellate the globe. On a slow CPU that took
 * seconds per click.
 */
const arcStartLat = (d: object) => (d as ArcDatum).startLat;
const arcStartLng = (d: object) => (d as ArcDatum).startLng;
const arcEndLat = (d: object) => (d as ArcDatum).endLat;
const arcEndLng = (d: object) => (d as ArcDatum).endLng;
const arcColor = (d: object) => (d as ArcDatum).color;
const arcStroke = (d: object) => (d as ArcDatum).stroke;
/** How long the globe keeps rendering after the last change (controls damping, polygon transitions). */
const GLOBE_SETTLE_MS = 1500;

const sideColorLight = () => 'rgba(180,200,220,0.6)';
const sideColorDark = () => 'rgba(0,20,50,0.6)';
const strokeColorLight = () => '#b0b4ba';
const strokeColorDark = () => '#2e3035';

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type GlobeFeature = any;

export function MapPage() {
  const isMobile = useIsMobile();
  const { theme } = useTheme();
  const reducedMotion = usePrefersReducedMotion();
  const globeHeight = isMobile ? 300 : 560;
  const globeRef = useRef<any>(null);    // eslint-disable-line @typescript-eslint/no-explicit-any
  const containerRef = useRef<HTMLDivElement>(null);
  const [globeWidth, setGlobeWidth] = useState(0);
  const [countries, setCountries] = useState<GlobeFeature[]>([]);
  const [selectedCountry, setSelectedCountry] = useUrlState('country');
  const [isGlobeReady, setIsGlobeReady] = useState(false);

  const { sortKey, sortDir, toggleSort } = useTableSort<GeoSortKey>('total', 'desc', key => (key === 'country' ? 'asc' : 'desc'));
  const [hours, setHours] = useTimeRange();
  const [externalOnly, setExternalOnly] = useExternalOnly();

  const { data: geoData, isLoading: isGeoLoading, error, refetch } = useQuery({
    queryKey: ['geo-traffic', hours],
    queryFn: () => api.getGeoTraffic(hours),
    refetchInterval: pollIntervalFor(hours),
  });

  // Live active connections — drives arcs and provides immediate fallback data.
  const { data: activeGeo } = useQuery({
    queryKey: ['geo-traffic-active'],
    queryFn: () => api.getActiveGeoTraffic(),
    refetchInterval: 5_000,
  });

  // Where the internet connection is: the globe opens there and the arcs start there. A query of its
  // own, as ['dashboard'] refetches with every device poll.
  const { data: homeCountry } = useQuery({
    queryKey: ['home-country'],
    queryFn: async () => (await api.getDashboard()).wanInfo?.countryCode ?? null,
    // An unknown country is asked for again: the first WAN poll or the GeoIP download may still be running
    staleTime: q => (q.state.data ? 60 * 60_000 : 0),
    refetchInterval: q => (q.state.data ? false : 60_000),
  });
  const home = COUNTRY_CENTROIDS[homeCountry ?? ''] ?? DEFAULT_HOME;

  // Historical geo summaries can lag behind live traffic by one poll cycle.
  // Fall back to active geo so traffic appears immediately on first load.
  const effectiveGeoData = useMemo<GeoTrafficCountryDto[]>(() => {
    if (geoData && geoData.length > 0) return geoData;
    return (activeGeo ?? []).map((g) => ({
      countryCode: g.countryCode,
      countryName: g.countryName,
      txBytes: g.txBytes,
      rxBytes: g.rxBytes,
      connectionCount: g.connectionCount,
    }));
  }, [geoData, activeGeo]);

  const isLoading = isGeoLoading && effectiveGeoData.length === 0;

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

  // Center on the home country once the globe is mounted, unless the user has already moved it
  const isGlobeMovedRef = useRef(false);
  const markGlobeMoved = () => { isGlobeMovedRef.current = true; };
  const isGlobeMounted = globeWidth > 0;
  useEffect(() => {
    if (globeRef.current && isGlobeMounted && !isGlobeMovedRef.current) {
      globeRef.current.pointOfView({ lat: home[0], lng: home[1], altitude: 2.0 }, 0);
      const ctrl = globeRef.current.controls?.();
      if (ctrl) ctrl.autoRotate = false;
    }
  }, [isGlobeMounted, home]);

  // Track container width — use callback ref so it works even when the container mounts late (after loading)
  const containerObsRef = useRef<ResizeObserver | null>(null);
  const containerRefCb = useCallback((el: HTMLDivElement | null) => {
    // Cleanup previous observer
    if (containerObsRef.current) { containerObsRef.current.disconnect(); containerObsRef.current = null; }
    containerRef.current = el;
    if (!el) {
      // The next globe starts over: centered again once it is mounted
      setGlobeWidth(0);
      isGlobeMovedRef.current = false;
      return;
    }
    setGlobeWidth(el.clientWidth);
    const obs = new ResizeObserver(([entry]) => setGlobeWidth(entry.contentRect.width));
    obs.observe(el);
    containerObsRef.current = obs;
  }, []);

  // Build lookup maps from traffic data
  const { trafficMap, dataMap, maxConns } = useMemo(() => {
    const tMap = new Map<string, number>();
    const dMap = new Map<string, GeoTrafficCountryDto>();
    let max = 1;
    for (const g of effectiveGeoData) {
      tMap.set(g.countryCode, g.connectionCount);
      dMap.set(g.countryCode, g);
      if (g.connectionCount > max) max = g.connectionCount;
    }
    return { trafficMap: tMap, dataMap: dMap, maxConns: max };
  }, [effectiveGeoData]);

  // Summary stats
  const summary = useMemo(() => {
    if (effectiveGeoData.length === 0) return null;
    const totalCountries = effectiveGeoData.length;
    const totalConns = effectiveGeoData.reduce((s, g) => s + g.connectionCount, 0);
    const totalRx = effectiveGeoData.reduce((s, g) => s + g.rxBytes, 0);
    const totalTx = effectiveGeoData.reduce((s, g) => s + g.txBytes, 0);
    return { totalCountries, totalConns, totalRx, totalTx, totalBytes: totalRx + totalTx };
  }, [effectiveGeoData]);

  // Animated arcs from home to each country with ACTIVE connections
  const arcsData = useMemo<ArcDatum[]>(() => {
    if (!activeGeo) return [];
    const maxB = Math.max(...activeGeo.map(g => g.txBytes + g.rxBytes), 1);
    return activeGeo
      // Traffic within the home country has no arc to draw
      .filter(g => COUNTRY_CENTROIDS[g.countryCode] && g.countryCode !== homeCountry)
      .map(g => {
        const [lat, lng] = COUNTRY_CENTROIDS[g.countryCode];
        const t = Math.log(1 + g.txBytes + g.rxBytes) / Math.log(1 + maxB);
        return {
          startLat: home[0],
          startLng: home[1],
          endLat: lat,
          endLng: lng,
          color: ['rgba(0,111,255,0.35)', 'rgba(77,166,255,0.15)'] as [string, string],
          stroke: 0.15 + t * 0.35,
          dashAnimateTime: 0,
          label: g.countryName ?? g.countryCode,
          txBytes: g.txBytes,
          rxBytes: g.rxBytes,
        };
      });
  }, [activeGeo, home, homeCountry]);

  // THREE.js sphere meshes following each arc — exact replica of three-globe's CubicBezierCurve3.
  // Source confirmed: three-globe builds arcs as cubic Bézier with control points at t=0.25/0.75
  // on the great-circle interpolation, raised to 1.5× the computed arc altitude.
  // Two spheres per arc: upload (home→country, blue) and download (country→home, purple).
  // Period is bandwidth-driven: slowest = 5000ms (refetch interval), fastest ~800ms (at 1Gbit).
  useEffect(() => {
    if (!isGlobeReady || !globeRef.current || arcsData.length === 0 || reducedMotion) return;
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const scene = (globeRef.current as any).scene?.() as THREE.Scene | undefined;
    if (!scene) return;

    const GLOBE_RADIUS = 100;
    const ARC_ALT_SCALE = 0.4; // must match arcAltitudeAutoScale prop
    const REFETCH_MS = 5000;   // matches refetchInterval
    const MIN_PERIOD = 800;    // period at 1Gbit reference
    // 1Gbit/s reference: bytes-per-refetch-interval at full speed
    const BYTES_REF = 125_000_000 * (REFETCH_MS / 1000); // ~625 MB

    function bytesToPeriod(bytes: number): number {
      const t = Math.log(1 + Math.min(bytes, BYTES_REF)) / Math.log(1 + BYTES_REF);
      return REFETCH_MS - t * (REFETCH_MS - MIN_PERIOD); // 800–5000ms
    }

    // Exact polar2Cartesian from three-globe/src/utils/coordTranslate.js
    function p2c(lat: number, lng: number, relAlt = 0): THREE.Vector3 {
      const phi = (90 - lat) * Math.PI / 180;
      const theta = (90 - lng) * Math.PI / 180;
      const r = GLOBE_RADIUS * (1 + relAlt);
      return new THREE.Vector3(
        r * Math.sin(phi) * Math.cos(theta),
        r * Math.cos(phi),
        r * Math.sin(phi) * Math.sin(theta),
      );
    }

    // Haversine angular distance in radians — same as d3.geoDistance
    function geoDistRad(lat1: number, lng1: number, lat2: number, lng2: number): number {
      const r = Math.PI / 180;
      const f1 = lat1 * r, l1 = lng1 * r, f2 = lat2 * r, l2 = lng2 * r;
      const a = Math.sin((f2 - f1) / 2) ** 2 + Math.cos(f1) * Math.cos(f2) * Math.sin((l2 - l1) / 2) ** 2;
      return 2 * Math.atan2(Math.sqrt(a), Math.sqrt(1 - a));
    }

    // Great-circle SLERP in the polar2Cartesian coordinate space — matches d3.geoInterpolate
    function makeGeoInterp(lat1: number, lng1: number, lat2: number, lng2: number) {
      const u0 = p2c(lat1, lng1).normalize();
      const u1 = p2c(lat2, lng2).normalize();
      const q = new THREE.Quaternion().setFromUnitVectors(u0, u1);
      return (t: number) => {
        const qt = new THREE.Quaternion().slerpQuaternions(new THREE.Quaternion(), q, t);
        return u0.clone().applyQuaternion(qt); // unit vector at t
      };
    }

    const geometry = new THREE.SphereGeometry(0.6, 10, 10);
    // Two materials, in the app's traffic colours: download = blue, upload = purple
    const matTx = new THREE.MeshBasicMaterial({ color: themeColor('--color-upload', '#a78bfa') }); // upload (away)
    const matRx = new THREE.MeshBasicMaterial({ color: themeColor('--color-download', '#60a5fa') }); // download (toward us)

    type SphereEntry = { mesh: THREE.Mesh; curve: THREE.CubicBezierCurve3; period: number; startTime: number; reverse: boolean };
    const entries: SphereEntry[] = [];

    for (const arc of arcsData) {
      // altitude = d3.geoDistance / 2 * altAutoScale  (three-globe source, arcs.js)
      const dist = geoDistRad(arc.startLat, arc.startLng, arc.endLat, arc.endLng);
      const altitude = dist / 2 * ARC_ALT_SCALE;
      const cpAlt = 1.5 * altitude; // calcAltCp with startAlt=endAlt=0
      const interp = makeGeoInterp(arc.startLat, arc.startLng, arc.endLat, arc.endLng);

      // Cubic Bézier matching three-globe's calcCurve exactly
      const P0 = p2c(arc.startLat, arc.startLng, 0);
      const P1 = interp(0.25).multiplyScalar(GLOBE_RADIUS * (1 + cpAlt));
      const P2 = interp(0.75).multiplyScalar(GLOBE_RADIUS * (1 + cpAlt));
      const P3 = p2c(arc.endLat, arc.endLng, 0);
      const curve = new THREE.CubicBezierCurve3(P0, P1, P2, P3);

      // Spread initial phases so dots are visible immediately instead of all
      // starting at endpoints (which can be hidden by the globe/marker overlap).
      const txPeriod = bytesToPeriod(arc.txBytes);
      const rxPeriod = bytesToPeriod(arc.rxBytes);
      const seed = Math.abs(
        Math.round((arc.endLat + 90) * 1000) ^ Math.round((arc.endLng + 180) * 1000)
      );

      // Upload dot: home → country (t: 0→1), blue
      if (arc.txBytes > 0) {
        const mesh = new THREE.Mesh(geometry, matTx);
        scene.add(mesh);
        const txPhase = seed % txPeriod;
        entries.push({ mesh, curve, period: txPeriod, startTime: Date.now() - txPhase, reverse: false });
      }
      // Download dot: country → home (t: 1→0 = curve.getPoint(1-t)), purple
      if (arc.rxBytes > 0) {
        const mesh = new THREE.Mesh(geometry, matRx);
        scene.add(mesh);
        // Different deterministic phase for reverse direction to avoid overlap.
        const rxPhase = (seed * 31) % rxPeriod;
        entries.push({ mesh, curve, period: rxPeriod, startTime: Date.now() - rxPhase, reverse: true });
      }
    }

    let rafId: number;
    function animate() {
      const now = Date.now();
      for (const e of entries) {
        const t = ((now - e.startTime) % e.period) / e.period;
        e.mesh.position.copy(e.curve.getPoint(e.reverse ? 1 - t : t));
      }
      rafId = requestAnimationFrame(animate);
    }
    animate();

    return () => {
      cancelAnimationFrame(rafId);
      for (const e of entries) {
        scene.remove(e.mesh);
      }
      geometry.dispose();
      matTx.dispose();
      matRx.dispose();
    };
  }, [arcsData, isGlobeReady, reducedMotion]);

  // With reduced motion nothing on the globe moves by itself, so it only renders while something
  // changes: the user drags, zooms or hovers it, or its data or theme changes. Otherwise globe.gl
  // redraws every frame, which on a machine without GPU acceleration (software WebGL) keeps the
  // main thread busy enough to make the whole page sluggish.
  const wakeGlobeRef = useRef<() => void>(() => {});
  useEffect(() => {
    const globe = globeRef.current;
    const el = containerRef.current;
    if (!isGlobeReady || !reducedMotion || !globe || !el) return;

    let idleTimer: number | undefined;
    const settle = () => {
      window.clearTimeout(idleTimer);
      idleTimer = window.setTimeout(() => globe.pauseAnimation(), GLOBE_SETTLE_MS);
    };
    const hold = () => {
      window.clearTimeout(idleTimer);
      globe.resumeAnimation();
    };
    const wake = () => { hold(); settle(); };

    wakeGlobeRef.current = wake;
    settle();
    el.addEventListener('pointerdown', hold);
    window.addEventListener('pointerup', settle);
    el.addEventListener('pointermove', wake);
    el.addEventListener('wheel', wake, { passive: true });
    return () => {
      window.clearTimeout(idleTimer);
      el.removeEventListener('pointerdown', hold);
      window.removeEventListener('pointerup', settle);
      el.removeEventListener('pointermove', wake);
      el.removeEventListener('wheel', wake);
      wakeGlobeRef.current = () => {};
      globe.resumeAnimation();
    };
  }, [isGlobeReady, reducedMotion]);

  // New polygons, arcs or colours have to be drawn (and transitioned) even while paused. So does a new
  // size: resizing clears the WebGL canvas, which stayed blank while paused.
  useEffect(() => { wakeGlobeRef.current(); }, [countries, home, arcsData, effectiveGeoData, theme, globeWidth, globeHeight]);

  // Polygon color — blue intensity by connection count
  const capColor = useCallback((feat: GlobeFeature) => {
    const a2 = feat.properties?.alpha2 as string | undefined;
    if (!a2) return '#1a1d21';
    const c = trafficMap.get(a2);
    if (!c) return '#1a1d21';
    const t = Math.log(1 + c) / Math.log(1 + maxConns);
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
    const wrap = 'padding:8px 12px;background:var(--bg-elevated);border:1px solid var(--border-default);border-radius:6px;font-family:var(--font-primary);font-size:12px;color:var(--text-primary);line-height:1.7;min-width:160px;box-shadow:0 8px 24px rgba(0,0,0,0.4)';
    if (!d) return `<div style="${wrap}">${name}</div>`;
    const total = d.txBytes + d.rxBytes;
    const rxPct = total > 0 ? ((d.rxBytes / total) * 100).toFixed(1) : '0';
    const txPct = total > 0 ? ((d.txBytes / total) * 100).toFixed(1) : '0';
    return `<div style="${wrap}">` +
      `<div style="font-weight:600;font-size:13px;margin-bottom:4px">${d.countryName ?? name}</div>` +
      `<div style="color:var(--text-secondary)">Connections: <span style="color:var(--text-primary)">${d.connectionCount.toLocaleString()}</span></div>` +
      `<div style="color:var(--text-secondary)">Total: <span style="color:var(--text-primary)">${formatBytes(total)}</span></div>` +
      `<div style="display:flex;gap:4px;margin:4px 0 2px;height:4px;border-radius:2px;overflow:hidden">` +
      `<div style="width:${rxPct}%;background:var(--color-download);border-radius:2px"></div>` +
      `<div style="width:${txPct}%;background:var(--color-upload);border-radius:2px"></div></div>` +
      `<div style="color:var(--text-secondary)">↓ <span style="color:var(--color-download)">${formatBytes(d.rxBytes)}</span> &nbsp; ↑ <span style="color:var(--color-upload)">${formatBytes(d.txBytes)}</span></div>` +
      `</div>`;
  }, [dataMap]);

  // Slightly raise highlighted countries
  const altFn = useCallback((feat: GlobeFeature) => {
    const a2 = feat.properties?.alpha2 as string | undefined;
    return a2 && trafficMap.has(a2) ? 0.01 : 0.004;
  }, [trafficMap]);

  // Table sorting
  const sorted = useMemo(() => {
    if (effectiveGeoData.length === 0) return [];
    return [...effectiveGeoData].sort((a, b) => {
      const av = getGeoSortValue(a, sortKey);
      const bv = getGeoSortValue(b, sortKey);
      return compareSortValues(av, bv, sortDir);
    });
  }, [effectiveGeoData, sortKey, sortDir]);

  return (
    <div className={styles.page}>
      <PageHeader title="Map" icon={mdiEarth} subtitle="Traffic by country">
        <ExternalTrafficToggle value={externalOnly} onChange={setExternalOnly} />
        <TimeRangeSelector value={hours} onChange={setHours} />
        <RefreshButton queryKeys={['geo-traffic', 'geo-traffic-active', 'geo-country-detail']} />
      </PageHeader>

      {isLoading ? (
        <>
          <SkeletonStatRow count={5} className={`${styles.statsRow} stat-strip`} />
          {/* globeHeight less .globeLoading's padding (2 × 18px): as high as the loaded globe */}
          <div className={`${styles.globeWrapper} ${styles.globeLoading}`}><SkeletonChart height={globeHeight - 36} /></div>
          <Card title="Country Breakdown"><SkeletonTable cols={6} rows={6} /></Card>
        </>
      ) : error && effectiveGeoData.length === 0 && !geoData ? (
        <Card><LoadError what="traffic by country" error={error} onRetry={() => void refetch()} /></Card>
      ) : effectiveGeoData.length === 0 ? (
        <Card>
          <EmptyState icon={<MdiIcon path={mdiEarth} size={24} />} title="No geo traffic data" description="Country-level traffic data will appear once traffic analysis is running." />
        </Card>
      ) : (
        <>
          {/* Summary stats */}
          {summary && (
            <div className={`${styles.statsRow} stat-strip`}>
              <div className={styles.statCard}>
                <div className={styles.statIcon}><MdiIcon path={mdiMapMarker} size={16} /></div>
                <div>
                  <div className={styles.statValue}>{summary.totalCountries}</div>
                  <div className={styles.statLabel}>Countries</div>
                </div>
              </div>
              <div className={styles.statCard}>
                <div className={styles.statIcon}><MdiIcon path={mdiFlash} size={16} /></div>
                <div>
                  <div className={styles.statValue}>{summary.totalConns.toLocaleString()}</div>
                  <div className={styles.statLabel}>Connections</div>
                </div>
              </div>
              <div className={styles.statCard}>
                <div className={`${styles.statIcon} ${styles.statIconDownload}`}><MdiIcon path={mdiArrowBottomRight} size={16} /></div>
                <div>
                  <div className={styles.statValue}>{formatBytes(summary.totalRx)}</div>
                  <div className={styles.statLabel}>Download</div>
                </div>
              </div>
              <div className={styles.statCard}>
                <div className={`${styles.statIcon} ${styles.statIconUpload}`}><MdiIcon path={mdiArrowTopRight} size={16} /></div>
                <div>
                  <div className={styles.statValue}>{formatBytes(summary.totalTx)}</div>
                  <div className={styles.statLabel}>Upload</div>
                </div>
              </div>
              <div className={styles.statCard}>
                <div className={styles.statIcon}><MdiIcon path={mdiPulse} size={16} /></div>
                <div>
                  <div className={styles.statValue}>{formatBytes(summary.totalBytes)}</div>
                  <div className={styles.statLabel}>Total Traffic</div>
                </div>
              </div>
            </div>
          )}

          <div className={styles.globeWrapper}>
            <div ref={containerRefCb} className={styles.globeContainer} onPointerDown={markGlobeMoved} onWheel={markGlobeMoved}>
              {globeWidth > 0 && <Globe
                ref={globeRef}
                onGlobeReady={() => setIsGlobeReady(true)}
                animateIn={false}
                width={globeWidth}
                height={globeHeight}
                backgroundColor="rgba(0,0,0,0)"
                globeImageUrl={theme === 'light'
                  ? 'https://unpkg.com/three-globe/example/img/earth-day.jpg'
                  : 'https://unpkg.com/three-globe/example/img/earth-night.jpg'}
                showAtmosphere={true}
                atmosphereColor={themeColor('--color-primary', '#3b82f6')}
                atmosphereAltitude={0.15}
                polygonsData={countries}
                polygonCapColor={capColor}
                polygonSideColor={theme === 'light' ? sideColorLight : sideColorDark}
                polygonStrokeColor={theme === 'light' ? strokeColorLight : strokeColorDark}
                polygonLabel={labelFn}
                polygonAltitude={altFn}
                polygonsTransitionDuration={300}
                arcsData={arcsData}
                arcsTransitionDuration={0}
                arcStartLat={arcStartLat}
                arcStartLng={arcStartLng}
                arcEndLat={arcEndLat}
                arcEndLng={arcEndLng}
                arcColor={arcColor}
                arcStroke={arcStroke}
                arcDashLength={1}
                arcDashGap={0}
                arcDashAnimateTime={0}
                arcAltitudeAutoScale={0.4}
              />}
            </div>
            {/* Home marker indicator */}
            <div className={styles.homeIndicator} data-home={home.join()}>
              <span className={styles.homeDot} />
              <span>Your Network</span>
            </div>
            <div className={styles.legend}>
              <span>Fewer</span>
              <div className={styles.legendGradient} />
              <span>More connections</span>
            </div>
          </div>

          <Card title="Country Breakdown">
            {isMobile ? (
              <>
                <MobileSortBar summary={`${sorted.length} countries`} options={GEO_SORT_OPTIONS} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} />
                <MobileList label="Countries">
                  {sorted.map((g) => {
                    const total = g.txBytes + g.rxBytes;
                    const isExpanded = selectedCountry === g.countryCode;
                    return (
                      <MobileCountryRow
                        key={g.countryCode}
                        g={g}
                        total={total}
                        pctOfTotal={summary ? ((total / summary.totalBytes) * 100).toFixed(1) : '0'}
                        isExpanded={isExpanded}
                        onToggle={() => setSelectedCountry(isExpanded ? null : g.countryCode)}
                        totalBytes={summary?.totalBytes ?? 1}
                        hours={hours}
                      />
                    );
                  })}
                </MobileList>
              </>
            ) : (
            <div className={styles.tableWrap}>
              <table className={styles.table}>
                <colgroup>
                  <col />
                  <col style={{ width: '14%' }} />
                  <col style={{ width: '14%' }} />
                  <col style={{ width: '11%' }} />
                  <col style={{ width: '11%' }} />
                  <col style={{ width: '18%' }} />
                </colgroup>
                <thead>
                  <tr>
                    <SortableHeader label="Country" sortId="country" sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} />
                    <SortableHeader label="Download" sortId="rxBytes" align="right" sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} />
                    <SortableHeader label="Upload" sortId="txBytes" align="right" sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} />
                    <SortableHeader label="Connections" sortId="connectionCount" align="right" sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} />
                    <th className={styles.thRight}>
                      <span className={styles.thContent}>Ratio</span>
                    </th>
                    <SortableHeader label="Total" sortId="total" align="right" sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} />
                  </tr>
                </thead>
                <tbody>
                  {sorted.map((g) => {
                    const total = g.txBytes + g.rxBytes;
                    const rxPct = total > 0 ? (g.rxBytes / total) * 100 : 50;
                    const pctOfTotal = summary ? ((total / summary.totalBytes) * 100).toFixed(1) : '0';
                    const isExpanded = selectedCountry === g.countryCode;
                    return (
                      <CountryRow
                        key={g.countryCode}
                        g={g}
                        total={total}
                        rxPct={rxPct}
                        pctOfTotal={pctOfTotal}
                        isExpanded={isExpanded}
                        onToggle={() => setSelectedCountry(isExpanded ? null : g.countryCode)}
                        totalBytes={summary?.totalBytes ?? 1}
                        hours={hours}
                      />
                    );
                  })}
                </tbody>
              </table>
            </div>
            )}
          </Card>
        </>
      )}
    </div>
  );
}

const GEO_SORT_OPTIONS: readonly { id: GeoSortKey; label: string }[] = [
  { id: 'total', label: 'Total' },
  { id: 'rxBytes', label: 'Download' },
  { id: 'txBytes', label: 'Upload' },
  { id: 'connectionCount', label: 'Connections' },
  { id: 'country', label: 'Country' },
];

/** Mobile list item for a country; tapping it shows the same detail as the table's expanded row. */
function MobileCountryRow({ g, total, pctOfTotal, isExpanded, onToggle, totalBytes, hours }: {
  g: GeoTrafficCountryDto;
  total: number;
  pctOfTotal: string;
  isExpanded: boolean;
  onToggle: () => void;
  totalBytes: number;
  hours: number;
}) {
  const { data: detail, isLoading: detailLoading, error, refetch } = useQuery({
    queryKey: ['geo-country-detail', g.countryCode],
    queryFn: () => api.getGeoCountryDetail(g.countryCode, hours),
    enabled: isExpanded,
    staleTime: 30_000,
  });
  return (
    <MobileListRow
      onClick={onToggle}
      active={isExpanded}
      leading={<img src={`https://flagcdn.com/w20/${g.countryCode.toLowerCase()}.png`} alt={g.countryCode} width={20} height={14} className={styles.flag} />}
      title={g.countryName ?? g.countryCode}
      titleSuffix={`${pctOfTotal}%`}
      subtitle={<Facts items={[
        <span className={styles.dlValue}>↓ {formatBytes(g.rxBytes)}</span>,
        <span className={styles.ulValue}>↑ {formatBytes(g.txBytes)}</span>,
      ]} />}
      value={formatBytes(total)}
      subValue={`${g.connectionCount.toLocaleString()} conns`}
      trailing={<MdiIcon path={mdiChevronRight} size={16} className={`${styles.expandIcon} ${isExpanded ? styles.expandIconOpen : ''}`} />}
    >
      {isExpanded && (detailLoading ? (
        <div className={styles.detailLoading}><MdiIcon path={mdiLoading} size={16} className={styles.spinner} /> Loading details…</div>
      ) : detail ? (
        <CountryDetail detail={detail} totalBytes={totalBytes} />
      ) : error ? (
        <LoadError what="the country's details" error={error} onRetry={() => void refetch()} />
      ) : null)}
    </MobileListRow>
  );
}

/** Expandable country row with inline detail fetched on expand */
function CountryRow({
  g, total, rxPct, pctOfTotal, isExpanded, onToggle, totalBytes, hours,
}: {
  g: GeoTrafficCountryDto;
  total: number;
  rxPct: number;
  pctOfTotal: string;
  isExpanded: boolean;
  onToggle: () => void;
  totalBytes: number;
  hours: number;
}) {
  const { data: detail, isLoading: detailLoading, error, refetch } = useQuery({
    queryKey: ['geo-country-detail', g.countryCode],
    queryFn: () => api.getGeoCountryDetail(g.countryCode, hours),
    enabled: isExpanded,
    staleTime: 30_000,
  });

  return (
    <>
      <tr
        className={isExpanded ? styles.rowSelected : undefined}
        onClick={onToggle}
      >
        <td>
          <div className={styles.country}>
            <MdiIcon path={mdiChevronRight} size={12} className={`${styles.expandIcon} ${isExpanded ? styles.expandIconOpen : ''}`} />
            <span className={styles.flag}>
              <img
                src={`https://flagcdn.com/w20/${g.countryCode.toLowerCase()}.png`}
                alt={g.countryCode}
                width={20}
                height={14}
              />
            </span>
            <span className={styles.countryCode}>{g.countryCode}</span>
            <RowButton className={styles.countryName} title={g.countryName ?? g.countryCode} aria-expanded={isExpanded} onClick={onToggle}>{g.countryName ?? g.countryCode}</RowButton>
            <span className={styles.pctBadge}>{pctOfTotal}%</span>
          </div>
        </td>
        <td className={styles.thRight}>
          <span className={styles.dlValue}>{formatBytes(g.rxBytes)}</span>
        </td>
        <td className={styles.thRight}>
          <span className={styles.ulValue}>{formatBytes(g.txBytes)}</span>
        </td>
        <td className={styles.thRight}>{g.connectionCount.toLocaleString()}</td>
        <td className={styles.thRight}>
          <span className={styles.ratioBar}>
            <span className={styles.ratioRx} style={{ width: `${rxPct}%` }} />
            <span className={styles.ratioTx} style={{ width: `${100 - rxPct}%` }} />
          </span>
        </td>
        <td className={`${styles.totalCell} ${styles.thRight}`}>
          {formatBytes(total)}
        </td>
      </tr>
      {isExpanded && (
        <tr className={styles.detailRow}>
          <td colSpan={6} className={styles.detailCell}>
            {detailLoading ? (
              <div className={styles.detailLoading}><MdiIcon path={mdiLoading} size={16} className={styles.spinner} /> Loading details…</div>
            ) : detail ? (
              <CountryDetail detail={detail} totalBytes={totalBytes} />
            ) : error ? (
              <LoadError what="the country's details" error={error} onRetry={() => void refetch()} />
            ) : null}
          </td>
        </tr>
      )}
    </>
  );
}

/** Inline detail panel showing services, protocols, destinations and visitors */
function CountryDetail({ detail, totalBytes }: { detail: GeoCountryDetailDto; totalBytes: number }) {
  const total = detail.txBytes + detail.rxBytes;
  const { destinations, visitors } = splitByDirection(detail.topDestinations);
  const rxPctFull = total > 0 ? ((detail.rxBytes / total) * 100).toFixed(1) : '0';
  const txPctFull = total > 0 ? ((detail.txBytes / total) * 100).toFixed(1) : '0';
  const maxAppBytes = detail.topApplications.length > 0
    ? Math.max(...detail.topApplications.map(a => a.totalBytes), 1)
    : 1;

  return (
    <div className={styles.detailContent}>
      {/* Top summary row */}
      <div className={styles.detailSummary}>
        <div className={styles.detailStat}>
          <div className={styles.detailLabel}>Total Traffic</div>
          <div className={styles.detailValue}>{formatBytes(total)}</div>
        </div>
        <div className={styles.detailStat}>
          <div className={styles.detailLabel}>Download</div>
          <div className={`${styles.detailValue} ${styles.dlValue}`}>
            <MdiIcon path={mdiArrowBottomRight} size={14} /> {formatBytes(detail.rxBytes)}
          </div>
        </div>
        <div className={styles.detailStat}>
          <div className={styles.detailLabel}>Upload</div>
          <div className={`${styles.detailValue} ${styles.ulValue}`}>
            <MdiIcon path={mdiArrowTopRight} size={14} /> {formatBytes(detail.txBytes)}
          </div>
        </div>
        <div className={styles.detailStat}>
          <div className={styles.detailLabel}>Connections</div>
          <div className={styles.detailValue}>{detail.connectionCount.toLocaleString()}</div>
        </div>
        <div className={styles.detailStat}>
          <div className={styles.detailLabel}>Share of Total</div>
          <div className={styles.detailValue}>{totalBytes > 0 ? ((total / totalBytes) * 100).toFixed(1) : '0'}%</div>
        </div>
      </div>

      {/* Traffic direction bar */}
      <div className={styles.detailBarSection}>
        <div className={styles.detailBarTrack}>
          <div className={styles.detailBarRx} style={{ width: `${rxPctFull}%` }} />
        </div>
        <div className={styles.detailBarLabels}>
          <span className={styles.dlValue}>↓ {rxPctFull}% Download</span>
          <span className={styles.ulValue}>↑ {txPctFull}% Upload</span>
        </div>
      </div>

      {/* Three columns: services, protocols, and destinations with visitors */}
      <div className={styles.detailColumns}>
        {/* Services / Applications */}
        <div className={styles.detailColumn}>
          <div className={styles.detailColTitle}>Top Services</div>
          {detail.topApplications.length === 0 ? (
            <div className={styles.detailEmpty}>No data</div>
          ) : (
            <div className={styles.detailList}>
              {detail.topApplications.map((app) => (
                <div key={app.application} className={styles.detailListItem}>
                  <div className={styles.detailItemHeader}>
                    <span className={styles.detailItemName}>
                      <AppIcon name={app.application} size={14} />
                      {app.application}
                    </span>
                    <span className={styles.detailItemBytes}>{formatBytes(app.totalBytes)}</span>
                  </div>
                  <div className={styles.detailItemBar}>
                    <div className={styles.detailItemBarFill} style={{ width: `${(app.totalBytes / maxAppBytes) * 100}%` }} />
                  </div>
                  <div className={styles.detailItemMeta}>
                    <span className={styles.dlValue}>↓ {formatBytes(app.rxBytes)}</span>
                    <span className={styles.ulValue}>↑ {formatBytes(app.txBytes)}</span>
                    <span className={styles.detailItemPct}>{app.percentage}%</span>
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>

        {/* Protocols */}
        <div className={styles.detailColumn}>
          <div className={styles.detailColTitle}>Protocols</div>
          {detail.topProtocols.length === 0 ? (
            <div className={styles.detailEmpty}>No data</div>
          ) : (
            <div className={styles.detailList}>
              {detail.topProtocols.map((p, i) => (
                <div key={`${p.protocol}-${p.port}-${i}`} className={styles.detailListItem}>
                  <div className={styles.detailItemHeader}>
                    <span className={styles.detailItemName}>
                      {p.name}
                      {p.port != null && p.port !== 0 && <span className={styles.portNum}> ({p.protocol}:{p.port})</span>}
                    </span>
                    <span className={styles.detailItemBytes}>{formatBytes(p.totalBytes)}</span>
                  </div>
                  <div className={styles.detailItemMeta}>
                    <span className={styles.dlValue}>↓ {formatBytes(p.rxBytes)}</span>
                    <span className={styles.ulValue}>↑ {formatBytes(p.txBytes)}</span>
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>

        <div className={styles.detailColumn}>
          {(destinations.length > 0 || visitors.length === 0) && <PeerList title="Top Destinations" list={destinations} />}
          {visitors.length > 0 && <PeerList title="Top Visitors" list={visitors} />}
        </div>
      </div>
    </div>
  );
}

function PeerList({ title, list }: { title: string; list: TrafficDestinationDto[] }) {
  return (
    <div className={styles.peerList}>
      <div className={styles.detailColTitle}>{title}</div>
      {list.length === 0 ? (
        <div className={styles.detailEmpty}>No data</div>
      ) : (
        <div className={styles.detailList}>
          {list.map((d, i) => (
            <div key={`${d.domain ?? d.ip}-${i}`} className={styles.detailListItem}>
              <div className={styles.detailItemHeader}>
                <span className={styles.detailItemName}>
                  {d.domain ? (
                    <>
                      <DestinationIcon domain={d.domain} asn={d.asn} size={14} />
                      <span className={styles.destDomain} title={d.domain}>{d.domain}</span>
                    </>
                  ) : (
                    <span className={styles.destIp} title={destinationLabel(d)}>{destinationLabel(d)}</span>
                  )}
                </span>
                <span className={styles.detailItemBytes}>{formatBytes(d.totalBytes)}</span>
              </div>
              {d.domain && d.ip && (
                <div className={styles.destIpSub} title={d.ip ?? undefined}>{d.ip}</div>
              )}
              {d.asn && (
                <div className={styles.destAsn} title={d.asn}><AsnIcon asName={d.asn} size={12} />{d.asn}</div>
              )}
              <div className={styles.detailItemMeta}>
                <span className={styles.dlValue}>↓ {formatBytes(d.rxBytes)}</span>
                <span className={styles.ulValue}>↑ {formatBytes(d.txBytes)}</span>
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
