import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { mdiMagnify, mdiChevronDown, mdiCheck, mdiClose, mdiCancel } from '@mdi/js';
import { MdiIcon } from './MdiIcon';
import type { ReactNode } from 'react';
import { EXCLUDE_PREFIX, filterStateOf, withFilterState, type FilterState } from './filterSet';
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
  /**
   * Each option also gets an exclude button: excluded values are kept in `selected` with the
   * filterSet prefix (`!UDP`), so read the set with filterMatcher rather than `has`.
   */
  allowExclude?: boolean;
}

/**
 * Multiselect dropdown with a search field — checked options stay pinned above the search results.
 * Clicking an option includes it; with `allowExclude` its ⊘ button excludes it instead, and
 * clicking a marked option (✓ or ✕) clears it.
 */
export function FilterCombobox({ label, options, selected, onChange, placeholder, className, allowExclude }: FilterComboboxProps) {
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

  function setState(value: string, state: FilterState) {
    onChange(withFilterState(selected, value, state));
  }

  const q = search.trim().toLowerCase();
  const excludeCount = allowExclude ? [...selected].filter(v => v.startsWith(EXCLUDE_PREFIX)).length : 0;
  const includeCount = selected.size - excludeCount;
  const count = selected.size;
  const stateOf = useCallback(
    (value: string): FilterState => (allowExclude ? filterStateOf(selected, value) : selected.has(value) ? 'include' : 'none'),
    [selected, allowExclude],
  );

  // Marked options always stay visible; the others are filtered by the search query.
  const checkedItems = useMemo(() => options.filter(o => stateOf(o.value) !== 'none'), [options, stateOf]);
  const uncheckedItems = useMemo(
    () => options.filter(o => stateOf(o.value) === 'none' && (!q || o.label.toLowerCase().includes(q) || o.sublabel?.toLowerCase().includes(q))),
    [options, stateOf, q],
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
        {includeCount > 0 && <span className={styles.countBadge} aria-label={`${includeCount} included`}>{includeCount}</span>}
        {excludeCount > 0 && <span className={`${styles.countBadge} ${styles.countBadgeExclude}`} aria-label={`${excludeCount} excluded`}>−{excludeCount}</span>}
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
              {[...checkedItems, ...uncheckedItems].map((o, i) => (
                <FilterOption
                  key={o.value}
                  option={o}
                  state={stateOf(o.value)}
                  allowExclude={!!allowExclude}
                  divider={showDivider && i === checkedItems.length}
                  onChange={state => setState(o.value, state)}
                />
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

interface FilterOptionProps {
  option: FilterComboboxOption;
  state: FilterState;
  allowExclude: boolean;
  divider: boolean;
  onChange: (state: FilterState) => void;
}

function FilterOption({ option, state, allowExclude, divider, onChange }: FilterOptionProps) {
  const excludedNow = state === 'exclude';
  return (
    <>
      {divider && <li className={styles.divider} />}
      <li className={styles.optionRow}>
        <label className={`${styles.option} ${excludedNow ? styles.optionExcluded : ''}`}>
          <input
            type="checkbox"
            checked={state !== 'none'}
            onChange={() => onChange(state === 'none' ? 'include' : 'none')}
            className={styles.hiddenCheckbox}
            aria-label={excludedNow ? `${option.label} (excluded)` : undefined}
          />
          <span className={`${styles.checkbox} ${state === 'include' ? styles.checkboxChecked : ''} ${excludedNow ? styles.checkboxExcluded : ''}`}>
            {state === 'include' && <MdiIcon path={mdiCheck} size={11} />}
            {excludedNow && <MdiIcon path={mdiClose} size={11} />}
          </span>
          {option.icon && <span className={styles.optionIcon}>{option.icon}</span>}
          <span className={styles.optionText}>
            <span className={styles.optionLabel}>{option.label}</span>
            {option.sublabel && <span className={styles.optionSublabel}>{option.sublabel}</span>}
          </span>
        </label>
        {allowExclude && (
          <button
            type="button"
            className={`${styles.excludeButton} ${excludedNow ? styles.excludeButtonActive : ''}`}
            aria-pressed={excludedNow}
            aria-label={excludedNow ? `Stop excluding ${option.label}` : `Exclude ${option.label}`}
            title={excludedNow ? 'Stop excluding' : 'Exclude'}
            onClick={() => onChange(excludedNow ? 'none' : 'exclude')}
          >
            <MdiIcon path={mdiCancel} size={13} />
          </button>
        )}
      </li>
    </>
  );
}
