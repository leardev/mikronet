import { useCallback, useMemo, useRef, useState } from 'react';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import {
  ReactFlow,
  Controls,
  Handle,
  Position,
  BaseEdge,
  useInternalNode,
  useNodesState,
  type Node,
  type Edge,
  type NodeProps,
  type EdgeProps,
  type InternalNode,
  type ReactFlowInstance,
  type NodeMouseHandler,
} from '@xyflow/react';
import '@xyflow/react/dist/style.css';
import ELK, { type ElkNode, type ElkExtendedEdge } from 'elkjs/lib/elk.bundled.js';
import { api, type TopologyDto, type TopologyNodeDto, type TopologyLinkDto } from '../api';
import { SkeletonChart, EmptyState, SegmentedControl, LoadError } from '../components/ui';
import { useIsMobile } from '../hooks/useIsMobile';
import { MdiIcon } from '../components/MdiIcon';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { getIconPath } from '../components/DeviceIcon';
import { useClientDirectory, clientIconFor, type ClientDirectory } from '../components/ClientIcon';
import { mdiLan } from '@mdi/js';
import { deviceTypeIconPath, tierForType, formatDeviceType } from '../deviceTypes';
import styles from './TopologyPage.module.css';

const INTERNET_ID = 'ffffffff-ffff-ffff-ffff-ffffffffffff';
/** Long client names (e.g. appliance serial hostnames) are cut here; the full name shows on hover. */
const CLIENT_LABEL_MAX = 20;
/** Below this the labels stop being readable, so fit-to-view zooms out no further. */
const MIN_FIT_ZOOM = 0.75;
const MAX_FIT_ZOOM = 1.2;
const RADIUS = { infra: 24, client: 16 };
const CLUSTER_PAD = 12;
const CLUSTER_HEADER = 40;
const CLUSTER_VLAN_LINE = 16;
const SECTION_LABEL_H = 18;
const CLIENT_CELL_H = 60;

const ELK_OPTIONS = {
  'elk.algorithm': 'layered',
  'elk.direction': 'DOWN',
  'elk.layered.spacing.nodeNodeBetweenLayers': '80',
  'elk.spacing.nodeNode': '40',
  'elk.spacing.componentComponent': '80',
  'elk.layered.nodePlacement.strategy': 'BRANDES_KOEPF',
  'elk.layered.nodePlacement.bk.fixedAlignment': 'BALANCED',
  'elk.layered.considerModelOrder.strategy': 'NODES_AND_EDGES',
};

const elk = new ELK();

type DeviceData = { device: TopologyNodeDto; radius: number; vlan: string | null };
type DeviceNode = Node<DeviceData, 'device'>;
type ClusterData = { count: number; noun: string[]; port: string; vlans: string | null; sections: { label: string; y: number }[] };
type ClusterNode = Node<ClusterData, 'clients'>;
type TopoNode = DeviceNode | ClusterNode;
type LinkData = { localInterface: string; remoteInterface: string | null; toClients: boolean; vlans: string | null; vpn: boolean; redundant?: boolean };
type LinkEdge = Edge<LinkData, 'link'>;
type TopologyGraphModel = { nodes: TopoNode[]; edges: LinkEdge[] };
type LinkMeta = { localInterface: string; remoteInterface: string | null; tagged: number[]; untagged: number[]; vpn: boolean };

function nodeLabel(n: { name: string; deviceType: string }): string {
  return n.deviceType === 'Client' && n.name.length > CLIENT_LABEL_MAX ? `${n.name.slice(0, CLIENT_LABEL_MAX - 1)}…` : n.name;
}

/** "150 (iot)" from VLAN 150 named "vlan150-iot". */
function vlanLabel(id: number, names: Map<number, string>): string {
  const short = names.get(id)?.replace(/^vlan\d*[-_]?/i, '');
  return short ? `${id} (${short})` : `${id}`;
}

function portVlansText(meta: LinkMeta | undefined, names: Map<number, string>): string | null {
  if (!meta || (meta.tagged.length === 0 && meta.untagged.length === 0)) return null;
  const lines = [];
  if (meta.untagged.length) lines.push(`Untagged: ${meta.untagged.map(id => vlanLabel(id, names)).join(', ')}`);
  if (meta.tagged.length) lines.push(`Tagged: ${meta.tagged.map(id => vlanLabel(id, names)).join(', ')}`);
  return lines.join('\n');
}

function deviceIcon(n: TopologyNodeDto, clients: ClientDirectory) {
  if (n.deviceType === 'Client') {
    return getIconPath(clientIconFor({ ip: n.host, hostname: n.name, vendor: n.macVendor, icon: n.icon }, clients));
  }
  return deviceTypeIconPath(n.deviceType);
}

/** How long until the next device poll has re-read the router after a refresh-config request. */
const CONFIG_REREAD_MS = 7_000;

export function TopologyPage() {
  const queryClient = useQueryClient();
  // The backend keeps VLANs, interfaces and neighbors cached for up to minutes; Refresh makes the
  // next poll re-read them, then fetches the topology again once that poll has run.
  const refreshDeviceConfig = useCallback(() => {
    api.refreshDeviceConfig()
      .then(() => setTimeout(() => queryClient.invalidateQueries({ queryKey: ['topology'] }), CONFIG_REREAD_MS))
      .catch(() => { /* the immediate refetch still runs */ });
  }, [queryClient]);
  const { data, isLoading, dataUpdatedAt, error, refetch } = useQuery({
    queryKey: ['topology'],
    queryFn: async () => {
      const dto = await api.getTopology();
      return { nodeCount: dto.nodes.length, dto, graph: await buildGraph(dto) };
    },
  });
  // Phones start with the device list: the graph's labels are too small to read at that width
  const isMobile = useIsMobile();
  const [mobileView, setMobileView] = useState<'list' | 'graph'>('list');
  const showList = isMobile && mobileView === 'list';

  return (
    <div className={styles.page}>
      <PageHeader title="Topology" icon={mdiLan} subtitle="Physical links, VLANs and attached clients">
        {isMobile && data && data.nodeCount > 0 && (
          <SegmentedControl
            aria-label="View"
            value={mobileView}
            onChange={setMobileView}
            options={[{ value: 'list', label: 'List' }, { value: 'graph', label: 'Graph' }]}
          />
        )}
        {data && data.nodeCount > 0 && !showList && (
          <div className={styles.legend}>
            <span className={styles.legendItem}><span className={`${styles.legendDot} ${styles.statusOnline}`} /> Online</span>
            <span className={styles.legendItem}><span className={`${styles.legendDot} ${styles.statusOffline}`} /> Offline</span>
            <span className={styles.legendItem} title="Reachable but not polled, e.g. a changed certificate"><span className={`${styles.legendDot} ${styles.statusError}`} /> Error</span>
            <span className={styles.legendItem}><span className={`${styles.legendDot} ${styles.statusUnknown}`} /> Unknown</span>
            <span className={styles.legendItem}><span className={`${styles.legendDot} ${styles.discoveredDot}`} /> Discovered</span>
            <span className={styles.legendItem}><span className={`${styles.legendDot} ${styles.clientDot}`} /> Client</span>
          </div>
        )}
        <RefreshButton queryKeys={['topology']} onRefresh={refreshDeviceConfig} />
      </PageHeader>
      {isLoading ? (
        <div className={`${styles.flowWrap} ${styles.flowLoading}`}><SkeletonChart height="100%" /></div>
      ) : error && !data ? (
        <LoadError what="the topology" error={error} onRetry={() => void refetch()} />
      ) : !data || data.nodeCount === 0 ? (
        <EmptyState icon={<MdiIcon path={mdiLan} size={32} />} title="No topology data" description="Add devices to see the network topology." />
      ) : showList ? (
        <TopologyTree dto={data.dto} />
      ) : (
        // A refetch brings a fresh layout, which discards dragged positions
        <TopologyGraph key={dataUpdatedAt} graph={data.graph} />
      )}
    </div>
  );
}

/* ── Mobile list: the same spanning tree as an indented list, clients grouped per port ── */
function TopologyTree({ dto }: { dto: TopologyDto }) {
  const { childrenOf, linkMeta, roots } = useMemo(() => {
    const { parentOf, linkMeta } = assignParents(dto.nodes, dto.links);
    const childrenOf = new Map<string, TopologyNodeDto[]>();
    for (const n of dto.nodes) {
      const parent = parentOf.get(n.id);
      if (!parent) continue;
      if (!childrenOf.has(parent)) childrenOf.set(parent, []);
      childrenOf.get(parent)!.push(n);
    }
    const roots = dto.nodes
      .filter(n => !parentOf.has(n.id))
      .sort((a, b) => tierForType(a.deviceType) - tierForType(b.deviceType) || a.name.localeCompare(b.name));
    return { childrenOf, linkMeta, roots };
  }, [dto]);

  const vlanNames = useMemo(() => new Map((dto.vlans ?? []).map(v => [v.id, v.name])), [dto]);
  const infraRoots = roots.filter(n => n.deviceType !== 'Client');
  const strayClients = roots.filter(n => n.deviceType === 'Client');

  return (
    <div className={styles.treeCard}>
      <ul className={styles.tree}>
        {infraRoots.map(n => (
          <TreeBranch key={n.id} node={n} via={null} childrenOf={childrenOf} linkMeta={linkMeta} vlanNames={vlanNames} />
        ))}
        {strayClients.length > 0 && (
          <li><ClientGroup port="Not linked to a device" clients={strayClients} /></li>
        )}
      </ul>
    </div>
  );
}

function TreeBranch({ node, via, childrenOf, linkMeta, vlanNames }: {
  node: TopologyNodeDto;
  /** Port on the parent this device hangs off */
  via: string | null;
  childrenOf: Map<string, TopologyNodeDto[]>;
  linkMeta: Map<string, LinkMeta>;
  vlanNames: Map<number, string>;
}) {
  const clientsDir = useClientDirectory();
  const children = childrenOf.get(node.id) ?? [];
  const infra = children
    .filter(c => c.deviceType !== 'Client')
    .sort((a, b) => tierForType(a.deviceType) - tierForType(b.deviceType) || a.name.localeCompare(b.name));
  const groups = new Map<string, TopologyNodeDto[]>();
  for (const c of children) {
    if (c.deviceType !== 'Client') continue;
    const port = linkMeta.get(`${node.id}-${c.id}`)?.localInterface || '';
    if (!groups.has(port)) groups.set(port, []);
    groups.get(port)!.push(c);
  }
  const isInternet = node.id === INTERNET_ID;
  const status = node.status.toLowerCase();
  const dotCls = isInternet ? styles.internetNode
    : node.isDiscovered ? styles.discoveredDot
    : status === 'online' ? styles.statusOnline
    : status === 'offline' ? styles.statusOffline
    : status === 'error' ? styles.statusError
    : styles.statusUnknown;
  const vlan = node.vlanId != null ? `VLAN ${vlanLabel(node.vlanId, vlanNames)}` : null;
  const facts = [isInternet ? null : node.host, via ? `via ${via}` : null, vlan, node.isDiscovered ? 'Discovered' : null].filter(Boolean);

  return (
    <li>
      <div className={styles.treeRow}>
        <span className={`${styles.legendDot} ${dotCls}`} aria-label={isInternet ? undefined : node.status} />
        <MdiIcon path={deviceIcon(node, clientsDir)} size={18} className={styles.treeIcon} />
        <span className={styles.treeText}>
          <span className={styles.treeName}>{node.name}</span>
          {facts.length > 0 && <span className={styles.treeMeta}>{facts.join(' · ')}</span>}
        </span>
        {!isInternet && !node.isDiscovered && node.deviceType !== 'Client' && (
          <span className={styles.treeType}>{formatDeviceType(node.deviceType)}</span>
        )}
      </div>
      {(infra.length > 0 || groups.size > 0) && (
        <ul className={styles.tree}>
          {infra.map(c => (
            <TreeBranch
              key={c.id}
              node={c}
              via={linkMeta.get(`${node.id}-${c.id}`)?.localInterface || null}
              childrenOf={childrenOf}
              linkMeta={linkMeta}
              vlanNames={vlanNames}
            />
          ))}
          {[...groups.entries()].sort(([a], [b]) => a.localeCompare(b)).map(([port, clients]) => (
            <li key={port}><ClientGroup port={port || 'Clients'} clients={clients} /></li>
          ))}
        </ul>
      )}
    </li>
  );
}

/** The clients behind one port, collapsed to a count until opened. */
function ClientGroup({ port, clients }: { port: string; clients: TopologyNodeDto[] }) {
  const clientsDir = useClientDirectory();
  const sorted = [...clients].sort((a, b) => a.name.localeCompare(b.name));
  return (
    <details className={styles.clientGroup}>
      <summary className={styles.clientGroupSummary}>
        <span className={styles.clientGroupPort}>{port}</span>
        <span className={styles.treeMeta}>{clients.length} {clients.length === 1 ? 'client' : 'clients'}</span>
      </summary>
      <ul className={styles.clientGroupList}>
        {sorted.map(c => (
          <li key={c.id} className={styles.clientGroupItem}>
            <MdiIcon path={deviceIcon(c, clientsDir)} size={15} className={styles.treeIcon} />
            <span className={styles.treeName}>{c.name}</span>
            {c.host && <span className={styles.treeMeta}>{c.host}</span>}
          </li>
        ))}
      </ul>
    </details>
  );
}

/* ── Spanning tree: Internet → routers → switches → leaves → clients ── */
function assignParents(nodes: TopologyNodeDto[], links: TopologyLinkDto[]) {
  const adj = new Map<string, Set<string>>();
  const linkMeta = new Map<string, LinkMeta>();
  for (const link of links) {
    const target = link.effectiveTargetId ?? link.targetDeviceId;
    if (!target) continue;
    if (!adj.has(link.sourceDeviceId)) adj.set(link.sourceDeviceId, new Set());
    if (!adj.has(target)) adj.set(target, new Set());
    adj.get(link.sourceDeviceId)!.add(target);
    adj.get(target)!.add(link.sourceDeviceId);
    const tagged = link.taggedVlans ?? [];
    const untagged = link.untaggedVlans ?? [];
    linkMeta.set(`${link.sourceDeviceId}-${target}`, { localInterface: link.localInterface, remoteInterface: link.remoteInterface, tagged, untagged, vpn: link.isVpn });
    // The reverse direction only knows the far port; its VLANs come from the far device's own link, if any
    if (!linkMeta.has(`${target}-${link.sourceDeviceId}`)) {
      linkMeta.set(`${target}-${link.sourceDeviceId}`, { localInterface: link.remoteInterface ?? '', remoteInterface: link.localInterface, tagged: [], untagged: [], vpn: link.isVpn });
    }
  }

  const tierOf = new Map(nodes.map(n => [n.id, tierForType(n.deviceType)]));
  const ordered = [...nodes].sort((a, b) => tierOf.get(a.id)! - tierOf.get(b.id)!);
  const parentOf = new Map<string, string>();
  const assigned = new Set<string>();

  if (tierOf.has(INTERNET_ID)) {
    assigned.add(INTERNET_ID);
    for (const n of ordered) {
      if (n.deviceType === 'RouterOsRouter') {
        parentOf.set(n.id, INTERNET_ID);
        assigned.add(n.id);
      }
    }
  }

  for (const tier of [1, 2, 3]) {
    for (const n of ordered) {
      if (tierOf.get(n.id) !== tier || !assigned.has(n.id)) continue;
      for (const neighborId of adj.get(n.id) ?? []) {
        const neighborTier = tierOf.get(neighborId);
        if (neighborTier === undefined) continue;
        if (!assigned.has(neighborId)) {
          parentOf.set(neighborId, n.id);
          assigned.add(neighborId);
        } else if (neighborTier === 4) {
          // Clients move to the most downstream device that sees them
          const current = parentOf.get(neighborId);
          if (current && tier > tierOf.get(current)!) parentOf.set(neighborId, n.id);
        }
      }
    }
  }

  const firstRouter = ordered.find(n => tierOf.get(n.id) === 1);
  for (const n of ordered) {
    if (!assigned.has(n.id) && n.id !== INTERNET_ID && firstRouter && n.id !== firstRouter.id) {
      parentOf.set(n.id, firstRouter.id);
    }
  }

  return { parentOf, linkMeta };
}

/** Footprint of a node: its circle plus the label(s) underneath. */
function deviceSize(n: TopologyNodeDto) {
  const isClient = n.deviceType === 'Client';
  const radius = isClient ? RADIUS.client : RADIUS.infra;
  const showHost = !isClient && n.id !== INTERNET_ID && !!n.host;
  const labelW = Math.max(nodeLabel(n).length * (isClient ? 6 : 7), showHost ? n.host.length * 6 : 0);
  return {
    radius,
    width: Math.ceil(Math.max(radius * 2, labelW) + 8),
    height: radius * 2 + (showHost ? 32 : 20),
  };
}

/* ── Build React Flow nodes/edges and lay out infrastructure + client clusters with ELK ── */
async function buildGraph({ nodes, links, vlans }: TopologyDto): Promise<TopologyGraphModel> {
  const { parentOf, linkMeta } = assignParents(nodes, links);
  const vlanNames = new Map((vlans ?? []).map(v => [v.id, v.name]));
  const infra = nodes.filter(n => n.deviceType !== 'Client');
  const infraIds = new Set(infra.map(n => n.id));
  const nodeById = new Map(nodes.map(n => [n.id, n]));
  const deviceData = (n: TopologyNodeDto, radius: number): DeviceData =>
    ({ device: n, radius, vlan: n.vlanId != null ? vlanLabel(n.vlanId, vlanNames) : null });

  // One box per bridge port, so the clients behind e.g. a hypervisor uplink stay together
  const clientGroups = new Map<string, { parent: string; port: string; clients: TopologyNodeDto[] }>();
  for (const n of nodes) {
    if (n.deviceType !== 'Client') continue;
    const parent = parentOf.get(n.id) ?? '';
    const port = linkMeta.get(`${parent}-${n.id}`)?.localInterface ?? '';
    const key = `${parent}|${port}`;
    if (!clientGroups.has(key)) clientGroups.set(key, { parent, port, clients: [] });
    clientGroups.get(key)!.clients.push(n);
  }

  const topLevel: TopoNode[] = [];
  const clientNodes: DeviceNode[] = [];
  const edges: LinkEdge[] = [];
  const elkChildren: ElkNode[] = [];
  const elkEdges: ElkExtendedEdge[] = [];

  const addTreeEdge = (source: string, target: string, meta: LinkMeta | undefined, toClients: boolean) => {
    const id = `${source}->${target}`;
    edges.push({
      id, source, target, type: 'link',
      data: {
        // The client box header already names the port
        localInterface: toClients ? '' : meta?.localInterface ?? '',
        remoteInterface: toClients ? null : meta?.remoteInterface ?? null,
        toClients,
        vlans: portVlansText(meta, vlanNames),
        vpn: meta?.vpn ?? false,
      },
    });
    elkEdges.push({ id, sources: [source], targets: [target] });
  };

  for (const n of infra) {
    const size = deviceSize(n);
    elkChildren.push({ id: n.id, width: size.width, height: size.height });
    topLevel.push({
      id: n.id, type: 'device', position: { x: 0, y: 0 },
      width: size.width, height: size.height,
      data: deviceData(n, size.radius),
    });
    const parent = parentOf.get(n.id);
    if (parent && infraIds.has(parent)) addTreeEdge(parent, n.id, linkMeta.get(`${parent}-${n.id}`), false);
  }

  // Clients sit in a grid box under their parent, laid out by ELK as a single node
  for (const { parent, port, clients } of clientGroups.values()) {
    clients.sort((a, b) => a.name.localeCompare(b.name));
    const clusterId = `clients:${parent}:${port}`;
    // A port mixing VLANs (e.g. a hypervisor trunk) gets one section per VLAN
    const byVlan = new Map<number | null, TopologyNodeDto[]>();
    for (const c of clients) {
      const key = c.vlanId ?? null;
      if (!byVlan.has(key)) byVlan.set(key, []);
      byVlan.get(key)!.push(c);
    }
    const sections = [...byVlan.entries()].sort(([a], [b]) => (a ?? Infinity) - (b ?? Infinity));
    const sectioned = sections.length > 1;
    const vlansText = !sectioned && sections[0][0] != null ? `VLAN ${vlanLabel(sections[0][0], vlanNames)}` : null;
    const noun = nodeById.get(parent)?.deviceType === 'Hypervisor' ? ['VM', 'VMs'] : ['client', 'clients'];

    const cellW = Math.max(...clients.map(c => deviceSize(c).width)) + 8;
    const cols = Math.min(
      Math.max(...sections.map(([, members]) => members.length)),
      Math.max(2, Math.ceil(Math.sqrt(clients.length))),
    );
    const sectionLabels: { label: string; y: number }[] = [];
    let y = vlansText ? CLUSTER_HEADER : CLUSTER_HEADER - CLUSTER_VLAN_LINE;
    for (const [vlanId, members] of sections) {
      if (sectioned) {
        sectionLabels.push({ label: vlanId == null ? 'No VLAN' : `VLAN ${vlanLabel(vlanId, vlanNames)}`, y });
        y += SECTION_LABEL_H;
      }
      members.forEach((c, i) => {
        const size = deviceSize(c);
        clientNodes.push({
          id: c.id, type: 'device', parentId: clusterId, extent: 'parent',
          position: { x: CLUSTER_PAD + (i % cols) * cellW + (cellW - size.width) / 2, y: y + Math.floor(i / cols) * CLIENT_CELL_H },
          width: size.width, height: size.height,
          data: deviceData(c, size.radius),
        });
      });
      y += Math.ceil(members.length / cols) * CLIENT_CELL_H;
    }
    const widestText = Math.max(port.length * 7 + 60, ...sectionLabels.map(s => s.label.length * 6 + CLUSTER_PAD * 2));
    const width = Math.max(cols * cellW + CLUSTER_PAD * 2, widestText);
    const height = y + CLUSTER_PAD;

    elkChildren.push({ id: clusterId, width, height });
    topLevel.push({
      id: clusterId, type: 'clients', position: { x: 0, y: 0 }, width, height,
      data: { count: clients.length, noun, port, vlans: vlansText, sections: sectionLabels },
    });
    if (infraIds.has(parent)) addTreeEdge(parent, clusterId, linkMeta.get(`${parent}-${clients[0].id}`), true);
  }

  // Redundant LLDP/CDP links between infrastructure are drawn but don't drive the layout
  const seen = new Set(edges.map(e => [e.source, e.target].sort().join('|')));
  for (const link of links) {
    const target = link.effectiveTargetId ?? link.targetDeviceId;
    if (!target || target === link.sourceDeviceId || !infraIds.has(link.sourceDeviceId) || !infraIds.has(target)) continue;
    const key = [link.sourceDeviceId, target].sort().join('|');
    if (seen.has(key)) continue;
    seen.add(key);
    edges.push({
      id: `lldp:${key}`, source: link.sourceDeviceId, target, type: 'link',
      data: {
        localInterface: link.localInterface,
        remoteInterface: link.remoteInterface,
        toClients: false,
        vlans: portVlansText(linkMeta.get(`${link.sourceDeviceId}-${target}`), vlanNames),
        vpn: link.isVpn,
        // A second path between devices: drawn faintly, so the tree reads first
        redundant: true,
      },
    });
  }

  const laid = await elk.layout({ id: 'root', layoutOptions: ELK_OPTIONS, children: elkChildren, edges: elkEdges });
  const positions = new Map((laid.children ?? []).map(c => [c.id, { x: c.x ?? 0, y: c.y ?? 0 }]));
  for (const n of topLevel) n.position = positions.get(n.id) ?? n.position;

  // React Flow requires parents before their children
  return { nodes: [...topLevel, ...clientNodes], edges };
}

/* ── Node and edge renderers ── */
function DeviceNodeView({ data }: NodeProps<DeviceNode>) {
  const { device, radius } = data;
  const clients = useClientDirectory();
  const isInternet = device.id === INTERNET_ID;
  const isClient = device.deviceType === 'Client';
  const status = device.status.toLowerCase();
  const circleCls = isInternet ? styles.internetNode
    : isClient ? styles.clientNode
    : device.isDiscovered ? styles.discoveredNode
    : status === 'online' ? styles.statusOnline
    : status === 'offline' ? styles.statusOffline
    : status === 'error' ? styles.statusError
    : styles.statusUnknown;

  return (
    <div className={styles.node} title={device.host ? `${device.name} · ${device.host}` : device.name}>
      <Handle type="target" position={Position.Top} className={styles.handle} isConnectable={false} />
      <div className={`${styles.nodeCircle} ${circleCls}`} style={{ width: radius * 2, height: radius * 2 }}>
        <MdiIcon
          path={deviceIcon(device, clients)}
          size={isClient ? 14 : 18}
          className={isClient ? styles.clientIcon : styles.nodeIcon}
        />
      </div>
      <span className={isClient ? styles.clientLabel : styles.nodeLabel}>{nodeLabel(device)}</span>
      {device.host && !isInternet && !isClient && <span className={styles.nodeHost}>{device.host}</span>}
      <Handle type="source" position={Position.Bottom} className={styles.handle} isConnectable={false} />
    </div>
  );
}

function ClientClusterView({ data }: NodeProps<ClusterNode>) {
  const count = `${data.count} ${data.count === 1 ? data.noun[0] : data.noun[1]}`;
  return (
    <div className={styles.cluster}>
      <Handle type="target" position={Position.Top} className={styles.handle} isConnectable={false} />
      <div className={styles.clusterHeader}>
        <span className={styles.clusterPort}>{data.port || count}</span>
        {data.port && <span className={styles.clusterCount}>{count}</span>}
      </div>
      {data.vlans && <div className={styles.clusterVlans}>{data.vlans}</div>}
      {data.sections.map(s => (
        <div key={s.label} className={styles.clusterSection} style={{ top: s.y }}>{s.label}</div>
      ))}
    </div>
  );
}

/** Where an edge attaches: the centre of a device's circle, or the top centre of a client cluster. */
function anchor(n: InternalNode<TopoNode>) {
  const { x, y } = n.internals.positionAbsolute;
  const width = n.measured.width ?? n.width ?? 0;
  if (n.type === 'clients') return { x: x + width / 2, y, r: 0 };
  const r = (n.data as DeviceData).radius;
  return { x: x + width / 2, y: y + r, r };
}

function LinkEdgeView({ id, source, target, data }: EdgeProps<LinkEdge>) {
  const sourceNode = useInternalNode<TopoNode>(source);
  const targetNode = useInternalNode<TopoNode>(target);
  if (!sourceNode || !targetNode || !data) return null;

  const a = anchor(sourceNode);
  const b = anchor(targetNode);
  const len = Math.hypot(b.x - a.x, b.y - a.y) || 1;
  const ux = (b.x - a.x) / len;
  const uy = (b.y - a.y) / len;
  const sx = a.x + ux * a.r, sy = a.y + uy * a.r;
  const tx = b.x - ux * b.r, ty = b.y - uy * b.r;
  const at = (f: number) => ({ x: sx + (tx - sx) * f, y: sy + (ty - sy) * f });
  const local = at(0.2);
  const remote = at(0.8);
  const middle = at(0.5);
  const path = `M${sx},${sy}L${tx},${ty}`;
  const hover = [
    data.vpn ? 'VPN (WireGuard)' : null,
    data.redundant ? 'Redundant link (not part of the tree)' : null,
    data.localInterface && data.remoteInterface ? `${data.localInterface} ↔ ${data.remoteInterface}` : data.localInterface,
    data.vlans,
  ].filter(Boolean).join('\n');
  const lineCls = data.vpn ? styles.vpnLink : data.toClients ? styles.clientLink : data.redundant ? styles.redundantLink : styles.link;

  return (
    <>
      <BaseEdge id={id} path={path} className={lineCls} />
      {hover && (
        <path d={path} className={styles.linkHover}>
          <title>{hover}</title>
        </path>
      )}
      {data.vpn && (
        <text x={middle.x} y={middle.y - 6} className={styles.vpnLabel}>VPN</text>
      )}
      {data.localInterface && (
        <text x={local.x + 6} y={local.y - 4} className={styles.linkLabel}>{data.localInterface}</text>
      )}
      {data.remoteInterface && (
        <text x={remote.x + 6} y={remote.y + 4} className={styles.linkLabel}>{data.remoteInterface}</text>
      )}
    </>
  );
}

const nodeTypes = { device: DeviceNodeView, clients: ClientClusterView };
const edgeTypes = { link: LinkEdgeView };

/* ── Main graph component ── */
function TopologyGraph({ graph }: { graph: TopologyGraphModel }) {
  const [nodes, , onNodesChange] = useNodesState<TopoNode>(graph.nodes);
  const [tooltip, setTooltip] = useState<{ device: TopologyNodeDto; vlan: string | null; x: number; y: number } | null>(null);
  const wrapRef = useRef<HTMLDivElement>(null);

  // Frame everything; if that would shrink below a readable zoom, centre on the infrastructure instead
  const handleInit = useCallback((flow: ReactFlowInstance<TopoNode, LinkEdge>) => {
    const wrap = wrapRef.current;
    if (!wrap) return;
    const topLevel = flow.getNodes().filter(n => !n.parentId);
    const bounds = flow.getNodesBounds(topLevel);
    const fitsReadably = Math.min(wrap.clientWidth / bounds.width, wrap.clientHeight / bounds.height) >= MIN_FIT_ZOOM;
    void flow.fitView({
      padding: 0.05,
      minZoom: MIN_FIT_ZOOM,
      maxZoom: MAX_FIT_ZOOM,
      nodes: fitsReadably ? undefined : topLevel.filter(n => n.type === 'device'),
    });
  }, []);

  const handleNodeClick: NodeMouseHandler<TopoNode> = useCallback((event, node) => {
    if (node.type !== 'device') return;
    setTooltip(prev => prev?.device.id === node.id ? null : { device: node.data.device, vlan: node.data.vlan, x: event.clientX, y: event.clientY });
  }, []);

  const closeTooltip = useCallback(() => setTooltip(null), []);

  return (
    <div ref={wrapRef} className={styles.flowWrap}>
      <ReactFlow<TopoNode, LinkEdge>
        className={styles.flow}
        nodes={nodes}
        edges={graph.edges}
        onNodesChange={onNodesChange}
        nodeTypes={nodeTypes}
        edgeTypes={edgeTypes}
        onInit={handleInit}
        onNodeClick={handleNodeClick}
        onPaneClick={closeTooltip}
        onMoveStart={closeTooltip}
        onNodeDragStart={closeTooltip}
        nodesConnectable={false}
        elementsSelectable={false}
        minZoom={0.1}
        maxZoom={5}
      >
        <Controls showInteractive={false} />
      </ReactFlow>

      {tooltip && (
        <div className={styles.tooltip} style={{ left: tooltip.x + 12, top: tooltip.y - 10 }}>
          <span className={styles.tooltipName}>{tooltip.device.name}</span>
          {tooltip.device.host && <span className={styles.tooltipMeta}>{tooltip.device.host}</span>}
          <span className={styles.tooltipMeta}>Type: {formatDeviceType(tooltip.device.deviceType)}</span>
          <span className={styles.tooltipMeta}>Status: {tooltip.device.status}</span>
          {tooltip.vlan && <span className={styles.tooltipMeta}>VLAN: {tooltip.vlan}</span>}
          {tooltip.device.model && <span className={styles.tooltipMeta}>Model: {tooltip.device.model}</span>}
          {tooltip.device.isDiscovered && <span className={styles.tooltipDiscovered}>Discovered via LLDP/CDP</span>}
        </div>
      )}
    </div>
  );
}
