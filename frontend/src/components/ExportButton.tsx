import { useState, useRef, useEffect } from 'react';
import { MdiIcon } from './MdiIcon';
import { mdiDownload } from '@mdi/js';
import { Button } from './ui';
import styles from './ExportButton.module.css';

interface ExportButtonProps {
  csvUrl: string;
  jsonUrl?: string;
  label?: string;
}

export function ExportButton({ csvUrl, jsonUrl, label = 'Export' }: ExportButtonProps) {
  const [open, setOpen] = useState(false);
  const wrapperRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const handler = (e: MouseEvent) => {
      if (wrapperRef.current && !wrapperRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    document.addEventListener('mousedown', handler);
    return () => document.removeEventListener('mousedown', handler);
  }, [open]);

  return (
    <div className={styles.wrapper} ref={wrapperRef}>
      <Button variant="secondary" size="small" onClick={() => setOpen(o => !o)}>
        <MdiIcon path={mdiDownload} size={14} /> {label}
      </Button>
      {open && (
        <div className={styles.dropdown}>
          <a className={styles.option} href={csvUrl} download onClick={() => setOpen(false)}>
            CSV
          </a>
          {jsonUrl && (
            <a className={styles.option} href={jsonUrl} download onClick={() => setOpen(false)}>
              JSON
            </a>
          )}
        </div>
      )}
    </div>
  );
}
