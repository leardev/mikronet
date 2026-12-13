import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { mdiRefresh, mdiDownload } from '@mdi/js';
import { api, errorMessage } from '../../api';
import { Card, Button, SkeletonTable, LoadError } from '../../components/ui';
import { MdiIcon } from '../../components/MdiIcon';
import { useToast } from '../../hooks/useToast';
import styles from '../SecurityPage.module.css';
import { SeverityIcon } from './SeverityIcon';
import { formatDateTime } from './shared';

export function RulesTab({ isAdmin }: { isAdmin: boolean }) {
  const queryClient = useQueryClient();
  const toast = useToast();
  const { data: rules, isLoading, error, refetch } = useQuery({ queryKey: ['ids', 'rules'], queryFn: () => api.getIdsRules() });
  const { data: status } = useQuery({ queryKey: ['ids', 'rules', 'status'], queryFn: () => api.getIdsRuleStatus(), refetchInterval: 30_000 });

  const reload = useMutation({
    mutationFn: () => api.reloadIdsRules(),
    onSuccess: (next) => {
      void queryClient.invalidateQueries({ queryKey: ['ids', 'rules'] });
      if (next.error) toast.error('Rules file rejected — previous rules stay active');
      else toast.success(next.exists ? 'Rules reloaded' : 'No override file — using the built-in rules');
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  const download = useMutation({
    mutationFn: () => api.downloadEffectiveIdsRules(),
    onError: (e) => toast.error(errorMessage(e)),
  });

  return (
    <>
      <Card
        title="Rules file"
        actions={
          <>
            <Button size="small" variant="secondary" disabled={download.isPending} onClick={() => download.mutate()}>
              <MdiIcon path={mdiDownload} size={14} /> Effective rules
            </Button>
            {isAdmin && (
              <Button size="small" variant="secondary" disabled={reload.isPending} onClick={() => reload.mutate()}>
                <MdiIcon path={mdiRefresh} size={14} /> Reload
              </Button>
            )}
          </>
        }
      >
        <p className={styles.muted}>
          Rules, thresholds and lists come from the built-in <span className="mono">ids-rules.json</span>.
          {status?.path
            ? <> Overrides in <span className="mono">{status.path}</span> are merged on top and picked up within seconds of saving.</>
            : <> Set <span className="mono">Ids__RulesFile</span> to a file path to override them.</>}
          {' '}An override patches a rule by id, e.g. <span className="mono">{'{"rules": [{"id": "dns-bypass", "exclude": [{"client": ["dc01"]}]}]}'}</span>.
          Download the effective rules for the full format and every field.
        </p>
        {status && (
          <p className={styles.muted}>
            {status.path == null ? 'No override file configured.'
              : !status.exists ? 'Override file not present — built-in rules active.'
              : `Override loaded ${formatDateTime(status.loadedAt)}, customising ${status.customizedRules.length} rule${status.customizedRules.length === 1 ? '' : 's'}.`}
          </p>
        )}
        {status?.error && (
          <div className={styles.rulesError} role="alert">
            <strong>Override file rejected, previous rules stay active.</strong>
            <span className="mono">{status.error}</span>
          </div>
        )}
      </Card>

      <Card title="Rules">
        {isLoading ? <SkeletonTable cols={4} rows={8} /> : error && !rules ? (
          <LoadError what="rules" error={error} onRetry={() => void refetch()} />
        ) : (
          <div className={styles.tableWrap}>
            <table className={styles.table}>
              <thead>
                <tr>
                  <th>Rule</th>
                  <th>Source</th>
                  <th>Severity</th>
                  <th>State</th>
                </tr>
              </thead>
              <tbody>
                {rules?.map(r => (
                  <tr key={r.id} className={`${styles.staticRow} ${r.enabled ? '' : styles.ruleDisabled}`}>
                    <td className={styles.titleCell}>
                      <div className={styles.incTitle}>
                        {r.title} <span className={`mono ${styles.ruleId}`}>{r.id}</span>
                      </div>
                      <div className={styles.incDetail}>{r.description}</div>
                    </td>
                    <td>{r.source}</td>
                    <td><SeverityIcon severity={r.defaultSeverity} /></td>
                    <td>
                      <div className={styles.ruleTags}>
                        <span className={styles.ruleTag}>{r.enabled ? 'Enabled' : 'Disabled'}</span>
                        {r.customized && <span className={styles.ruleTag}>Customised</span>}
                        {r.muted && <span className={styles.ruleTag}>Muted</span>}
                      </div>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Card>
    </>
  );
}
