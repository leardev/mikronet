import { useIsFetching, useQueryClient } from '@tanstack/react-query';
import { mdiRefresh } from '@mdi/js';
import { MdiIcon } from './MdiIcon';
import { Button } from './ui';
import { OverflowMenuItem, OverflowPortal } from './HeaderOverflow';
import styles from './RefreshButton.module.css';

interface RefreshButtonProps {
    /** Query key prefixes to refetch. When omitted, every query on the page is refetched. */
    queryKeys?: string[];
    label?: string;
    /** Extra work on click, before the queries are refetched (e.g. asking the backend to re-read a device) */
    onRefresh?: () => void;
}

export function RefreshButton({ queryKeys, label, onRefresh }: RefreshButtonProps) {
    const queryClient = useQueryClient();
    const fetching = useIsFetching() > 0;

    function handleRefresh() {
        onRefresh?.();
        if (queryKeys && queryKeys.length > 0) {
            for (const key of queryKeys) queryClient.invalidateQueries({ queryKey: [key] });
        } else {
            queryClient.invalidateQueries();
        }
    }

    return (
        <OverflowPortal
            menu={<OverflowMenuItem icon={mdiRefresh} label={label ?? 'Refresh'} onClick={handleRefresh} />}
            inline={
                <Button variant="secondary" size="small" onClick={handleRefresh} title="Refresh data">
                    <MdiIcon path={mdiRefresh} size={14} className={fetching ? styles.spin : ''} />
                    {label && <span>{label}</span>}
                </Button>
            }
        />
    );
}
