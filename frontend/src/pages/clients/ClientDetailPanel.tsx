import { useState, useMemo, useEffect } from 'react';
import { useQuery, useMutation, keepPreviousData } from '@tanstack/react-query';
import { api, errorMessage, type ClientDto, type ClientUpdateDto, type TrafficDestinationDto } from '../../api';
import { Button, SourceBadge, Skeleton, Tabs, LiveNumber, LoadError, Toggle } from '../../components/ui';
import { PortProtocolBadge } from '../../components/PortProtocolBadge';
import { DeviceIcon, ALL_ICONS, deviceTypeLabel } from '../../components/DeviceIcon';
import { ClientIcon } from '../../components/ClientIcon';
import { destinationLabel, splitByDirection, formatBytes, formatBitsPerSec, formatDurationBetween, formatRelative, formatUptime, formatShare, formatWindow } from '../../utils';
import { MdiIcon } from '../../components/MdiIcon';
import { mdiArrowDown, mdiArrowUp, mdiClock, mdiPulse, mdiEarth, mdiHistory } from '@mdi/js';
import { AppIcon, DestinationIcon, AsnIcon } from '../../components/AppIcons';
import { formatTimeRange, pollIntervalFor } from '../../components/TimeRangeSelector';
import { DetailPanel } from '../../components/DetailPanel';
import { ClientTrafficGraph } from '../../components/ClientTrafficGraph';
import { ClientTimeline, type TimeWindow } from '../../components/ClientTimeline';
import { useUrlState } from '../../hooks/useUrlState';
import { useAuth } from '../../hooks/useAuth';
import { useToast } from '../../hooks/useToast';
import { getDomainCategory } from '../../domainCategories';
import styles from '../ClientsPage.module.css';
import { VendorLabel } from './VendorLabel';
import { displaySource, macTail, getExperience, formatWifiTech, formatChannel, isWirelessClient, getConnectionLabel } from './clientFormat';

/** Live-updating relative time — ticks every second for recent, slows for older timestamps */
function LiveTimeAgo({ dateStr }: { dateStr: string }) {
  const [, setTick] = useState(0);
  useEffect(() => {
    const ms = Date.now() - new Date(dateStr).getTime();
    // Tick every 1s for <60s, every 10s for <10m, every 30s for <1h, every 60s otherwise
    const interval = ms < 60_000 ? 1_000 : ms < 600_000 ? 10_000 : ms < 3_600_000 ? 30_000 : 60_000;
    const id = setInterval(() => setTick(t => t + 1), interval);
    return () => clearInterval(id);
  }, [dateStr]);
  return <>{formatRelative(dateStr)}</>;
}

type DetailTab = 'overview' | 'traffic' | 'destinations' | 'sessions';

function TrafficServiceCardSkeletons({ count }: { count: number }) {
  return (
    <div className={styles.trafficServiceGrid}>
      {Array.from({ length: count }, (_, i) => (
        <div key={i} className={styles.trafficServiceCard}>
          <div className={styles.trafficServiceHeader}>
            <div className={styles.trafficServiceIdentity}>
              <Skeleton width={16} height={16} />
              <div className={styles.trafficServiceTitleWrap}>
                <Skeleton width={90} height={12} />
                <Skeleton width={70} height={9} style={{ marginTop: 4 }} />
              </div>
            </div>
            <div className={styles.trafficServiceStats}>
              <Skeleton width={52} height={12} />
            </div>
          </div>
          <div className={styles.destListCompact}>
            {Array.from({ length: 2 }, (_, j) => (
              <div key={j} className={styles.destRowCompact}>
                <Skeleton width="55%" height={11} />
                <Skeleton width={70} height={11} />
              </div>
            ))}
          </div>
        </div>
      ))}
    </div>
  );
}

function DestCardSkeletons({ count }: { count: number }) {
  return (
    <div className={styles.destCards}>
      {Array.from({ length: count }, (_, i) => (
        <div key={i} className={styles.destCard}>
          <div className={styles.destCardHeader}>
            <Skeleton width={16} height={16} />
            <Skeleton width={16} height={16} />
            <div className={styles.destCardName}>
              <Skeleton width="70%" height={12} />
              <Skeleton width="45%" height={9} style={{ marginTop: 4 }} />
            </div>
            <Skeleton width={52} height={12} />
          </div>
          <div className={styles.destCardBar}>
            <Skeleton width="100%" height={4} />
          </div>
          <div className={styles.destCardMetaRow}>
            <Skeleton width={64} height={14} />
            <Skeleton width={80} height={14} />
          </div>
        </div>
      ))}
    </div>
  );
}

export function ClientDetailPanel({ client, onClose, onSaved, hours, externalOnly, expanded, onToggleExpand }: { client: ClientDto; onClose: () => void; onSaved: () => void; hours: number; externalOnly: boolean; expanded: boolean; onToggleExpand: () => void }) {
  const name = client.displayName || client.hostname || client.macAddress;
  const macTailValue = macTail(client.macAddress);
  const isAdmin = useAuth().role === 'admin';
  const [editName, setEditName] = useState(client.displayName ?? '');
  // "unknown" is the automatic guess; only an admin's own pick is preselected
  const [editIcon, setEditIcon] = useState(client.iconSource === 'manual' ? client.icon : 'unknown');
  const [editPresence, setEditPresence] = useState(client.trackPresence);
  const [editPerson, setEditPerson] = useState(client.person ?? '');
  const [activeTab, setActiveTab] = useUrlState<DetailTab>('tab', 'overview');

  const toast = useToast();
  const updateMut = useMutation({
    mutationFn: (dto: ClientUpdateDto) => api.updateClient(client.id, dto),
    onSuccess: onSaved,
    onError: (e) => toast.error(`Couldn't save the client: ${errorMessage(e)}`),
  });

  // Window picked on the timeline; it belongs to the range it was picked in, so changing the range returns to live
  const [picked, setPicked] = useState<{ hours: number; window: TimeWindow } | null>(null);
  const timeWindow = picked?.hours === hours ? picked.window : null;
  const rangeLabel = timeWindow ? formatWindow(timeWindow, hours) : formatTimeRange(hours);

  const { data: trafficData, isLoading: trafficLoading, error: trafficError, refetch: refetchTraffic } = useQuery({
    queryKey: ['client-traffic', client.id, hours, externalOnly, timeWindow?.from, timeWindow?.to],
    queryFn: () => api.getClientTraffic(client.id, hours, externalOnly, timeWindow),
    // A window that has fully passed won't change any more
    refetchInterval: () => (timeWindow && timeWindow.to <= Date.now() ? false : pollIntervalFor(hours)),
    placeholderData: keepPreviousData,
  });

  const { data: sessions, error: sessionsError, refetch: refetchSessions } = useQuery({
    queryKey: ['client-sessions', client.id],
    queryFn: () => api.getClientSessions(client.id, 50),
    refetchInterval: 5_000,
  });

  const portBreakdown = useMemo(() => {
    const ports = new Map<string, { port: number; protocol: string | null; totalBytes: number; rxBytes: number; txBytes: number }>();
    for (const dest of trafficData?.topDestinations ?? []) {
      if (dest.port === null) continue;
      const key = `${dest.port}:${dest.protocol ?? ''}`;
      const entry = ports.get(key) ?? { port: dest.port, protocol: dest.protocol, totalBytes: 0, rxBytes: 0, txBytes: 0 };
      entry.totalBytes += dest.totalBytes;
      entry.rxBytes += dest.rxBytes;
      entry.txBytes += dest.txBytes;
      ports.set(key, entry);
    }
    return [...ports.values()].sort((a, b) => b.totalBytes - a.totalBytes).slice(0, 8);
  }, [trafficData]);

  const { destinations, visitors } = useMemo(() => splitByDirection(trafficData?.topDestinations ?? []), [trafficData]);

  const activeSessionsCount = useMemo(() => sessions?.filter(s => !s.disconnectedAt).length ?? 0, [sessions]);

  return (
    <DetailPanel
      title={
        <span className={styles.panelTitle}>
          <span className={`${styles.statusDot} ${client.isConnected ? styles.online : styles.offline}`} />
          <ClientIcon client={client} size={18} />
          <span className={styles.panelTitleName} title={name}>{name}</span>
          <span className={styles.detailHeaderMac} title={client.macAddress}>{macTailValue}</span>
        </span>
      }
      expanded={expanded}
      onToggleExpand={onToggleExpand}
      onClose={onClose}
      sheetTitle={name}
    >

      {/* Mobile only: the sheet's top bar has just the name */}
      <div className={`${styles.detailHeader} ${styles.mobileOnly}`}>
        <span className={`${styles.statusDot} ${client.isConnected ? styles.online : styles.offline}`} />
        <ClientIcon client={client} size={24} />
        <div className={styles.detailHeaderInfo}>
          <span className={styles.detailHeaderName} title={name}>{name}</span>
          <span className={styles.detailHeaderMac} title={client.macAddress}>{macTailValue}</span>
        </div>
      </div>

      {/* Status badge */}
      <div className={styles.connectionStatus}>
        <span className={`${styles.statusBadge} ${client.isConnected ? styles.statusOnline : styles.statusOffline}`}>
          {client.isConnected ? 'Connected' : 'Disconnected'}
        </span>
        <span className={styles.lastSeenText}>
          {client.isConnected ? 'Active now' : <>Last seen <LiveTimeAgo dateStr={client.lastSeenAt} /></>}
        </span>
      </div>

      {/* Tabs */}
      <div className={styles.detailTabs}>
        <Tabs
          size="small"
          value={activeTab}
          onChange={setActiveTab}
          items={[
            { id: 'overview', label: 'Overview', icon: mdiPulse },
            { id: 'traffic', label: 'Traffic', icon: mdiEarth },
            { id: 'destinations', label: 'Details', icon: mdiClock },
            { id: 'sessions', label: 'Sessions', icon: mdiHistory },
          ]}
        />
      </div>

      {/* Overview Tab */}
      {activeTab === 'overview' && (
        <>
          <div className={styles.identityStrip}>
            <div className={styles.identityCard}>
              <span className={styles.identityLabel}>Identifier</span>
              <span className={`${styles.identityValuePrimary} mono`} title={client.macAddress}>{macTailValue}</span>
            </div>
            <div className={styles.identityCard}>
              <span className={styles.identityLabel}>Hostname</span>
              <span className={styles.identityValueMuted} title={client.hostname ?? '—'}>{client.hostname ?? '—'}</span>
            </div>
            <div className={styles.identityCard}>
              <span className={styles.identityLabel}>Address</span>
              <span className={`${styles.identityValueMuted} mono`} title={client.ipAddress ?? '—'}>{client.ipAddress ?? '—'}</span>
            </div>
          </div>

          <div className={styles.summaryStrip}>
            <div className={styles.summaryCard}>
              <span className={styles.summaryLabel}>Download</span>
              <span className={`${styles.summaryValue} ${styles.download}`}><LiveNumber value={client.rxRate} format={formatBitsPerSec} /></span>
            </div>
            <div className={styles.summaryCard}>
              <span className={styles.summaryLabel}>Upload</span>
              <span className={`${styles.summaryValue} ${styles.upload}`}><LiveNumber value={client.txRate} format={formatBitsPerSec} /></span>
            </div>
            <div className={styles.summaryCard}>
              <span className={styles.summaryLabel}>Total Usage</span>
              <span className={styles.summaryValue}><LiveNumber value={client.txBytes + client.rxBytes} format={formatBytes} /></span>
            </div>
            <div className={styles.summaryCard}>
              <span className={styles.summaryLabel}>Known Duration</span>
              <span className={styles.summaryValue}>{formatDurationBetween(client.firstSeenAt, client.lastSeenAt)}</span>
            </div>
          </div>

          <div className={styles.detailSection}>
            <div className={styles.detailGrid}>
              <div className={styles.detailGridItem}>
                <span className={styles.detailGridLabel}>Full MAC Address</span>
                <span className={`${styles.detailGridValue} mono`} title={client.macAddress}>{client.macAddress}</span>
              </div>
              {client.ipv6Address && (() => {
                const addrs = client.ipv6Address!.split(',');
                return addrs.map((addr, i) => (
                  <div key={i} className={styles.detailGridItem}>
                    <span className={styles.detailGridLabel}>{i === 0 ? `IPv6 Address${addrs.length > 1 ? 'es' : ''}` : ''}</span>
                    <span className={`${styles.detailGridValue} mono`}>{addr}</span>
                  </div>
                ));
              })()}
              <div className={styles.detailGridItem}>
                <span className={styles.detailGridLabel}>Vendor</span>
                <span className={styles.detailGridValue}>
                  <VendorLabel client={client} />
                </span>
              </div>
              {client.dhcpVendorClass && (
                <div className={styles.detailGridItem}>
                  <span className={styles.detailGridLabel}>DHCP Class</span>
                  <span className={`${styles.detailGridValue} mono`}>{client.dhcpVendorClass}</span>
                </div>
              )}
              <div className={styles.detailGridItem}>
                <span className={styles.detailGridLabel}>Source</span>
                <SourceBadge source={displaySource(client)} />
              </div>
              <div className={styles.detailGridItem}>
                <span className={styles.detailGridLabel}>Connection</span>
                <span className={styles.detailGridValue}>{getConnectionLabel(client)}</span>
              </div>
              {isWirelessClient(client) && (
                <>
                  {client.wifiTechnology && (
                    <div className={styles.detailGridItem}>
                      <span className={styles.detailGridLabel}>WiFi</span>
                      <span className={styles.detailGridValue}>{formatWifiTech(client.wifiTechnology)}</span>
                    </div>
                  )}
                  {client.wifiChannel !== null && (
                    <div className={styles.detailGridItem}>
                      <span className={styles.detailGridLabel}>Channel</span>
                      <span className={styles.detailGridValue}>{formatChannel(client.wifiChannel)}</span>
                    </div>
                  )}
                  {client.signal !== null && (
                    <div className={styles.detailGridItem}>
                      <span className={styles.detailGridLabel}>Experience</span>
                      <span className={`${styles.detailGridValue} ${styles.experience} ${styles[`exp${getExperience(client.signal)}`]}`}>
                        {getExperience(client.signal)}
                      </span>
                    </div>
                  )}
                </>
              )}
              {client.uptimeSeconds != null && client.uptimeSeconds > 0 && (
                <div className={styles.detailGridItem}>
                  <span className={styles.detailGridLabel}>Uptime</span>
                  <span className={styles.detailGridValue}>{formatUptime(client.uptimeSeconds)}</span>
                </div>
              )}
              <div className={styles.detailGridItem}>
                <span className={styles.detailGridLabel}>First Seen</span>
                <span className={styles.detailGridValue}>{new Date(client.firstSeenAt).toLocaleString()}</span>
              </div>
              <div className={styles.detailGridItem}>
                <span className={styles.detailGridLabel}>Last Seen</span>
                <span className={styles.detailGridValue}>{new Date(client.lastSeenAt).toLocaleString()}</span>
              </div>
            </div>
          </div>

          {/* Live bandwidth */}
          <div className={styles.detailSection}>
            <div className={styles.detailSectionTitle}>Live Bandwidth</div>
            <div className={styles.detailBandwidth}>
              <div className={styles.bandwidthItem}>
                <span className={styles.bandwidthLabel}>Download</span>
                <span className={`${styles.bandwidthValue} ${styles.download}`}>
                  <MdiIcon path={mdiArrowDown} size={12} />
                  <LiveNumber value={client.rxRate} format={formatBitsPerSec} />
                </span>
              </div>
              <div className={styles.bandwidthItem}>
                <span className={styles.bandwidthLabel}>Upload</span>
                <span className={`${styles.bandwidthValue} ${styles.upload}`}>
                  <MdiIcon path={mdiArrowUp} size={12} />
                  <LiveNumber value={client.txRate} format={formatBitsPerSec} />
                </span>
              </div>
            </div>
          </div>

          {/* Throughput graph */}
          <ClientTrafficGraph clientId={client.id} />

          {(client.txBytes + client.rxBytes) > 0 && (
            <div className={styles.detailSection}>
              <div className={styles.detailSectionTitle}>Total Usage</div>
              <div className={styles.usageBar}>
                <div className={styles.usageItem}>
                  <span className={styles.usageLabel}>Total</span>
                  <span className={styles.usageValue}>{formatBytes(client.txBytes + client.rxBytes)}</span>
                </div>
                <div className={styles.usageItem}>
                  <span className={styles.usageLabel}>Downloaded</span>
                  <span className={`${styles.usageValue} ${styles.download}`}>
                    <MdiIcon path={mdiArrowDown} size={11} />{formatBytes(client.rxBytes)}
                  </span>
                </div>
                <div className={styles.usageItem}>
                  <span className={styles.usageLabel}>Uploaded</span>
                  <span className={`${styles.usageValue} ${styles.upload}`}>
                    <MdiIcon path={mdiArrowUp} size={11} />{formatBytes(client.txBytes)}
                  </span>
                </div>
              </div>
            </div>
          )}

          {isAdmin && <div className={styles.detailSectionEdit}>
            <div className={styles.editSectionTitle}>Edit</div>
            <div className={styles.editField}>
              <label className={styles.editLabel}>Display Name</label>
              <input
                className={styles.editInput}
                aria-label="Display Name"
                value={editName}
                onChange={(e) => setEditName(e.target.value)}
                placeholder={client.hostname ?? client.macAddress}
              />
            </div>
            <div className={styles.editField} role="group" aria-labelledby="client-type-label">
              <span id="client-type-label" className={styles.editLabel}>Device type</span>
              <button
                type="button"
                className={`${styles.autoTypeOption} ${editIcon === 'unknown' ? styles.iconSelected : ''}`}
                onClick={() => setEditIcon('unknown')}
                aria-pressed={editIcon === 'unknown'}
              >
                {client.iconSource === 'manual' ? 'Automatic' : `Automatic: ${deviceTypeLabel(client.icon)}`}
              </button>
              <div className={styles.iconGrid}>
                {ALL_ICONS.filter(ic => ic !== 'unknown').map((ic) => (
                  <button
                    key={ic}
                    type="button"
                    className={`${styles.iconOption} ${editIcon === ic ? styles.iconSelected : ''}`}
                    onClick={() => setEditIcon(ic)}
                    title={deviceTypeLabel(ic)}
                    aria-label={deviceTypeLabel(ic)}
                    aria-pressed={editIcon === ic}
                  >
                    <DeviceIcon icon={ic} size={18} />
                  </button>
                ))}
              </div>
            </div>
            <div className={styles.editField}>
              <span className={styles.editLabel}>Who&apos;s home</span>
              <label className={styles.presenceToggle}>
                <Toggle checked={editPresence} onChange={setEditPresence} aria-describedby="client-presence-hint" />
                Show this device on Who&apos;s home
              </label>
              <span id="client-presence-hint" className={styles.editHint}>
                Shows when it was at home, to everyone who can see clients. Turn it on only with the owner&apos;s consent.
                {client.isRandomizedMac && ' This device uses a private Wi-Fi address: turn that off for your home network, or it may show up as a new device.'}
              </span>
              {editPresence && (
                <input
                  className={styles.editInput}
                  aria-label="Person"
                  maxLength={100}
                  value={editPerson}
                  onChange={(e) => setEditPerson(e.target.value)}
                  placeholder="Person, e.g. Alex (optional)"
                />
              )}
            </div>
            <Button
              onClick={() => updateMut.mutate({ displayName: editName.trim(), icon: editIcon, trackPresence: editPresence, person: editPresence ? editPerson.trim() : '' })}
              disabled={updateMut.isPending}
            >
              {updateMut.isPending ? 'Saving...' : 'Save'}
            </Button>
          </div>}
        </>
      )}

      {(activeTab === 'traffic' || activeTab === 'destinations') && (
        <ClientTimeline
          clientId={client.id}
          hours={hours}
          externalOnly={externalOnly}
          sessions={sessions}
          selection={timeWindow}
          onSelect={(w) => setPicked(w ? { hours, window: w } : null)}
        />
      )}

      {/* Traffic Tab */}
      {activeTab === 'traffic' && (
        <>
          {trafficError && !trafficData ? (
            <LoadError what="the client's traffic" error={trafficError} onRetry={() => void refetchTraffic()} />
          ) : trafficLoading ? (
            <div className={styles.detailSection}>
              <div className={styles.detailSectionTitle}>
                <Skeleton width={160} height={12} />
              </div>
              <TrafficServiceCardSkeletons count={4} />
            </div>
          ) : trafficData && trafficData.applications.length > 0 ? (
            <div className={styles.detailSection}>
              <div className={styles.detailSectionTitle}>
                Applications ({rangeLabel})
                {' — '}
                <span className={styles.download}><MdiIcon path={mdiArrowDown} size={9} />{formatBytes(trafficData.totalRxBytes)}</span>
                {' '}
                <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={9} />{formatBytes(trafficData.totalTxBytes)}</span>
              </div>
              <div className={styles.trafficServiceGrid}>
                {trafficData.applications.map((a) => {
                  // A visitor's name says nothing about the service it uses
                  const primaryCategory = a.topDestinations
                    ?.map(dest => dest.domain && !dest.isInbound ? getDomainCategory(dest.domain) : null)
                    .find(Boolean) ?? null;

                  return (
                    <div key={a.application} className={styles.trafficServiceCard}>
                      <div className={styles.trafficServiceHeader}>
                        <div className={styles.trafficServiceIdentity}>
                          <AppIcon name={a.application} size={16} />
                          <div className={styles.trafficServiceTitleWrap}>
                            <span className={styles.trafficServiceTitle}>{a.application}</span>
                            <div className={styles.trafficServiceMetaRow}>
                              <span className={styles.trafficServiceMeta}>{formatShare(a.percentage, a.totalBytes)} of traffic</span>
                              {primaryCategory && (
                                <span
                                  className={styles.trafficServiceCategory}
                                  style={{ borderColor: `${primaryCategory.color}55`, color: primaryCategory.color }}
                                >
                                  {primaryCategory.name}
                                </span>
                              )}
                            </div>
                          </div>
                        </div>
                        <div className={styles.trafficServiceStats}>
                          <span className={styles.trafficServiceTotal}>{formatBytes(a.totalBytes)}</span>
                          <div className={styles.detailItemStats}>
                            <span className={styles.download}><MdiIcon path={mdiArrowDown} size={10} />{formatBytes(a.rxBytes)}</span>
                            <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={10} />{formatBytes(a.txBytes)}</span>
                          </div>
                        </div>
                      </div>

                      <div className={styles.trafficShareBar} aria-hidden="true">
                        <div
                          className={styles.trafficShareFill}
                          style={{ width: `${Math.max(a.percentage, a.totalBytes > 0 ? 1 : 0)}%`, background: primaryCategory?.color }}
                        />
                      </div>

                      {a.topDestinations && a.topDestinations.length > 0 && (
                        <div className={styles.destListCompact}>
                          {a.topDestinations.slice(0, 4).map((d, i) => {
                            const domain = d.domain;
                            return (
                              <div key={i} className={styles.destRowCompact}>
                                <div className={styles.destRowInfo}>
                                  <DestinationIcon domain={domain} asn={d.asn} size={14} />
                                  <span className={styles.destRowDomain} title={destinationLabel(d)}>{destinationLabel(d)}</span>
                                  <span className={styles.destRowTotal}>{formatBytes(d.rxBytes + d.txBytes)}</span>
                                </div>
                                <div className={styles.destRowDetail}>
                                  <PortProtocolBadge protocol={d.protocol} port={d.port} />
                                  {d.isInbound && <span className={styles.visitorBadge}>Visitor</span>}
                                  {d.ip && domain && <span className={styles.destRowIpInline} title={d.ip}>{d.ip}</span>}
                                  <span className={styles.destRowBytes}>
                                    <span className={styles.download}>↓{formatBytes(d.rxBytes)}</span>
                                    <span className={styles.upload}>↑{formatBytes(d.txBytes)}</span>
                                  </span>
                                </div>
                              </div>
                            );
                          })}
                        </div>
                      )}

                      {(a.topDestinations?.length ?? 0) > 4 && (
                        <div className={styles.trafficServiceFooter}>
                          <span className={styles.trafficServiceHint}>
                            +{a.topDestinations!.length - 4} more
                          </span>
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            </div>
          ) : (
            <div className={styles.emptyTab}>
              <MdiIcon path={mdiEarth} size={20} className={styles.emptyTabIcon} />
              <span>No traffic data for {rangeLabel}</span>
            </div>
          )}
        </>
      )}

      {/* Destinations Tab */}
      {activeTab === 'destinations' && (
        <>
          {trafficError && !trafficData ? (
            <LoadError what="the client's traffic" error={trafficError} onRetry={() => void refetchTraffic()} />
          ) : trafficLoading ? (
            <div className={styles.detailSection}>
              <div className={styles.detailSectionTitle}>
                <Skeleton width={180} height={12} />
              </div>
              <DestCardSkeletons count={5} />
            </div>
          ) : trafficData && trafficData.topDestinations && trafficData.topDestinations.length > 0 ? (
            <div className={styles.detailSection}>
              <div className={styles.detailSectionTitle}>
                All Traffic ({rangeLabel})
                {' — '}
                <span className={styles.download}><MdiIcon path={mdiArrowDown} size={9} />{formatBytes(trafficData.totalRxBytes)}</span>
                {' '}
                <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={9} />{formatBytes(trafficData.totalTxBytes)}</span>
              </div>
              {portBreakdown.length > 0 && (
                <div className={styles.portSummary}>
                  <div className={styles.portSummaryTitle}>Ports</div>
                  <div className={styles.portSummaryList}>
                    {portBreakdown.map((port) => (
                      <div key={`${port.port}:${port.protocol ?? ''}`} className={styles.portSummaryItem}>
                        <PortProtocolBadge protocol={port.protocol} port={port.port} />
                        <span className={styles.portSummaryBytes}>{formatBytes(port.totalBytes)}</span>
                      </div>
                    ))}
                  </div>
                </div>
              )}
              {destinations.length > 0 && (
                <>
                  <div className={`${styles.detailSectionTitle} ${styles.listTitle}`}>Top Destinations</div>
                  <DestinationCards list={destinations} />
                </>
              )}
              {visitors.length > 0 && (
                <>
                  <div className={`${styles.detailSectionTitle} ${styles.listTitle}`}>Top Visitors</div>
                  <DestinationCards list={visitors} />
                </>
              )}
            </div>
          ) : (
            <div className={styles.emptyTab}>
              <MdiIcon path={mdiClock} size={20} className={styles.emptyTabIcon} />
              <span>No destination data for {rangeLabel}</span>
            </div>
          )}
        </>
      )}

      {/* Sessions Tab */}
      {activeTab === 'sessions' && (
        <>
          {sessionsError && !sessions ? (
            <LoadError what="the connection history" error={sessionsError} onRetry={() => void refetchSessions()} />
          ) : sessions && sessions.length > 0 ? (
            <div className={styles.detailSection}>
              <div className={styles.detailSectionTitle}>
                Connection History
                {' — '}
                <span className={styles.sessionSummaryText}>{activeSessionsCount} active / {sessions.length} total</span>
              </div>
              <div className={styles.sessionList}>
                {sessions.map((s, i) => {
                  // Sessions are newest first: the next one is the session before this
                  const earlierHost = sessions[i + 1]?.hostname;
                  const machineChanged = !!s.hostname && !!earlierHost && s.hostname.toLowerCase() !== earlierHost.toLowerCase();
                  const duration = s.disconnectedAt
                    ? formatDurationBetween(s.connectedAt, s.disconnectedAt)
                    : formatDurationBetween(s.connectedAt, new Date().toISOString());
                  const isActive = !s.disconnectedAt;
                  return (
                    <div key={s.id} className={styles.sessionItem}>
                      <div className={styles.sessionHeader}>
                        <div className={styles.sessionHeaderLeft}>
                          <span className={`${styles.sessionDot} ${isActive ? styles.online : styles.offline}`} />
                          <span className={styles.sessionTime}>
                            {new Date(s.connectedAt).toLocaleString()}
                          </span>
                        </div>
                        <span className={styles.sessionDuration}>{duration}</span>
                      </div>
                      <div className={styles.sessionMetaGrid}>
                        <div className={styles.sessionMetaItem}>
                          <span className={styles.sessionMetaLabel}>IP Address</span>
                          <span className={`${styles.sessionMetaValue} mono`}>{s.ipAddress ?? '—'}</span>
                        </div>
                        <div className={styles.sessionMetaItem}>
                          <span className={styles.sessionMetaLabel}>Interface</span>
                          <span className={styles.sessionMetaValue}>{s.interface ?? '—'}</span>
                        </div>
                        <div className={styles.sessionMetaItem}>
                          <span className={styles.sessionMetaLabel}>Signal</span>
                          <span className={styles.sessionMetaValue}>{s.signal != null ? `${s.signal} dBm` : '—'}</span>
                        </div>
                        <div className={styles.sessionMetaItem}>
                          <span className={styles.sessionMetaLabel}>Hostname</span>
                          <span className={styles.sessionMetaValue} title={machineChanged ? `Different machine than the session before (${earlierHost})` : undefined}>
                            {s.hostname ?? '—'}{machineChanged && <span className={styles.sessionMachineChanged}> · new machine</span>}
                          </span>
                        </div>
                      </div>
                      {(s.txBytes > 0 || s.rxBytes > 0) && (
                        <div className={styles.sessionTraffic}>
                          <span className={styles.download}><MdiIcon path={mdiArrowDown} size={10} />{formatBytes(s.rxBytes)}</span>
                          <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={10} />{formatBytes(s.txBytes)}</span>
                          <span className={styles.sessionTotal}>{formatBytes(s.txBytes + s.rxBytes)}</span>
                        </div>
                      )}
                      <div className={styles.sessionFooter}>
                        {s.disconnectedAt ? (
                          <span className={styles.sessionDisconnect}>
                            Disconnected {new Date(s.disconnectedAt).toLocaleString()}
                          </span>
                        ) : (
                          <span className={styles.sessionDisconnect}>Still connected</span>
                        )}
                        <span className={styles.sessionKnownDuration}>Known for {duration}</span>
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          ) : (
            <div className={styles.emptyTab}>
              <MdiIcon path={mdiHistory} size={20} className={styles.emptyTabIcon} />
              <span>No session history yet</span>
            </div>
          )}
        </>
      )}
    </DetailPanel>
  );
}

function DestinationCards({ list }: { list: TrafficDestinationDto[] }) {
  const maxTotal = list[0].totalBytes;
  return (
    <div className={styles.destCards}>
      {list.map((d, i) => {
        const domain = d.domain;
        const category = domain && !d.isInbound ? getDomainCategory(domain) : null;
        const total = d.rxBytes + d.txBytes;
        const pct = maxTotal > 0 ? (total / maxTotal) * 100 : 0;
        const rxPct = total > 0 ? (d.rxBytes / total) * 100 : 50;
        return (
          <div key={i} className={styles.destCard}>
            <div className={styles.destCardHeader}>
              <span className={styles.destCardRank}>#{i + 1}</span>
              <DestinationIcon domain={domain} asn={d.asn} size={16} />
              <div className={styles.destCardName}>
                <div className={styles.destCardTitleRow}>
                  <span className={styles.destCardDomain} title={destinationLabel(d)}>
                    {destinationLabel(d)}
                  </span>
                </div>
                {d.ip && (
                  <span className={`${styles.destCardIp} mono`} title={d.ip}>{d.ip}</span>
                )}
              </div>
              <span className={styles.destCardTotal}>{formatBytes(total)}</span>
            </div>
            <div className={styles.destCardBar}>
              <div className={styles.destCardBarTrack}>
                <div
                  className={styles.destCardBarRx}
                  style={{ width: `${pct * (rxPct / 100)}%` }}
                />
                <div
                  className={styles.destCardBarTx}
                  style={{ width: `${pct * ((100 - rxPct) / 100)}%` }}
                />
              </div>
            </div>
            <div className={styles.destCardMetaRow}>
              <span className={styles.destMetaChip}>Rank #{i + 1}</span>
              {category && (
                <span className={styles.destMetaChip} style={{ borderColor: `${category.color}55`, color: category.color }}>
                  {category.name}
                </span>
              )}
              <PortProtocolBadge protocol={d.protocol} port={d.port} portPrefix="Port " />
              {d.asn && <span className={styles.destMetaChip} title={d.asn}><AsnIcon asName={d.asn} size={11} />{d.asn}</span>}
            </div>
            <div className={styles.destCardStats}>
              <span className={styles.download}><MdiIcon path={mdiArrowDown} size={10} />{formatBytes(d.rxBytes)}</span>
              <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={10} />{formatBytes(d.txBytes)}</span>
            </div>
          </div>
        );
      })}
    </div>
  );
}
