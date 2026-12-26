import { useState, useRef, useCallback, useEffect } from 'react';

/**
 * Drag-to-resize column widths, persisted to localStorage.
 *
 * @param storageKey  Unique key for localStorage persistence.
 * @param defaults    Initial pixel widths for each column.
 *
 * Returns:
 *   widths      — current pixel widths array (use on <col style={{ width }}>)
 *   startResize — call onMouseDown of the resize handle, passing column index
 *   activeCol   — index of the column currently being dragged (or -1)
 */
export function useResizableColumns(storageKey: string, defaults: number[]) {
  const [widths, setWidths] = useState<number[]>(() => {
    try {
      const raw = localStorage.getItem(storageKey);
      if (raw) {
        const parsed: unknown = JSON.parse(raw);
        if (Array.isArray(parsed) && parsed.length === defaults.length && parsed.every(v => typeof v === 'number'))
          return parsed as number[];
      }
    } catch { /* ignore */ }
    return defaults;
  });

  const [activeCol, setActiveCol] = useState(-1);
  const widthsRef = useRef(widths);

  useEffect(() => { widthsRef.current = widths; });

  useEffect(() => {
    try { localStorage.setItem(storageKey, JSON.stringify(widths)); } catch { /* ignore */ }
  }, [storageKey, widths]);

  const startResize = useCallback((colIndex: number, e: React.MouseEvent) => {
    e.preventDefault();
    e.stopPropagation();

    const startX = e.clientX;
    const startWidth = widthsRef.current[colIndex];
    setActiveCol(colIndex);
    document.body.classList.add('col-resizing');

    function onMouseMove(ev: MouseEvent) {
      const delta = ev.clientX - startX;
      const newWidth = Math.max(40, startWidth + delta);
      setWidths(prev => {
        const next = [...prev];
        next[colIndex] = newWidth;
        return next;
      });
    }

    function onMouseUp() {
      setActiveCol(-1);
      document.body.classList.remove('col-resizing');
      window.removeEventListener('mousemove', onMouseMove);
      window.removeEventListener('mouseup', onMouseUp);
      // The browser follows this with a click, on the handle or the header it was released on: don't sort
      const swallowClick = (ev: MouseEvent) => ev.stopPropagation();
      window.addEventListener('click', swallowClick, { capture: true, once: true });
      setTimeout(() => window.removeEventListener('click', swallowClick, { capture: true }));
    }

    window.addEventListener('mousemove', onMouseMove);
    window.addEventListener('mouseup', onMouseUp);
  }, []);

  return { widths, startResize, activeCol };
}
