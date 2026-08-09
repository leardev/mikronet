import { useEffect, useMemo, useRef, useState } from 'react';
import { mdiMagnify, mdiChevronDown, mdiCheck } from '@mdi/js';
import { MdiIcon } from './MdiIcon';
import type { ReactNode } from 'react';
import styles from './FilterCombobox.module.css';

export interface FilterComboboxOption {
  value: string;
  label: string;
  sublabel?: string;
  icon?: ReactNode;
}

interface FilterComboboxProps {
  label: string;
  options: FilterComboboxOption[];
  selected: Set<string>;
  onChange: (next: Set<string>) => void;
  placeholder?: string;
  className?: string;
}

/** Multiselect dropdown with a search field — checked options stay pinned above the search results. */
export function FilterCombobox({ label, options, selected, onChange, placeholder, className }: FilterComboboxProps) {
  const [open, setOpen] = useState(false);
  const [search, setSearch] = useState('');
  const searchRef = useRef<HTMLInputElement>(null);
  const rootRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (open) setTimeout(() => searchRef.current?.focus(), 0);
  }, [open]);

  useEffect(() => {
    if (!open) return;
    function handleClick(e: MouseEvent) {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) close();
    }
    document.addEventListener('mousedown', handleClick);
    return () => document.removeEventListener('mousedown', handleClick);
  }, [open]);

  function close() {
    setOpen(false);
    setSearch('');
  }

  function toggle(value: string) {
    const next = new Set(selected);
    if (next.has(value)) next.delete(value);
    else next.add(value);
    onChange(next);
  }

  const q = search.trim().toLowerCase();
  const count = selected.size;

  // Checked options always stay visible; unchecked ones are filtered by the search query.
  const checkedItems = useMemo(() => options.filter(o => selected.has(o.value)), [options, selected]);
  const uncheckedItems = useMemo(
    () => options.filter(o => !selected.has(o.value) && (!q || o.label.toLowerCase().includes(q) || o.sublabel?.toLowerCase().includes(q))),
    [options, selected, q],
  );
  const showDivider = checkedItems.length > 0 && uncheckedItems.length > 0;

  return (
    <div ref={rootRef} className={`${styles.wrap} ${className ?? ''}`}>
      <button
        type="button"
        className={`${styles.trigger} ${count > 0 ? styles.triggerActive : ''}`}
        onClick={() => (open ? close() : setOpen(true))}
      >
        <span className={styles.triggerLabel}>{label}</span>
        {count > 0 && <span className={styles.countBadge}>{count}</span>}
        <MdiIcon path={mdiChevronDown} size={12} className={`${styles.chevron} ${open ? styles.chevronOpen : ''}`} />
      </button>

      {open && (
        <div className={styles.panel}>
          <div className={styles.panelHeader}>
            <span className={styles.panelTitle}>Filter by {label.toLowerCase()}</span>
            {count > 0 && <button type="button" className={styles.clearLink} onClick={() => onChange(new Set())}>Clear all</button>}
          </div>

          <div className={styles.searchWrap}>
            <MdiIcon path={mdiMagnify} size={13} className={styles.searchIcon} />
            <input
              ref={searchRef}
              type="search"
              className={styles.searchInput}
              value={search}
              onChange={e => setSearch(e.target.value)}
              placeholder={placeholder ?? `Search ${label.toLowerCase()}...`}
            />
          </div>

          {options.length === 0 ? (
            <p className={styles.emptyMsg}>No options available</p>
          ) : (
            <ul className={styles.list}>
              {checkedItems.map(o => (
                <FilterOption key={o.value} option={o} checked onToggle={() => toggle(o.value)} />
              ))}
              {showDivider && <li className={styles.divider} />}
              {uncheckedItems.map(o => (
                <FilterOption key={o.value} option={o} checked={false} onToggle={() => toggle(o.value)} />
              ))}
              {q && uncheckedItems.length === 0 && checkedItems.length === 0 && (
                <li className={styles.emptyMsg}>No matches</li>
              )}
            </ul>
          )}
        </div>
      )}
    </div>
  );
}

function FilterOption({ option, checked, onToggle }: { option: FilterComboboxOption; checked: boolean; onToggle: () => void }) {
  return (
    <li>
      <label className={styles.option}>
        <input type="checkbox" checked={checked} onChange={onToggle} className={styles.hiddenCheckbox} />
        <span className={`${styles.checkbox} ${checked ? styles.checkboxChecked : ''}`}>
          {checked && <MdiIcon path={mdiCheck} size={11} />}
        </span>
        {option.icon && <span className={styles.optionIcon}>{option.icon}</span>}
        <span className={styles.optionText}>
          <span className={styles.optionLabel}>{option.label}</span>
          {option.sublabel && <span className={styles.optionSublabel}>{option.sublabel}</span>}
        </span>
      </label>
    </li>
  );
}
