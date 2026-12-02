/**
 * A multiselect filter that can also exclude values. It is one set of strings, so it fits
 * useUrlArrayState unchanged: a plain value is included, a value with EXCLUDE_PREFIX is excluded
 * (`?protocol=TCP,!UDP`). With no included values every value passes except the excluded ones.
 */
export const EXCLUDE_PREFIX = '!';

export type FilterState = 'include' | 'exclude' | 'none';

export function excluded(value: string): string {
  return EXCLUDE_PREFIX + value;
}

export function filterStateOf(set: Set<string>, value: string): FilterState {
  if (set.has(excluded(value))) return 'exclude';
  return set.has(value) ? 'include' : 'none';
}

/** Copy of `set` with `value` put into `state` (and out of the other one). */
export function withFilterState(set: Set<string>, value: string, state: FilterState): Set<string> {
  const next = new Set(set);
  next.delete(value);
  next.delete(excluded(value));
  if (state === 'include') next.add(value);
  else if (state === 'exclude') next.add(excluded(value));
  return next;
}

/** The included values alone, without the excluded ones. */
export function includedValues(set: Set<string>): string[] {
  return [...set].filter(v => !v.startsWith(EXCLUDE_PREFIX));
}

/** Every value the filter mentions, included or excluded, without the prefix. */
export function mentionedValues(set: Set<string>): string[] {
  return [...set].map(v => (v.startsWith(EXCLUDE_PREFIX) ? v.slice(EXCLUDE_PREFIX.length) : v));
}

/**
 * A test for one value, built once per filter change. A missing value (a flow without a country)
 * fails an include filter but passes an exclude filter.
 */
export function filterMatcher(set: Set<string>): (value: string | null | undefined) => boolean {
  if (set.size === 0) return () => true;
  const include = new Set<string>();
  const exclude = new Set<string>();
  for (const v of set) {
    if (v.startsWith(EXCLUDE_PREFIX)) exclude.add(v.slice(EXCLUDE_PREFIX.length));
    else include.add(v);
  }
  return value => {
    if (value == null || value === '') return include.size === 0;
    if (exclude.has(value)) return false;
    return include.size === 0 || include.has(value);
  };
}
