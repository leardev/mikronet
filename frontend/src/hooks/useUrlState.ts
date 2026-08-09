import { useCallback, useMemo } from 'react';
import { useSearchParams } from 'react-router';

/**
 * Page state kept in the URL query string so selections/tabs survive a page reload
 * while the underlying data keeps refreshing.
 */
export function useUrlState<T extends string = string>(
    key: string,
    defaultValue?: T,
): [T | null, (value: T | null) => void] {
    const [params, setParams] = useSearchParams();
    const value = (params.get(key) as T | null) ?? defaultValue ?? null;

    const setValue = useCallback((next: T | null) => {
        setParams(prev => {
            const updated = new URLSearchParams(prev);
            if (next === null || next === '' || next === defaultValue) updated.delete(key);
            else updated.set(key, next);
            return updated;
        }, { replace: true });
    }, [key, defaultValue, setParams]);

    return [value, setValue];
}

/** Updates several URL params in one history entry. Pass `null` to remove a param. */
export function useSetUrlState(): (updates: Record<string, string | null>) => void {
    const [, setParams] = useSearchParams();

    return useCallback((updates: Record<string, string | null>) => {
        setParams(prev => {
            const updated = new URLSearchParams(prev);
            for (const [key, value] of Object.entries(updates)) {
                if (value === null || value === '') updated.delete(key);
                else updated.set(key, value);
            }
            return updated;
        }, { replace: true });
    }, [setParams]);
}

/** Multi-value variant of {@link useUrlState} — persists a set of selections as a comma-separated URL param. */
export function useUrlArrayState(key: string): [Set<string>, (next: Set<string>) => void] {
    const [raw, setRaw] = useUrlState(key);
    const value = useMemo(() => new Set(raw ? raw.split(',').filter(Boolean) : []), [raw]);

    const setValue = useCallback((next: Set<string>) => {
        setRaw(next.size === 0 ? null : [...next].join(','));
    }, [setRaw]);

    return [value, setValue];
}

/** Numeric variant of {@link useUrlState}. Non-numeric values in the URL are ignored. */
export function useUrlNumberState(key: string): [number | null, (value: number | null) => void] {
    const [raw, setRaw] = useUrlState(key);
    const parsed = raw === null ? null : Number(raw);
    const value = parsed === null || Number.isNaN(parsed) ? null : parsed;

    const setValue = useCallback((next: number | null) => {
        setRaw(next === null ? null : String(next));
    }, [setRaw]);

    return [value, setValue];
}
