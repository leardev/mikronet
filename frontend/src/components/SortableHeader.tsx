import { ChevronUp, ChevronDown } from 'lucide-react';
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
}: SortableHeaderProps<K>) {
  const active = sortKey === sortId;
  return (
    <th
      className={`${styles.sortable} ${align === 'right' ? styles.thRight : ''}`}
      onClick={() => onToggleSort(sortId)}
    >
      <span className={styles.thContent}>
        {label}
        {active && (sortDir === 'asc' ? <ChevronUp size={12} /> : <ChevronDown size={12} />)}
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
