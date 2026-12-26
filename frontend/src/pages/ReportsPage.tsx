import { useMemo, useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { ResponsiveContainer, BarChart, Bar, XAxis, YAxis, CartesianGrid, Tooltip, Legend } from 'recharts';
import { api, errorMessage, type NetworkReportSummaryDto, type NetworkReportDetailDto, type ReportSettingsDto } from '../api';
import { Card, Button, Input, Select, Modal, EmptyState, SkeletonTable, SkeletonChart, StatCard, IconButton, LoadError, RowButton } from '../components/ui';
import { PageHeader } from '../components/PageHeader';
import { MdiIcon } from '../components/MdiIcon';
import { ClientIcon } from '../components/ClientIcon';
import { AppIcon } from '../components/AppIcons';
import { useAuth } from '../hooks/useAuth';
import { useToast } from '../hooks/useToast';
import { useUrlState, useSetUrlState } from '../hooks/useUrlState';
import { formatBytes, DOWNLOAD_COLOR, UPLOAD_COLOR } from '../utils';
import { mdiChartBoxOutline, mdiPlus, mdiEmailCheckOutline, mdiAlertCircleOutline, mdiCheckCircleOutline, mdiDelete } from '@mdi/js';
import styles from './ReportsPage.module.css';

function formatPeriod(start: string, end: string): string {
  const s = new Date(start);
  const e = new Date(end);
  return `${s.toLocaleDateString(undefined, { month: 'short', day: 'numeric' })} \u2013 ${e.toLocaleDateString(undefined, { month: 'short', day: 'numeric', year: 'numeric' })}`;
}

export function ReportsPage() {
  const { role } = useAuth();
  const isAdmin = role === 'admin';
  const toast = useToast();
  const queryClient = useQueryClient();

  const [deviceId] = useUrlState('device');
  const [reportId, setReportId] = useUrlState('report');
  const setUrlState = useSetUrlState();

  const { data: devices } = useQuery({ queryKey: ['devices'], queryFn: api.getDevices });

  const { data: reports, isLoading: reportsLoading, error: reportsError, refetch: refetchReports } = useQuery({
    queryKey: ['reports', deviceId],
    queryFn: () => api.getReports(deviceId || null, 26),
  });

  const selectedId = reportId ?? reports?.[0]?.id ?? null;
  const { data: detail, isLoading: detailLoading, error: detailError, refetch: refetchDetail } = useQuery({
    queryKey: ['report-detail', selectedId],
    queryFn: () => api.getReport(selectedId!),
    enabled: !!selectedId,
  });

  const generateMut = useMutation({
    mutationFn: api.generateReportNow,
    onSuccess: (r) => {
      queryClient.invalidateQueries({ queryKey: ['reports'] });
      setUrlState({ report: r.id, device: null });
      toast.success('Report generated');
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  const [pendingDelete, setPendingDelete] = useState<NetworkReportSummaryDto | null>(null);
  const deleteMut = useMutation({
    mutationFn: (id: string) => api.deleteReport(id),
    onSuccess: (_, id) => {
      queryClient.invalidateQueries({ queryKey: ['reports'] });
      if (id === selectedId) setUrlState({ report: null });
      setPendingDelete(null);
      toast.success('Report deleted');
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  return (
    <div className={styles.page}>
      <PageHeader title="Reports" icon={mdiChartBoxOutline} subtitle="Weekly network summary">
        <Select
          size="small"
          value={deviceId ?? ''}
          onChange={(e) => setUrlState({ device: e.target.value || null, report: null })}
        >
          <option value="">Network-wide</option>
          {devices?.map((d) => (
            <option key={d.id} value={d.id}>{d.name}</option>
          ))}
        </Select>
        {isAdmin && (
          <Button size="small" onClick={() => generateMut.mutate()} disabled={generateMut.isPending}>
            <MdiIcon path={mdiPlus} size={14} /> Generate now
          </Button>
        )}
      </PageHeader>

      {/* The reports first; delivery settings are configured once, so they come last */}
      <Card title="Past Reports">
          {reportsLoading ? (
            <SkeletonTable cols={4} rows={5} />
          ) : reportsError && !reports ? (
            <LoadError what="reports" error={reportsError} onRetry={() => void refetchReports()} />
          ) : !reports?.length ? (
            <EmptyState
              icon={<MdiIcon path={mdiChartBoxOutline} size={32} />}
              title="No reports yet"
              description={isAdmin ? 'Click "Generate now" to create the first report, or wait for the weekly schedule.' : 'Reports are generated automatically every 7 days.'}
            />
          ) : (
            <ReportsTable
              reports={reports}
              selectedId={selectedId}
              onSelect={(id) => setReportId(id)}
              onDelete={isAdmin ? setPendingDelete : undefined}
            />
          )}
      </Card>

      <Modal
        open={pendingDelete !== null}
        onClose={() => setPendingDelete(null)}
        title="Delete report?"
        footer={
          <>
            <Button variant="secondary" onClick={() => setPendingDelete(null)}>Cancel</Button>
            <Button variant="danger" disabled={deleteMut.isPending} onClick={() => pendingDelete && deleteMut.mutate(pendingDelete.id)}>
              Delete
            </Button>
          </>
        }
      >
        {pendingDelete && (
          <p className={styles.confirmText}>
            The report for {formatPeriod(pendingDelete.periodStart, pendingDelete.periodEnd)}
            {pendingDelete.deviceId === null ? ' and its per-device reports' : ''} will be removed permanently.
            Traffic older than the retention window cannot be re-reported.
          </p>
        )}
      </Modal>

      {detailLoading ? (
        <Card title="Report"><SkeletonChart height={240} /></Card>
      ) : detailError && !detail ? (
        <Card><LoadError what="the report" error={detailError} onRetry={() => void refetchDetail()} /></Card>
      ) : detail ? (
        <ReportDetail detail={detail} />
      ) : null}

      {isAdmin && <ReportSettingsCard />}
    </div>
  );
}

function ReportsTable({ reports, selectedId, onSelect, onDelete }: {
  reports: NetworkReportSummaryDto[];
  selectedId: string | null;
  onSelect: (id: string) => void;
  onDelete?: (report: NetworkReportSummaryDto) => void;
}) {
  return (
    <div className={styles.tableWrap}>
      <table className={styles.table}>
        <thead>
          <tr>
            <th>Period</th>
            <th>Data</th>
            <th>Uptime</th>
            <th className={styles.emailedCell}>Emailed</th>
            {onDelete && <th aria-label="Actions" />}
          </tr>
        </thead>
        <tbody>
          {reports.map((r) => (
            <tr
              key={r.id}
              className={`${styles.clickRow} ${r.id === selectedId ? styles.rowSelected : ''}`}
              onClick={() => onSelect(r.id)}
            >
              <td>
                <RowButton aria-current={r.id === selectedId ? 'true' : undefined} onClick={() => onSelect(r.id)}>{formatPeriod(r.periodStart, r.periodEnd)}</RowButton>
                {r.isManual && <span className={styles.manualTag} title="Created with “Generate now” — a rolling 7-day window, not a scheduled week">Manual</span>}
              </td>
              <td>{formatBytes(r.totalTxBytes + r.totalRxBytes)}</td>
              <td>{r.uptimePercent != null ? `${r.uptimePercent.toFixed(1)}%` : '\u2014'}</td>
              <td className={styles.emailedCell}>
                {r.emailed ? (
                  <MdiIcon path={mdiEmailCheckOutline} size={16} className={styles.emailedIcon} />
                ) : '\u2014'}
              </td>
              {onDelete && (
                <td className={styles.actionCell}>
                  <IconButton
                    icon={mdiDelete}
                    label="Delete report"
                    danger
                    onClick={(e) => { e.stopPropagation(); onDelete(r); }}
                    aria-label={`Delete report ${formatPeriod(r.periodStart, r.periodEnd)}`}
                  />
                </td>
              )}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function ReportSettingsCard() {
  const queryClient = useQueryClient();
  const toast = useToast();
  const { data: settings, isLoading, error, refetch } = useQuery({ queryKey: ['report-settings'], queryFn: api.getReportSettings });
  const [local, setLocal] = useState<{ enabled?: boolean; emailTo?: string }>({});

  const enabled = local.enabled ?? settings?.enabled ?? false;
  const emailTo = local.emailTo ?? settings?.emailTo ?? '';

  const saveMut = useMutation({
    mutationFn: () => api.updateReportSettings({ enabled, emailTo }),
    onSuccess: (r: ReportSettingsDto) => {
      queryClient.setQueryData(['report-settings'], r);
      setLocal({});
      toast.success('Report settings saved');
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  if (isLoading) return <Card title="Email Delivery"><SkeletonChart height={80} /></Card>;
  // An empty form would overwrite the stored settings
  if (error && !settings) return <Card title="Email Delivery"><LoadError what="the delivery settings" error={error} onRetry={() => void refetch()} /></Card>;

  return (
    <Card title="Email Delivery">
      <div className={styles.settingsRow}>
        <label className={styles.checkboxLabel}>
          <input type="checkbox" checked={enabled} onChange={(e) => setLocal((prev) => ({ ...prev, enabled: e.target.checked }))} />
          Email weekly reports (uses the SMTP settings configured for alerts)
        </label>
        <Input
          label="Recipient(s)"
          placeholder="you@example.com"
          value={emailTo}
          onChange={(e) => setLocal((prev) => ({ ...prev, emailTo: e.target.value }))}
        />
        <Button size="small" onClick={() => saveMut.mutate()} disabled={saveMut.isPending}>Save</Button>
      </div>
    </Card>
  );
}

function ReportDetail({ detail }: { detail: NetworkReportDetailDto }) {
  const { data } = detail;

  const chartData = useMemo(
    () => data.dailyVolume.map((d) => ({
      day: new Date(d.date).toLocaleDateString(undefined, { weekday: 'short' }),
      Up: d.txBytes,
      Down: d.rxBytes,
    })),
    [data.dailyVolume]
  );

  return (
    <>
      <div className={`${styles.stats} stat-strip`}>
        <StatCard label="Total data" value={formatBytes(data.totalTxBytes + data.totalRxBytes)} />
        <StatCard label="Uploaded" value={formatBytes(data.totalTxBytes)} />
        <StatCard label="Downloaded" value={formatBytes(data.totalRxBytes)} />
        {data.uptimePercent != null && (
          <StatCard
            label="Uptime"
            value={`${data.uptimePercent.toFixed(2)}%`}
            hint={detail.deviceId ? "As seen by MikroNet; its own downtime counts too" : undefined}
            trend={data.outageCount > 0 ? { direction: 'down', text: `${data.outageCount} interruption(s)` } : { direction: 'neutral', text: 'No interruptions' }}
          />
        )}
        {data.avgCpuUsage != null && <StatCard label="Avg CPU" value={`${data.avgCpuUsage.toFixed(0)}%`} />}
      </div>

      <Card title="Daily Data Volume">
        <ResponsiveContainer width="100%" height={220}>
          <BarChart data={chartData} margin={{ left: 0, right: 8, top: 8, bottom: 0 }}>
            <CartesianGrid horizontal vertical={false} stroke="var(--chart-grid)" strokeDasharray="3 3" />
            <XAxis dataKey="day" stroke="none" fontSize={11} tick={{ fill: 'var(--chart-axis-tick)' }} tickLine={false} axisLine={false} />
            <YAxis
              tickFormatter={(v: number) => formatBytes(v)}
              stroke="none"
              fontSize={11}
              tick={{ fill: 'var(--chart-axis-tick)' }}
              tickLine={false}
              axisLine={false}
              width={64}
            />
            <Tooltip formatter={(v) => formatBytes(Number(v))} contentStyle={{ background: 'var(--bg-elevated)', border: '1px solid var(--border-default)', borderRadius: 8 }} />
            <Legend wrapperStyle={{ fontSize: 12 }} />
            <Bar dataKey="Up" fill={UPLOAD_COLOR} radius={[3, 3, 0, 0]} />
            <Bar dataKey="Down" fill={DOWNLOAD_COLOR} radius={[3, 3, 0, 0]} />
          </BarChart>
        </ResponsiveContainer>
      </Card>

      <div className={styles.columns}>
        {data.topApplications.length > 0 && (
          <Card title="Top Applications">
            <div className={styles.tableWrap}>
              <table className={styles.table}>
                <thead><tr><th>Application</th><th>Data</th></tr></thead>
                <tbody>
                  {data.topApplications.map((a) => (
                    <tr key={a.application}>
                      <td><span className={styles.cellWithIcon}><AppIcon name={a.application} size={16} />{a.application}</span></td>
                      <td>{formatBytes(a.txBytes + a.rxBytes)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </Card>
        )}

        {data.topClients.length > 0 && (
          <Card title="Top Clients">
            <div className={styles.tableWrap}>
              <table className={styles.table}>
                <thead><tr><th>Client</th><th>Data</th></tr></thead>
                <tbody>
                  {data.topClients.map((c) => {
                    return (
                      <tr key={c.macAddress ?? c.ipAddress}>
                        <td>
                          <span className={styles.cellWithIcon}>
                            <ClientIcon mac={c.macAddress} ip={c.ipAddress} hostname={c.displayName} size={16} />
                            {c.displayName ?? c.ipAddress ?? c.macAddress}
                          </span>
                        </td>
                        <td>{formatBytes(c.txBytes + c.rxBytes)}</td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          </Card>
        )}
      </div>

      {data.newDevices.length > 0 && (
        <Card title="New Devices Seen This Period">
          <div className={styles.tableWrap}>
            <table className={styles.table}>
              <thead><tr><th>Device</th><th>IP address</th><th>First seen</th></tr></thead>
              <tbody>
                {data.newDevices.map((nd) => {
                  return (
                    <tr key={nd.macAddress}>
                      <td>
                        <span className={styles.cellWithIcon}>
                          <ClientIcon mac={nd.macAddress} hostname={nd.displayName} size={16} />
                          {nd.displayName ?? nd.macAddress}
                        </span>
                      </td>
                      <td className="mono">{nd.ipAddress ?? '\u2014'}</td>
                      <td>{new Date(nd.firstSeenAt).toLocaleString()}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </Card>
      )}

      {data.outages.length > 0 && (
        <Card title="Outage Events">
          <div className={styles.tableWrap}>
            <table className={styles.table}>
              <thead><tr><th>Started</th><th>Ended</th><th>Duration</th></tr></thead>
              <tbody>
                {data.outages.map((o, i) => (
                  <tr key={i}>
                    <td><MdiIcon path={mdiAlertCircleOutline} size={14} className={styles.outageIcon} /> {new Date(o.startedAt).toLocaleString()}</td>
                    <td>{new Date(o.endedAt).toLocaleString()}</td>
                    <td>{o.durationMinutes.toFixed(0)} min</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </Card>
      )}

      {data.outageCount === 0 && data.uptimePercent != null && (
        <div className={styles.allGood}>
          <MdiIcon path={mdiCheckCircleOutline} size={16} /> No connectivity interruptions this period.
        </div>
      )}
    </>
  );
}
