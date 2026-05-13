import { useState, useEffect, useRef, useCallback } from 'react';
import { useQuery } from '@tanstack/react-query';
import { api, type TopologyDto, type TopologyNodeDto, type TopologyLinkDto } from '../api';
import { SkeletonChart, EmptyState } from '../components/ui';
import { MdiIcon } from '../components/MdiIcon';
import { mdiLan } from '@mdi/js';
import styles from './TopologyPage.module.css';

interface SimNode {
  id: string;
  name: string;
  deviceType: string;
  status: string;
  model: string | null;
  host: string;
  x: number;
  y: number;
  vx: number;
  vy: number;
}

interface SimLink {
  source: number;
  target: number;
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

function TopologyGraph({ nodes: rawNodes, links: rawLinks }: { nodes: TopologyNodeDto[]; links: TopologyLinkDto[] }) {
  const svgRef = useRef<SVGSVGElement>(null);
  const [simNodes, setSimNodes] = useState<SimNode[]>([]);
  const [simLinks, setSimLinks] = useState<SimLink[]>([]);
  const [tooltip, setTooltip] = useState<{ node: SimNode; x: number; y: number } | null>(null);

  // Initialize simulation
  useEffect(() => {
    const width = 800;
    const height = 600;
    const nodeMap = new Map<string, number>();

    const sNodes: SimNode[] = rawNodes.map((n, i) => {
      nodeMap.set(n.id, i);
      const angle = (2 * Math.PI * i) / rawNodes.length;
      const r = Math.min(width, height) * 0.3;
      return {
        id: n.id,
        name: n.name,
        deviceType: n.deviceType,
        status: n.status,
        model: n.model,
        host: n.host,
        x: width / 2 + r * Math.cos(angle),
        y: height / 2 + r * Math.sin(angle),
        vx: 0,
        vy: 0,
      };
    });

    const sLinks: SimLink[] = [];
    for (const link of rawLinks) {
      const si = nodeMap.get(link.sourceDeviceId);
      const ti = link.targetDeviceId ? nodeMap.get(link.targetDeviceId) : undefined;
      if (si !== undefined && ti !== undefined) {
        sLinks.push({ source: si, target: ti });
      }
    }

    // Simple force simulation
    const repulsion = 5000;
    const attraction = 0.005;
    const damping = 0.9;
    const centerX = width / 2;
    const centerY = height / 2;
    const centerGravity = 0.01;

    for (let iter = 0; iter < 200; iter++) {
      // Repulsive forces between all node pairs
      for (let i = 0; i < sNodes.length; i++) {
        for (let j = i + 1; j < sNodes.length; j++) {
          const dx = sNodes[i].x - sNodes[j].x;
          const dy = sNodes[i].y - sNodes[j].y;
          const dist = Math.sqrt(dx * dx + dy * dy) || 1;
          const force = repulsion / (dist * dist);
          const fx = (dx / dist) * force;
          const fy = (dy / dist) * force;
          sNodes[i].vx += fx;
          sNodes[i].vy += fy;
          sNodes[j].vx -= fx;
          sNodes[j].vy -= fy;
        }
      }

      // Attractive forces along links
      for (const link of sLinks) {
        const a = sNodes[link.source];
        const b = sNodes[link.target];
        const dx = b.x - a.x;
        const dy = b.y - a.y;
        const dist = Math.sqrt(dx * dx + dy * dy) || 1;
        const force = dist * attraction;
        const fx = (dx / dist) * force;
        const fy = (dy / dist) * force;
        a.vx += fx;
        a.vy += fy;
        b.vx -= fx;
        b.vy -= fy;
      }

      // Center gravity
      for (const node of sNodes) {
        node.vx += (centerX - node.x) * centerGravity;
        node.vy += (centerY - node.y) * centerGravity;
      }

      // Apply velocities with damping
      for (const node of sNodes) {
        node.vx *= damping;
        node.vy *= damping;
        node.x += node.vx;
        node.y += node.vy;
        // Keep nodes within bounds
        node.x = Math.max(40, Math.min(width - 40, node.x));
        node.y = Math.max(40, Math.min(height - 40, node.y));
      }
    }

    setSimNodes([...sNodes]);
    setSimLinks(sLinks);
  }, [rawNodes, rawLinks]);

  const statusClass = (status: string) => {
    const s = status.toLowerCase();
    if (s === 'online') return styles.statusOnline;
    if (s === 'offline') return styles.statusOffline;
    return styles.statusUnknown;
  };

  const handleNodeClick = useCallback((node: SimNode, e: React.MouseEvent) => {
    setTooltip(prev => prev?.node.id === node.id ? null : { node, x: e.clientX, y: e.clientY });
  }, []);

  if (simNodes.length === 0) return null;

  return (
    <div className={styles.svgWrap} onClick={() => setTooltip(null)}>
      <svg ref={svgRef} viewBox="0 0 800 600">
        {/* Links */}
        {simLinks.map((link, i) => (
          <line
            key={i}
            x1={simNodes[link.source].x}
            y1={simNodes[link.source].y}
            x2={simNodes[link.target].x}
            y2={simNodes[link.target].y}
            className={styles.link}
          />
        ))}
        {/* Nodes */}
        {simNodes.map((node) => (
          <g key={node.id} onClick={(e) => { e.stopPropagation(); handleNodeClick(node, e); }}>
            <circle
              cx={node.x}
              cy={node.y}
              r={18}
              className={`${styles.nodeCircle} ${statusClass(node.status)}`}
            />
            <text
              x={node.x}
              y={node.y + 30}
              className={styles.nodeLabel}
            >
              {node.name}
            </text>
          </g>
        ))}
      </svg>

      {tooltip && (
        <div className={styles.tooltip} style={{ left: tooltip.x + 12, top: tooltip.y - 10, position: 'fixed' }}>
          <span className={styles.tooltipName}>{tooltip.node.name}</span>
          <span className={styles.tooltipMeta}>{tooltip.node.host}</span>
          <span className={styles.tooltipMeta}>Type: {tooltip.node.deviceType}</span>
          <span className={styles.tooltipMeta}>Status: {tooltip.node.status}</span>
          {tooltip.node.model && <span className={styles.tooltipMeta}>Model: {tooltip.node.model}</span>}
        </div>
      )}
    </div>
  );
}
