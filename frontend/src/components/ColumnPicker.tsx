import { useEffect, useRef, useState } from 'react';
import { mdiChevronDown, mdiCheck } from '@mdi/js';
import { MdiIcon } from './MdiIcon';
import styles from './FilterCombobox.module.css';

export interface ColumnOption<Id extends string = string> {
    id: Id;
    label: string;
}

interface ColumnPickerProps<Id extends string> {
    label?: string;
    columns: readonly ColumnOption<Id>[];
    visible: Set<Id>;
    onChange: (next: Set<Id>) => void;
}

/** Dropdown that toggles which table columns are shown. The last visible column can't be turned off. */
export function ColumnPicker<Id extends string>({ label = 'Columns', columns, visible, onChange }: ColumnPickerProps<Id>) {
    const [open, setOpen] = useState(false);
    const rootRef = useRef<HTMLDivElement>(null);

    useEffect(() => {
        if (!open) return;
        function handleClick(e: MouseEvent) {
            if (rootRef.current && !rootRef.current.contains(e.target as Node)) setOpen(false);
        }
        document.addEventListener('mousedown', handleClick);
        return () => document.removeEventListener('mousedown', handleClick);
    }, [open]);

    const hidden = columns.length - columns.filter(c => visible.has(c.id)).length;

    function toggle(id: Id) {
        const next = new Set(visible);
        if (next.has(id)) {
            if (next.size === 1) return;
            next.delete(id);
        } else {
            next.add(id);
        }
        onChange(next);
    }

    return (
        <div ref={rootRef} className={styles.wrap}>
            <button
                type="button"
                className={`${styles.trigger} ${hidden > 0 ? styles.triggerActive : ''}`}
                onClick={() => setOpen(o => !o)}
            >
                <span className={styles.triggerLabel}>{label}</span>
                {hidden > 0 && <span className={styles.countBadge}>{hidden}</span>}
                <MdiIcon path={mdiChevronDown} size={12} className={`${styles.chevron} ${open ? styles.chevronOpen : ''}`} />
            </button>

            {open && (
                <div className={styles.panel}>
                    <div className={styles.panelHeader}>
                        <span className={styles.panelTitle}>Visible columns</span>
                        {hidden > 0 && (
                            <button type="button" className={styles.clearLink} onClick={() => onChange(new Set(columns.map(c => c.id)))}>
                                Show all
                            </button>
                        )}
                    </div>
                    <ul className={styles.list}>
                        {columns.map(c => {
                            const checked = visible.has(c.id);
                            return (
                                <li key={c.id}>
                                    <label className={styles.option}>
                                        <input type="checkbox" checked={checked} onChange={() => toggle(c.id)} className={styles.hiddenCheckbox} />
                                        <span className={`${styles.checkbox} ${checked ? styles.checkboxChecked : ''}`}>
                                            {checked && <MdiIcon path={mdiCheck} size={11} />}
                                        </span>
                                        <span className={styles.optionText}>
                                            <span className={styles.optionLabel}>{c.label}</span>
                                        </span>
                                    </label>
                                </li>
                            );
                        })}
                    </ul>
                </div>
            )}
        </div>
    );
}
