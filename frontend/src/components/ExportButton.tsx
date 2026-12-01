import { useState, useRef, useEffect } from 'react';
import { MdiIcon } from './MdiIcon';
import { mdiDownload } from '@mdi/js';
import { Button } from './ui';
import { useToast } from '../hooks/useToast';
import { downloadFile } from '../api';
import styles from './ExportButton.module.css';

interface ExportButtonProps {
  csvUrl: string;
  jsonUrl?: string;
  label?: string;
}

export function ExportButton({ csvUrl, jsonUrl, label = 'Export' }: ExportButtonProps) {
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const wrapperRef = useRef<HTMLDivElement>(null);
  const toast = useToast();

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

  // The href stays for discoverability, but the transfer has to go through fetch so the bearer
  // token is sent — a plain link is answered with 401 when an auth proxy fronts the API.
  const handleDownload = async (e: React.MouseEvent, url: string) => {
    e.preventDefault();
    setOpen(false);
    setBusy(true);
    try {
      await downloadFile(url);
    } catch (err) {
      toast.error(`Export failed: ${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className={styles.wrapper} ref={wrapperRef}>
      <Button variant="secondary" size="small" disabled={busy} onClick={() => setOpen(o => !o)}>
        <MdiIcon path={mdiDownload} size={14} /> {label}
      </Button>
      {open && (
        <div className={styles.dropdown}>
          <a className={styles.option} href={csvUrl} download onClick={e => handleDownload(e, csvUrl)}>
            CSV
          </a>
          {jsonUrl && (
            <a className={styles.option} href={jsonUrl} download onClick={e => handleDownload(e, jsonUrl)}>
              JSON
            </a>
          )}
        </div>
      )}
    </div>
  );
}
