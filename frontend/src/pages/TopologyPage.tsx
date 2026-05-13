import { useState, useEffect, useRef, useCallback } from 'react';
import { useQuery } from '@tanstack/react-query';
import { api, type TopologyDto, type TopologyNodeDto, type TopologyLinkDto } from '../api';
import { SkeletonChart, EmptyState } from '../components/ui';
import { MdiIcon } from '../components/MdiIcon';
import { getIconPath } from '../components/DeviceIcon';
import { mdiLan } from '@mdi/js';
import { deviceTypeIconPath, tierForType, formatDeviceType } from '../deviceTypes';
import dagre from '@dagrejs/dagre';
import styles from './TopologyPage.module.css';

const INTERNET_ID = 'ffffffff-ffff-ffff-ffff-ffffffffffff';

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

function deviceIcon(deviceType: string, icon?: string | null) {
  if (deviceType === 'Client' && icon) return getIconPath(icon);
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

/* ── Build hierarchical layout using dagre ── */
function buildLayout(rawNodes: TopologyNodeDto[], rawLinks: TopologyLinkDto[]): { nodes: LayoutNode[]; links: LayoutLink[]; width: number; height: number } {
  const nodeMap = new Map<string, TopologyNodeDto>();
  rawNodes.forEach(n => nodeMap.set(n.id, n));

  // Build adjacency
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

  // Internet → routers
  const internetNode = tiered.find(n => n.id === INTERNET_ID);
  if (internetNode) {
    assigned.add(internetNode.id);
    for (const n of tiered) {
      if (n.tier === 1) {
        parentMap.set(n.id, internetNode.id);
        assigned.add(n.id);
      }
    }
  }

  // Propagate through tiers 1→2→3, assigning unassigned neighbors as children.
  // For client nodes (tier 4), allow reassignment to a better parent:
  // AP (tier 3) > Switch (tier 2) > Router (tier 1).
  for (const tierLevel of [1, 2, 3]) {
    for (const n of tiered) {
      if (n.tier === tierLevel && assigned.has(n.id)) {
        const neighbors = adj.get(n.id) ?? new Set();
        for (const neighborId of neighbors) {
          const neighborNode = tiered.find(t => t.id === neighborId);
          if (!neighborNode) continue;

          if (!assigned.has(neighborId)) {
            // First assignment
            parentMap.set(neighborId, n.id);
            assigned.add(neighborId);
          } else if (neighborNode.tier === 4) {
            // Client already assigned — reassign if current tier is more specific
            // (higher tier number = closer to edge = better parent for clients)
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

  // ── Dagre graph setup ──
  const g = new dagre.graphlib.Graph();
  g.setGraph({
    rankdir: 'TB',
    nodesep: 60,
    ranksep: 140,
    edgesep: 30,
    marginx: 60,
    marginy: 40,
    ranker: 'network-simplex',
  });
  g.setDefaultEdgeLabel(() => ({}));

  // Add nodes with sizes based on type
  const isClientNode = (dt: string) => dt === 'Client';
  for (const n of tiered) {
    const client = isClientNode(n.deviceType);
    const w = client ? Math.max(n.name.length * 5, 50) + 20 : Math.max(n.name.length * 6.5, 70) + 40;
    const h = client ? 50 : 70;
    g.setNode(n.id, { width: w, height: h });
  }

  // Add edges from parent relationships (defines hierarchy)
  const edgeSet = new Set<string>();
  for (const node of tiered) {
    const parent = parentMap.get(node.id);
    if (parent) {
      const key = `${parent}-${node.id}`;
      if (!edgeSet.has(key)) {
        edgeSet.add(key);
        g.setEdge(parent, node.id);
      }
    }
  }

  // Also add LLDP links not captured by parent relationships (skip client extras)
  for (const link of rawLinks) {
    const target = link.effectiveTargetId ?? link.targetDeviceId;
    if (!target) continue;
    const srcTier = tiered.find(n => n.id === link.sourceDeviceId)?.tier ?? 0;
    const tgtTier = tiered.find(n => n.id === target)?.tier ?? 0;
    if (srcTier === 4 || tgtTier === 4) continue; // clients only connect via parent
    const key1 = `${link.sourceDeviceId}-${target}`;
    const key2 = `${target}-${link.sourceDeviceId}`;
    if (!edgeSet.has(key1) && !edgeSet.has(key2)) {
      edgeSet.add(key1);
      g.setEdge(link.sourceDeviceId, target);
    }
  }

  // Run dagre layout
  dagre.layout(g);

  // Extract positions
  const layoutNodes: LayoutNode[] = [];
  const nodeById = new Map<string, LayoutNode>();
  for (const n of tiered) {
    const pos = g.node(n.id);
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
      x: pos.x,
      y: pos.y,
      tier: tierForType(n.deviceType),
      parentId: parentMap.get(n.id) ?? null,
    };
    layoutNodes.push(ln);
    nodeById.set(n.id, ln);
  }

  // Build layout links with edge points from dagre
  const layoutLinks: LayoutLink[] = [];
  const linkSet = new Set<string>();

  // From parent relationships
  for (const node of layoutNodes) {
    if (node.parentId) {
      const key = [node.parentId, node.id].sort().join('-');
      if (!linkSet.has(key)) {
        linkSet.add(key);
        const meta = linkMeta.get(`${node.parentId}-${node.id}`) ?? linkMeta.get(`${node.id}-${node.parentId}`);
        const edge = g.edge(node.parentId, node.id) ?? g.edge(node.id, node.parentId);
        layoutLinks.push({
          sourceId: node.parentId,
          targetId: node.id,
          localInterface: meta?.localInterface ?? '',
          remoteInterface: meta?.remoteInterface ?? null,
          points: edge?.points ?? [],
        });
      }
    }
  }

  // Additional LLDP links (skip extra links to clients — they only connect via their parent)
  for (const link of rawLinks) {
    const target = link.effectiveTargetId ?? link.targetDeviceId;
    if (!target || !nodeById.has(link.sourceDeviceId) || !nodeById.has(target)) continue;
    const tgtNode = nodeById.get(target);
    const srcNode = nodeById.get(link.sourceDeviceId);
    if (tgtNode?.deviceType === 'Client' || srcNode?.deviceType === 'Client') continue;
    const key = [link.sourceDeviceId, target].sort().join('-');
    if (!linkSet.has(key)) {
      linkSet.add(key);
      const edge = g.edge(link.sourceDeviceId, target) ?? g.edge(target, link.sourceDeviceId);
      layoutLinks.push({
        sourceId: link.sourceDeviceId,
        targetId: target,
        localInterface: link.localInterface,
        remoteInterface: link.remoteInterface,
        points: edge?.points ?? [],
      });
    }
  }

  const graphInfo = g.graph();
  return {
    nodes: layoutNodes,
    links: layoutLinks,
    width: (graphInfo.width ?? 800) + 120,
    height: (graphInfo.height ?? 600) + 80,
  };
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
  const [baseLayout, setBaseLayout] = useState<ReturnType<typeof buildLayout> | null>(null);
  // Dragged positions override dagre positions
  const [dragOffsets, setDragOffsets] = useState<Map<string, { x: number; y: number }>>(new Map());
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

  useEffect(() => {
    const layout = buildLayout(rawNodes, rawLinks);
    setBaseLayout(layout);
    setDragOffsets(new Map());
  }, [rawNodes, rawLinks]);

  // Compute effective node positions (base + drag offsets)
  const nodePositions = useRef(new Map<string, { x: number; y: number }>());
  if (baseLayout) {
    nodePositions.current.clear();
    for (const n of baseLayout.nodes) {
      const offset = dragOffsets.get(n.id);
      nodePositions.current.set(n.id, offset ?? { x: n.x, y: n.y });
    }
  }

  // Fit-to-view on initial load — focus on infrastructure tiers (0-3)
  useEffect(() => {
    if (!baseLayout || !wrapRef.current) return;
    const infraNodes = baseLayout.nodes.filter(n => n.tier < 4);
    const fitNodes = infraNodes.length > 0 ? infraNodes : baseLayout.nodes;
    if (fitNodes.length === 0) return;
    const minX = Math.min(...fitNodes.map(n => n.x)) - 60;
    const maxX = Math.max(...fitNodes.map(n => n.x)) + 60;
    const minY = Math.min(...fitNodes.map(n => n.y)) - 40;
    const maxY = Math.max(...fitNodes.map(n => n.y)) + 60;
    const contentW = maxX - minX;
    const contentH = maxY - minY;
    const containerW = wrapRef.current.clientWidth;
    const containerH = wrapRef.current.clientHeight;
    const fitZoom = Math.min(containerW / contentW, containerH / contentH, 1.2);
    setView({
      zoom: fitZoom,
      panX: (containerW - contentW * fitZoom) / 2 - minX * fitZoom,
      panY: (containerH - contentH * fitZoom) / 2 - minY * fitZoom,
    });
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
    const pos = nodePositions.current.get(nodeId);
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

  if (!baseLayout || baseLayout.nodes.length === 0) return null;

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
          const srcPos = nodePositions.current.get(link.sourceId);
          const tgtPos = nodePositions.current.get(link.targetId);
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
          const pos = nodePositions.current.get(node.id);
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
                    path={deviceIcon(node.deviceType, node.icon)}
                    size={iconSize}
                    className={isInternet ? styles.internetIcon : isClient ? styles.clientIcon : styles.nodeIcon}
                  />
                </div>
              </foreignObject>
              <text x={pos.x} y={pos.y + radius + 14} className={isClient ? styles.clientLabel : styles.nodeLabel}>
                {node.name}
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
