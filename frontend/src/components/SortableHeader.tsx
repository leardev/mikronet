import { mdiChevronUp, mdiChevronDown } from '@mdi/js';
import { MdiIcon } from './MdiIcon';
import styles from './SortableHeader.module.css';

interface SortableHeaderProps<K extends string = string> {
  label: string;
  sortId: K;
  align?: 'right';
  sortKey: K;
  sortDir: 'asc' | 'desc';
  onToggleSort: (key: K) => void;
  colIndex?: number;
  activeCol?: number;
  onStartResize?: (colIndex: number, e: React.MouseEvent) => void;
  className?: string;
  /** Sorting is turned off (the header still shows the label) */
  disabled?: boolean;
}

export function SortableHeader<K extends string>({
  label,
  sortId,
  align,
  sortKey,
  sortDir,
  onToggleSort,
  colIndex,
  activeCol,
  onStartResize,
  className,
  disabled,
}: SortableHeaderProps<K>) {
  const active = sortKey === sortId && !disabled;
  return (
    <th
      className={`${disabled ? '' : styles.sortable} ${align === 'right' ? styles.thRight : ''} ${className ?? ''}`}
      onClick={disabled ? undefined : () => onToggleSort(sortId)}
      aria-sort={active ? (sortDir === 'asc' ? 'ascending' : 'descending') : undefined}
    >
      <span className={styles.thContent}>
        {label}
        {active && (sortDir === 'asc' ? <MdiIcon path={mdiChevronUp} size={12} /> : <MdiIcon path={mdiChevronDown} size={12} />)}
      </span>
      {colIndex != null && onStartResize && (
        <span
          className={`col-resizer${activeCol === colIndex ? ' col-resizer-active' : ''}`}
          onMouseDown={e => onStartResize(colIndex, e)}
        />
      )}
    </th>
  );
}

interface ColHeaderProps {
  label: string;
  colIndex: number;
  activeCol: number;
  onStartResize: (colIndex: number, e: React.MouseEvent) => void;
}

export function ColHeader({ label, colIndex, activeCol, onStartResize }: ColHeaderProps) {
  return (
    <th>
      {label}
      <span
        className={`col-resizer${activeCol === colIndex ? ' col-resizer-active' : ''}`}
        onMouseDown={e => onStartResize(colIndex, e)}
      />
    </th>
  );
}
