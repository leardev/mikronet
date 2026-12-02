import { useCallback, useMemo } from 'react';
import { useNavigate, useSearchParams } from 'react-router';
import { useIsMobile } from './useIsMobile';

/** Marks a history entry pushed by opening a detail sheet on mobile (see {@link useDetailSelection}). */
interface SheetEntryState { detailSheet: true }

/**
 * The router state of the current history entry, read at call time. Replacing the URL keeps it, so an
 * entry pushed for a detail sheet stays recognisable while its tabs change.
 */
function currentRouterState(): unknown {
    return (window.history.state as { usr?: unknown } | null)?.usr ?? null;
}

function isSheetEntry(): boolean {
    const state = currentRouterState();
    return typeof state === 'object' && state !== null && (state as Partial<SheetEntryState>).detailSheet === true;
}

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
        }, { replace: true, state: currentRouterState() });
    }, [key, defaultValue, setParams]);

    return [value, setValue];
}

/**
 * Updates several URL params in one history entry. Pass `null` to remove a param. With `push`, the
 * change gets a new history entry instead of replacing the current one.
 */
export function useSetUrlState(): (updates: Record<string, string | null>, options?: { push?: boolean }) => void {
    const [, setParams] = useSearchParams();

    return useCallback((updates: Record<string, string | null>, options?: { push?: boolean }) => {
        setParams(prev => {
            const updated = new URLSearchParams(prev);
            for (const [key, value] of Object.entries(updates)) {
                if (value === null || value === '') updated.delete(key);
                else updated.set(key, value);
            }
            return updated;
        }, options?.push
            ? { state: { detailSheet: true } satisfies SheetEntryState }
            : { replace: true, state: currentRouterState() });
    }, [setParams]);
}

/**
 * Opens and closes a detail view whose selection lives in the URL. On mobile the detail is a full-screen
 * sheet, so opening it pushes a history entry: the phone's Back button then closes the sheet, and closing
 * it from the page steps back to the list's entry. On desktop both just replace the URL.
 */
export function useDetailSelection(): {
    open: (updates: Record<string, string | null>) => void;
    close: (updates: Record<string, string | null>) => void;
} {
    const isMobile = useIsMobile();
    const setUrlState = useSetUrlState();
    const navigate = useNavigate();

    return useMemo(() => ({
        // Switching between details while a sheet is open replaces its entry, so Back still returns to the list
        open: (updates: Record<string, string | null>) => setUrlState(updates, { push: isMobile && !isSheetEntry() }),
        close: (updates: Record<string, string | null>) => {
            if (isSheetEntry()) navigate(-1);
            else setUrlState(updates);
        },
    }), [isMobile, setUrlState, navigate]);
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
