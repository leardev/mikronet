import { useSyncExternalStore } from 'react';

/**
 * When the mobile layout applies: narrow screens, and phones held sideways (wide, but only about 400px
 * tall). The stylesheets repeat this condition in their mobile media queries; keep them the same.
 */
export const MOBILE_QUERY = '(max-width: 767px), (max-height: 500px) and (pointer: coarse)';

export function useIsMobile() {
  return useSyncExternalStore(
    (callback) => {
      const mq = window.matchMedia(MOBILE_QUERY);
      mq.addEventListener('change', callback);
      return () => mq.removeEventListener('change', callback);
    },
    () => window.matchMedia(MOBILE_QUERY).matches,
    () => false,
  );
}
