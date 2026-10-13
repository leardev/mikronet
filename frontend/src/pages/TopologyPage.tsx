import { useState, useEffect, useLayoutEffect, useMemo, useRef, useCallback } from 'react';
import { useQuery } from '@tanstack/react-query';
import { api, type TopologyDto, type TopologyNodeDto, type TopologyLinkDto } from '../api';
import { SkeletonChart, EmptyState } from '../components/ui';
import { MdiIcon } from '../components/MdiIcon';
import { getIconPath, guessIcon } from '../components/DeviceIcon';
import { mdiLan } from '@mdi/js';
import { deviceTypeIconPath, tierForType, formatDeviceType } from '../deviceTypes';
import styles from './TopologyPage.module.css';

const INTERNET_ID = 'ffffffff-ffff-ffff-ffff-ffffffffffff';
/** Long client names (e.g. appliance serial hostnames) are cut here; the full name shows on hover. */
const CLIENT_LABEL_MAX = 20;

function nodeLabel(n: { name: string; deviceType: string }): string {
  return n.deviceType === 'Client' && n.name.length > CLIENT_LABEL_MAX ? `${n.name.slice(0, CLIENT_LABEL_MAX - 1)}…` : n.name;
}

/** Below this the labels stop being readable, so fit-to-view zooms out no further. */
const MIN_FIT_ZOOM = 0.5;

/* ── Node layout types ── */
interface LayoutNode {
  id: string;
  name: string;
  deviceType: string;
  status: string;
  model: string | null;
  host: string;
  isDiscovered: boolean;
  icon: string | null;
  macVendor: string | null;
  x: number;
  y: number;
  tier: number;          // 0=internet, 1=router, 2=switch/neighbor, 3=leaf, 4=client
  parentId: string | null;
}

interface LayoutLink {
  sourceId: string;
  targetId: string;
  localInterface: string;
  remoteInterface: string | null;
  points: { x: number; y: number }[];
}

function deviceIcon(deviceType: string, name?: string, icon?: string | null, macVendor?: string | null) {
  if (deviceType === 'Client') {
    const resolved = (icon && icon !== 'unknown') ? icon : guessIcon(name ?? null, macVendor ?? null);
    return getIconPath(resolved);
  }
  return deviceTypeIconPath(deviceType);
}

export function TopologyPage() {
  const { data, isLoading } = useQuery<TopologyDto>({
    queryKey: ['topology'],
    queryFn: api.getTopology,
  });

  return (
    <div className={styles.page}>
      <div className={styles.header}>
        <h1 className={styles.title}>Network Topology</h1>
        {data && data.nodes.length > 0 && (
          <div className={styles.legend}>
            <span className={styles.legendItem}><span className={`${styles.legendDot} ${styles.statusOnline}`} /> Online</span>
            <span className={styles.legendItem}><span className={`${styles.legendDot} ${styles.statusOffline}`} /> Offline</span>
            <span className={styles.legendItem}><span className={`${styles.legendDot} ${styles.discoveredDot}`} /> Discovered</span>
            <span className={styles.legendItem}><span className={`${styles.legendDot} ${styles.clientDot}`} /> Client</span>
          </div>
        )}
      </div>
      {isLoading ? (
        <SkeletonChart height={500} />
      ) : !data || data.nodes.length === 0 ? (
        <EmptyState icon={<MdiIcon path={mdiLan} size={32} />} title="No topology data" description="Add devices to see the network topology." />
      ) : (
        <TopologyGraph nodes={data.nodes} links={data.links} />
      )}
    </div>
  );
}

/* ── Build radial layout around Internet center ── */
function buildLayout(rawNodes: TopologyNodeDto[], rawLinks: TopologyLinkDto[]): { nodes: LayoutNode[]; links: LayoutLink[]; width: number; height: number } {
  const nodeMap = new Map<string, TopologyNodeDto>();
  rawNodes.forEach(n => nodeMap.set(n.id, n));

  // Build adjacency from links
  const adj = new Map<string, Set<string>>();
  const linkMeta = new Map<string, { localInterface: string; remoteInterface: string | null }>();
  for (const link of rawLinks) {
    const target = link.effectiveTargetId ?? link.targetDeviceId;
    if (!target) continue;
    if (!adj.has(link.sourceDeviceId)) adj.set(link.sourceDeviceId, new Set());
    if (!adj.has(target)) adj.set(target, new Set());
    adj.get(link.sourceDeviceId)!.add(target);
    adj.get(target)!.add(link.sourceDeviceId);
    linkMeta.set(`${link.sourceDeviceId}-${target}`, { localInterface: link.localInterface, remoteInterface: link.remoteInterface });
    linkMeta.set(`${target}-${link.sourceDeviceId}`, { localInterface: link.remoteInterface ?? '', remoteInterface: link.localInterface });
  }

  // Assign tiers & build parent relationships
  const tiered = rawNodes.map(n => ({ ...n, tier: tierForType(n.deviceType) }));
  tiered.sort((a, b) => a.tier - b.tier);

  const parentMap = new Map<string, string>();
  const assigned = new Set<string>();

  // Internet → only RouterOsRouter devices
  const internetNode = tiered.find(n => n.id === INTERNET_ID);
  if (internetNode) {
    assigned.add(internetNode.id);
    for (const n of tiered) {
      if (n.deviceType === 'RouterOsRouter') {
        parentMap.set(n.id, internetNode.id);
        assigned.add(n.id);
      }
    }
  }

  // Propagate through tiers 1→2→3→4 via adjacency
  for (const tierLevel of [1, 2, 3]) {
    for (const n of tiered) {
      if (n.tier === tierLevel && assigned.has(n.id)) {
        const neighbors = adj.get(n.id) ?? new Set();
        for (const neighborId of neighbors) {
          const neighborNode = tiered.find(t => t.id === neighborId);
          if (!neighborNode) continue;
          if (!assigned.has(neighborId)) {
            parentMap.set(neighborId, n.id);
            assigned.add(neighborId);
          } else if (neighborNode.tier === 4) {
            const currentParentId = parentMap.get(neighborId);
            if (currentParentId) {
              const currentParent = tiered.find(t => t.id === currentParentId);
              if (currentParent && tierLevel > currentParent.tier) {
                parentMap.set(neighborId, n.id);
              }
            }
          }
        }
      }
    }
  }

  // Remaining unconnected → first router
  const firstRouter = tiered.find(n => n.tier === 1);
  for (const n of tiered) {
    if (!assigned.has(n.id) && n.id !== INTERNET_ID) {
      if (firstRouter) parentMap.set(n.id, firstRouter.id);
      assigned.add(n.id);
    }
  }

  // ── Separate infra and client nodes ──
  const clientNodes = tiered.filter(n => n.tier === 4);

  // Group children by parent (infra-only for radial layout)
  const infraChildrenOf = new Map<string, string[]>();
  for (const [child, parent] of parentMap) {
    const childNode = tiered.find(n => n.id === child);
    if (!childNode || childNode.tier === 4) continue; // exclude clients
    if (!infraChildrenOf.has(parent)) infraChildrenOf.set(parent, []);
    infraChildrenOf.get(parent)!.push(child);
  }

  // Group clients by parent device
  const clientsOf = new Map<string, typeof clientNodes>();
  for (const cn of clientNodes) {
    const parent = parentMap.get(cn.id);
    if (!parent) continue;
    if (!clientsOf.has(parent)) clientsOf.set(parent, []);
    clientsOf.get(parent)!.push(cn);
  }

  // ── Radial layout for infrastructure ──
  const rootId = internetNode?.id ?? firstRouter?.id ?? tiered[0]?.id;
  if (!rootId) return { nodes: [], links: [], width: 0, height: 0 };

  // BFS for ring levels (infra only)
  const ringLevel = new Map<string, number>();
  ringLevel.set(rootId, 0);
  const bfsQueue = [rootId];
  let head = 0;
  while (head < bfsQueue.length) {
    const current = bfsQueue[head++];
    const children = infraChildrenOf.get(current) ?? [];
    for (const child of children) {
      if (!ringLevel.has(child)) {
        ringLevel.set(child, (ringLevel.get(current) ?? 0) + 1);
        bfsQueue.push(child);
      }
    }
  }

  // Count infra leaves for angular weight
  const subtreeSize = new Map<string, number>();
  function countLeaves(id: string): number {
    const children = infraChildrenOf.get(id) ?? [];
    if (children.length === 0) { subtreeSize.set(id, 1); return 1; }
    let total = 0;
    for (const c of children) total += countLeaves(c);
    subtreeSize.set(id, total);
    return total;
  }
  countLeaves(rootId);

  const baseRadius = 180;
  const ringSpacing = 160;

  // Position infra nodes radially
  const positions = new Map<string, { x: number; y: number }>();
  const cx = 0, cy = 0;
  positions.set(rootId, { x: cx, y: cy });

  // Track the angle each infra node was placed at (for client cluster direction)
  const nodeAngle = new Map<string, number>();
  nodeAngle.set(rootId, 0);

  function layoutInfraChildren(parentId: string, angleStart: number, angleEnd: number) {
    const children = infraChildrenOf.get(parentId) ?? [];
    if (children.length === 0) return;

    const parentRing = ringLevel.get(parentId) ?? 0;
    const radius = baseRadius + parentRing * ringSpacing;

    const totalWeight = children.reduce((sum, c) => sum + (subtreeSize.get(c) ?? 1), 0);
    let currentAngle = angleStart;

    for (const child of children) {
      const weight = subtreeSize.get(child) ?? 1;
      const span = (angleEnd - angleStart) * (weight / totalWeight);
      const midAngle = currentAngle + span / 2;

      positions.set(child, {
        x: cx + radius * Math.cos(midAngle),
        y: cy + radius * Math.sin(midAngle),
      });
      nodeAngle.set(child, midAngle);

      layoutInfraChildren(child, currentAngle, currentAngle + span);
      currentAngle += span;
    }
  }

  layoutInfraChildren(rootId, 0, 2 * Math.PI);

  // ── Position client nodes in grid clusters near their parent ──
  // Clients are arranged in a grid that radiates outward from the parent.
  // Rows extend outward (radial), columns spread tangentially.
  // Both row and column spacing are computed to guarantee no label overlap,
  // accounting for the grid's rotation angle (labels are always horizontal text).
  const clientGap = 70;     // first row distance from parent
  const minSpacing = 70;    // minimum spacing in either direction
  const labelH = 18;        // approximate label height in SVG units

  for (const [parentId, clients] of clientsOf) {
    const parentPos = positions.get(parentId);
    if (!parentPos) continue;

    // Outward direction from center through parent
    const dx = parentPos.x - cx;
    const dy = parentPos.y - cy;
    const len = Math.sqrt(dx * dx + dy * dy) || 1;
    const rx = dx / len, ry = dy / len;
    const tx = -ry, ty = rx;

    const count = clients.length;

    // Estimate widest label in this cluster (~7px per char)
    const maxLabelW = clients.reduce((max, c) => Math.max(max, nodeLabel(c).length * 7), 0);

    // Row spacing (radial direction): when the radial vector is mostly horizontal,
    // adjacent rows need enough horizontal separation for labels not to overlap.
    // If vertical separation between rows (rowSpacing * |ry|) < labelH, we need
    // rowSpacing * |rx| >= maxLabelW + pad.
    const absRx = Math.abs(rx), absRy = Math.abs(ry);
    let rowSpacing = minSpacing;
    if (absRy * minSpacing < labelH && absRx > 0.1) {
      rowSpacing = Math.max(minSpacing, (maxLabelW + 10) / absRx);
    }

    // Column spacing (tangent direction): same logic but for the tangent vector.
    // tx = -ry, ty = rx, so |tx| = absRy, |ty| = absRx.
    let colSpacing = Math.max(minSpacing, maxLabelW + 20);
    if (absRx * minSpacing < labelH && absRy > 0.1) {
      colSpacing = Math.max(colSpacing, (maxLabelW + 10) / absRy);
    }

    const maxCols = Math.min(count, 6);

    for (let i = 0; i < count; i++) {
      const row = Math.floor(i / maxCols);
      const colsInRow = Math.min(maxCols, count - row * maxCols);
      const col = i % maxCols;

      const radialDist = clientGap + row * rowSpacing;
      const tangentialOffset = (col - (colsInRow - 1) / 2) * colSpacing;

      positions.set(clients[i].id, {
        x: parentPos.x + rx * radialDist + tx * tangentialOffset,
        y: parentPos.y + ry * radialDist + ty * tangentialOffset,
      });
    }
  }

  resolveOverlaps(positions, tiered, rootId);

  // ── Compute bounding box ──
  let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity;
  for (const pos of positions.values()) {
    minX = Math.min(minX, pos.x);
    maxX = Math.max(maxX, pos.x);
    minY = Math.min(minY, pos.y);
    maxY = Math.max(maxY, pos.y);
  }
  const padding = 120;
  const width = maxX - minX + padding * 2;
  const height = maxY - minY + padding * 2;
  const offsetX = -minX + padding;
  const offsetY = -minY + padding;

  // Build layout nodes
  const layoutNodes: LayoutNode[] = [];
  const nodeById = new Map<string, LayoutNode>();
  for (const n of tiered) {
    const pos = positions.get(n.id);
    if (!pos) continue;
    const ln: LayoutNode = {
      id: n.id,
      name: n.name,
      deviceType: n.deviceType,
      status: n.status,
      model: n.model,
      host: n.host,
      isDiscovered: n.isDiscovered,
      icon: n.icon,
      macVendor: n.macVendor,
      x: pos.x + offsetX,
      y: pos.y + offsetY,
      tier: tierForType(n.deviceType),
      parentId: parentMap.get(n.id) ?? null,
    };
    layoutNodes.push(ln);
    nodeById.set(n.id, ln);
  }

  // Build layout links (straight lines)
  const layoutLinks: LayoutLink[] = [];
  const linkSet = new Set<string>();

  for (const node of layoutNodes) {
    if (node.parentId) {
      const key = [node.parentId, node.id].sort().join('-');
      if (!linkSet.has(key)) {
        linkSet.add(key);
        const meta = linkMeta.get(`${node.parentId}-${node.id}`) ?? linkMeta.get(`${node.id}-${node.parentId}`);
        const parentPos = nodeById.get(node.parentId);
        layoutLinks.push({
          sourceId: node.parentId,
          targetId: node.id,
          localInterface: meta?.localInterface ?? '',
          remoteInterface: meta?.remoteInterface ?? null,
          points: parentPos ? [{ x: parentPos.x, y: parentPos.y }, { x: node.x, y: node.y }] : [],
        });
      }
    }
  }

  // Additional LLDP links (skip clients)
  for (const link of rawLinks) {
    const target = link.effectiveTargetId ?? link.targetDeviceId;
    if (!target || !nodeById.has(link.sourceDeviceId) || !nodeById.has(target)) continue;
    const tgtNode = nodeById.get(target);
    const srcNode = nodeById.get(link.sourceDeviceId);
    if (tgtNode?.deviceType === 'Client' || srcNode?.deviceType === 'Client') continue;
    const key = [link.sourceDeviceId, target].sort().join('-');
    if (!linkSet.has(key)) {
      linkSet.add(key);
      layoutLinks.push({
        sourceId: link.sourceDeviceId,
        targetId: target,
        localInterface: link.localInterface,
        remoteInterface: link.remoteInterface,
        points: [{ x: srcNode!.x, y: srcNode!.y }, { x: tgtNode!.x, y: tgtNode!.y }],
      });
    }
  }

  const graphInfo = { width, height };
  return {
    nodes: layoutNodes,
    links: layoutLinks,
    width: graphInfo.width + 120,
    height: graphInfo.height + 80,
  };
}

/* ── Collision removal ── */

const NODE_RADIUS = { infra: 24, client: 16 };
const OVERLAP_GAP = 10;
const OVERLAP_ITERATIONS = 400;

/** Footprint of a node: its circle plus the horizontal label(s) rendered underneath. */
function nodeBox(n: { name: string; host?: string | null; deviceType: string }) {
  const isClient = n.deviceType === 'Client';
  const r = isClient ? NODE_RADIUS.client : NODE_RADIUS.infra;
  // ~7 px per character at the label font size; the host line only renders on infra nodes
  const labelW = Math.max(nodeLabel(n).length * 7, !isClient && n.host ? n.host.length * 6.5 : 0);
  return {
    halfW: Math.max(r, labelW / 2),
    above: r,
    below: r + (isClient ? 20 : 32),
    // Infra anchors the picture, so clients do most of the moving
    mobility: isClient ? 1 : 0.35,
  };
}

/**
 * The radial infra rings and the client grids are placed independently, so a discovered peer
 * on a ring can land inside a router's client grid. Repeatedly push overlapping footprints
 * apart along whichever axis needs the smaller move until nothing overlaps.
 */
function resolveOverlaps(
  positions: Map<string, { x: number; y: number }>,
  nodes: readonly { id: string; name: string; host?: string | null; deviceType: string }[],
  rootId: string,
) {
  const items = nodes
    .filter(n => positions.has(n.id))
    .map(n => ({ id: n.id, pos: positions.get(n.id)!, ...nodeBox(n), mobility: n.id === rootId ? 0 : nodeBox(n).mobility }));

  for (let iter = 0; iter < OVERLAP_ITERATIONS; iter++) {
    let moved = false;
    for (let i = 0; i < items.length; i++) {
      for (let j = i + 1; j < items.length; j++) {
        const a = items[i], b = items[j];
        const overlapX = Math.min(a.pos.x + a.halfW, b.pos.x + b.halfW) - Math.max(a.pos.x - a.halfW, b.pos.x - b.halfW) + OVERLAP_GAP;
        const overlapY = Math.min(a.pos.y + a.below, b.pos.y + b.below) - Math.max(a.pos.y - a.above, b.pos.y - b.above) + OVERLAP_GAP;
        if (overlapX <= 0 || overlapY <= 0) continue;
        const total = a.mobility + b.mobility;
        if (total === 0) continue;
        moved = true;
        if (overlapX < overlapY) {
          const dir = Math.sign(b.pos.x - a.pos.x) || 1;
          a.pos.x -= dir * overlapX * (a.mobility / total);
          b.pos.x += dir * overlapX * (b.mobility / total);
        } else {
          const dir = Math.sign(b.pos.y - a.pos.y) || 1;
          a.pos.y -= dir * overlapY * (a.mobility / total);
          b.pos.y += dir * overlapY * (b.mobility / total);
        }
      }
    }
    if (!moved) break;
  }
}

/* ── Smooth edge path from dagre waypoints ── */
function edgePath(points: { x: number; y: number }[]): string {
  if (points.length === 0) return '';
  if (points.length === 1) return `M${points[0].x},${points[0].y}`;
  if (points.length === 2) return `M${points[0].x},${points[0].y}L${points[1].x},${points[1].y}`;
  // Smooth cubic Bézier through dagre waypoints
  let d = `M${points[0].x},${points[0].y}`;
  for (let i = 1; i < points.length - 1; i++) {
    const curr = points[i];
    const next = points[i + 1];
    const cpx2 = (curr.x + next.x) / 2;
    const cpy2 = (curr.y + next.y) / 2;
    if (i === 1) d += `Q${curr.x},${curr.y},${cpx2},${cpy2}`;
    else d += `T${cpx2},${cpy2}`;
  }
  const last = points[points.length - 1];
  d += `L${last.x},${last.y}`;
  return d;
}

/* ── Straight-line fallback ── */
function straightPath(sx: number, sy: number, tx: number, ty: number, srcR: number, tgtR: number): string {
  const dx = tx - sx, dy = ty - sy;
  const len = Math.sqrt(dx * dx + dy * dy) || 1;
  const ux = dx / len, uy = dy / len;
  return `M${sx + ux * srcR},${sy + uy * srcR}L${tx - ux * tgtR},${ty - uy * tgtR}`;
}

/* ── Label position along a polyline path at parameter t (0-1) ── */
function labelPosition(points: { x: number; y: number }[], t: number): { x: number; y: number } {
  if (points.length < 2) return points[0] ?? { x: 0, y: 0 };
  let totalLen = 0;
  const segs: number[] = [];
  for (let i = 1; i < points.length; i++) {
    const dx = points[i].x - points[i - 1].x;
    const dy = points[i].y - points[i - 1].y;
    segs.push(Math.sqrt(dx * dx + dy * dy));
    totalLen += segs[segs.length - 1];
  }
  let target = t * totalLen;
  for (let i = 0; i < segs.length; i++) {
    if (target <= segs[i] || i === segs.length - 1) {
      const ratio = segs[i] > 0 ? target / segs[i] : 0;
      return {
        x: points[i].x + (points[i + 1].x - points[i].x) * ratio,
        y: points[i].y + (points[i + 1].y - points[i].y) * ratio,
      };
    }
    target -= segs[i];
  }
  return points[points.length - 1];
}

/* ── Main graph component ── */
function TopologyGraph({ nodes: rawNodes, links: rawLinks }: { nodes: TopologyNodeDto[]; links: TopologyLinkDto[] }) {
  const baseLayout = useMemo(() => buildLayout(rawNodes, rawLinks), [rawNodes, rawLinks]);
  // Dragged positions override the computed layout; a fresh layout discards them
  const [dragOffsets, setDragOffsets] = useState<Map<string, { x: number; y: number }>>(new Map());
  const [dragLayout, setDragLayout] = useState(baseLayout);
  if (dragLayout !== baseLayout) {
    setDragLayout(baseLayout);
    setDragOffsets(new Map());
  }
  const [tooltip, setTooltip] = useState<{ node: LayoutNode; x: number; y: number } | null>(null);
  const svgRef = useRef<SVGSVGElement>(null);
  const wrapRef = useRef<HTMLDivElement>(null);

  // Pan & zoom state
  const [view, setView] = useState({ zoom: 1, panX: 0, panY: 0 });
  const isPanning = useRef(false);
  const panStart = useRef({ x: 0, y: 0 });
  const viewAtPanStart = useRef(view);

  // Drag state
  const dragState = useRef<{ nodeId: string; startX: number; startY: number; origX: number; origY: number; moved: boolean } | null>(null);

  // Effective node positions (base + drag offsets)
  const nodePositions = useMemo(() => {
    const map = new Map<string, { x: number; y: number }>();
    for (const n of baseLayout.nodes) map.set(n.id, dragOffsets.get(n.id) ?? { x: n.x, y: n.y });
    return map;
  }, [baseLayout, dragOffsets]);
  // Pointer handlers read positions outside render
  const nodePositionsRef = useRef(nodePositions);
  useEffect(() => { nodePositionsRef.current = nodePositions; }, [nodePositions]);

  // Fit-to-view on load: frame every node including its label. If that would shrink the graph
  // below a readable zoom, keep the floor zoom and centre on the infrastructure instead.
  useLayoutEffect(() => {
    const wrap = wrapRef.current;
    if (!wrap || baseLayout.nodes.length === 0) return;
    const bounds = (nodes: LayoutNode[]) => {
      const boxes = nodes.map(n => ({ n, b: nodeBox(n) }));
      return {
        minX: Math.min(...boxes.map(({ n, b }) => n.x - b.halfW)) - 20,
        maxX: Math.max(...boxes.map(({ n, b }) => n.x + b.halfW)) + 20,
        minY: Math.min(...boxes.map(({ n, b }) => n.y - b.above)) - 20,
        maxY: Math.max(...boxes.map(({ n, b }) => n.y + b.below)) + 20,
      };
    };
    const containerW = wrap.clientWidth;
    const containerH = wrap.clientHeight;
    const all = bounds(baseLayout.nodes);
    const allZoom = Math.min(containerW / (all.maxX - all.minX), containerH / (all.maxY - all.minY), 1.2);
    const infra = baseLayout.nodes.filter(n => n.tier < 4);
    const target = allZoom >= MIN_FIT_ZOOM || infra.length === 0 ? all : bounds(infra);
    const zoom = Math.max(Math.min(allZoom, 1.2), MIN_FIT_ZOOM);
    const cxContent = (target.minX + target.maxX) / 2;
    const cyContent = (target.minY + target.maxY) / 2;
    setView({ zoom, panX: containerW / 2 - cxContent * zoom, panY: containerH / 2 - cyContent * zoom });
  }, [baseLayout]);

  const handleWheel = useCallback((e: React.WheelEvent) => {
    e.preventDefault();
    const wrap = wrapRef.current;
    if (!wrap) return;
    const rect = wrap.getBoundingClientRect();
    const mx = e.clientX - rect.left;
    const my = e.clientY - rect.top;
    const factor = e.deltaY < 0 ? 1.12 : 1 / 1.12;
    setView(prev => {
      const newZoom = Math.min(Math.max(prev.zoom * factor, 0.1), 5);
      const ratio = newZoom / prev.zoom;
      return {
        zoom: newZoom,
        panX: mx - ratio * (mx - prev.panX),
        panY: my - ratio * (my - prev.panY),
      };
    });
  }, []);

  // Pan handlers (on background)
  const handlePointerDown = useCallback((e: React.PointerEvent) => {
    if ((e.target as Element).closest(`.${styles.nodeGroup}`)) return;
    isPanning.current = true;
    panStart.current = { x: e.clientX, y: e.clientY };
    setView(v => { viewAtPanStart.current = v; return v; });
    (e.target as Element).setPointerCapture?.(e.pointerId);
  }, []);

  const handlePointerMove = useCallback((e: React.PointerEvent) => {
    // Handle node drag
    if (dragState.current) {
      const ds = dragState.current;
      const dx = (e.clientX - ds.startX) / view.zoom;
      const dy = (e.clientY - ds.startY) / view.zoom;
      if (Math.abs(dx) > 2 || Math.abs(dy) > 2) ds.moved = true;
      setDragOffsets(prev => {
        const next = new Map(prev);
        next.set(ds.nodeId, { x: ds.origX + dx, y: ds.origY + dy });
        return next;
      });
      return;
    }
    // Handle pan
    if (!isPanning.current) return;
    const v = viewAtPanStart.current;
    setView({
      zoom: v.zoom,
      panX: v.panX + (e.clientX - panStart.current.x),
      panY: v.panY + (e.clientY - panStart.current.y),
    });
  }, [view.zoom]);

  const handlePointerUp = useCallback(() => {
    isPanning.current = false;
    dragState.current = null;
  }, []);

  // Node drag start
  const handleNodePointerDown = useCallback((nodeId: string, e: React.PointerEvent) => {
    e.stopPropagation();
    const pos = nodePositionsRef.current.get(nodeId);
    if (!pos) return;
    dragState.current = {
      nodeId,
      startX: e.clientX,
      startY: e.clientY,
      origX: pos.x,
      origY: pos.y,
      moved: false,
    };
    (e.target as Element).setPointerCapture?.(e.pointerId);
  }, []);

  const handleNodeClick = useCallback((node: LayoutNode, e: React.MouseEvent) => {
    e.stopPropagation();
    // Don't show tooltip if we just finished dragging
    if (dragState.current?.moved) return;
    setTooltip(prev => prev?.node.id === node.id ? null : { node, x: e.clientX, y: e.clientY });
  }, []);

  if (baseLayout.nodes.length === 0) return null;

  const viewWidth = baseLayout.width;
  const viewHeight = baseLayout.height;

  return (
    <div
      ref={wrapRef}
      className={styles.svgWrap}
      onClick={() => setTooltip(null)}
      onWheel={handleWheel}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onPointerLeave={handlePointerUp}
    >
      <svg
        ref={svgRef}
        viewBox={`0 0 ${viewWidth} ${viewHeight}`}
        width={viewWidth}
        height={viewHeight}
        style={{ transform: `translate(${view.panX}px, ${view.panY}px) scale(${view.zoom})`, transformOrigin: '0 0' }}
      >
        {/* Links */}
        {baseLayout.links.map((link, i) => {
          const srcPos = nodePositions.get(link.sourceId);
          const tgtPos = nodePositions.get(link.targetId);
          if (!srcPos || !tgtPos) return null;

          const srcNode = baseLayout.nodes.find(n => n.id === link.sourceId)!;
          const tgtNode = baseLayout.nodes.find(n => n.id === link.targetId)!;
          const srcRadius = srcNode.deviceType === 'Client' ? 16 : 24;
          const tgtRadius = tgtNode.deviceType === 'Client' ? 16 : 24;
          const isClientLink = tgtNode.deviceType === 'Client';

          // If node was dragged, use straight line; otherwise use dagre edge points
          const srcDragged = dragOffsets.has(link.sourceId);
          const tgtDragged = dragOffsets.has(link.targetId);
          const useStraight = srcDragged || tgtDragged || link.points.length < 2;

          let pathD: string;
          let pathPoints: { x: number; y: number }[];

          if (useStraight) {
            pathD = straightPath(srcPos.x, srcPos.y, tgtPos.x, tgtPos.y, srcRadius, tgtRadius);
            pathPoints = [srcPos, tgtPos];
          } else {
            // Use dagre edge waypoints with adjusted endpoints
            const pts = [...link.points];
            pts[0] = { x: srcPos.x, y: srcPos.y };
            pts[pts.length - 1] = { x: tgtPos.x, y: tgtPos.y };
            pathD = edgePath(pts);
            pathPoints = pts;
          }

          // Label positions along the path
          const srcLabelPos = labelPosition(pathPoints, 0.2);
          const tgtLabelPos = labelPosition(pathPoints, 0.8);

          return (
            <g key={i}>
              <path
                d={pathD}
                className={isClientLink ? styles.clientLink : styles.link}
                fill="none"
              />
              {!isClientLink && link.localInterface && (
                <text x={srcLabelPos.x + 6} y={srcLabelPos.y - 4} className={styles.linkLabel}>
                  {link.localInterface}
                </text>
              )}
              {!isClientLink && link.remoteInterface && (
                <text x={tgtLabelPos.x + 6} y={tgtLabelPos.y + 4} className={styles.linkLabel}>
                  {link.remoteInterface}
                </text>
              )}
            </g>
          );
        })}

        {/* Nodes */}
        {baseLayout.nodes.map((node) => {
          const pos = nodePositions.get(node.id);
          if (!pos) return null;
          const isInternet = node.id === INTERNET_ID;
          const isClient = node.deviceType === 'Client';
          const radius = isClient ? 16 : 24;
          const iconSize = isClient ? 14 : 18;
          const iconOffset = isClient ? 7 : 12;
          const statusCls = node.status.toLowerCase() === 'online' ? styles.statusOnline
            : node.status.toLowerCase() === 'offline' ? styles.statusOffline
            : styles.statusUnknown;
          return (
            <g
              key={node.id}
              className={styles.nodeGroup}
              onPointerDown={(e) => handleNodePointerDown(node.id, e)}
              onClick={(e) => handleNodeClick(node, e)}
            >
              <circle
                cx={pos.x} cy={pos.y} r={radius}
                className={`${styles.nodeCircle} ${isInternet ? styles.internetNode : isClient ? styles.clientNode : node.isDiscovered ? styles.discoveredNode : statusCls}`}
              />
              <foreignObject x={pos.x - iconOffset} y={pos.y - iconOffset} width={iconSize + (isClient ? 0 : 6)} height={iconSize + (isClient ? 0 : 6)} style={{ pointerEvents: 'none' }}>
                <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'center', width: '100%', height: '100%' }}>
                  <MdiIcon
                    path={deviceIcon(node.deviceType, node.name, node.icon, node.macVendor)}
                    size={iconSize}
                    className={isInternet ? styles.internetIcon : isClient ? styles.clientIcon : styles.nodeIcon}
                  />
                </div>
              </foreignObject>
              <title>{node.host ? `${node.name} · ${node.host}` : node.name}</title>
              <text x={pos.x} y={pos.y + radius + 14} className={isClient ? styles.clientLabel : styles.nodeLabel}>
                {nodeLabel(node)}
              </text>
              {node.host && !isInternet && !isClient && (
                <text x={pos.x} y={pos.y + radius + 26} className={styles.nodeHost}>
                  {node.host}
                </text>
              )}
            </g>
          );
        })}
      </svg>

      {tooltip && (
        <div className={styles.tooltip} style={{ left: tooltip.x + 12, top: tooltip.y - 10, position: 'fixed' }}>
          <span className={styles.tooltipName}>{tooltip.node.name}</span>
          {tooltip.node.host && <span className={styles.tooltipMeta}>{tooltip.node.host}</span>}
          <span className={styles.tooltipMeta}>Type: {formatDeviceType(tooltip.node.deviceType)}</span>
          <span className={styles.tooltipMeta}>Status: {tooltip.node.status}</span>
          {tooltip.node.model && <span className={styles.tooltipMeta}>Model: {tooltip.node.model}</span>}
          {tooltip.node.isDiscovered && <span className={styles.tooltipDiscovered}>Discovered via LLDP/CDP</span>}
        </div>
      )}
    </div>
  );
}
