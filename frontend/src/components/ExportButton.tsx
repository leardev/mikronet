import { useState, useRef, useEffect } from 'react';
import { MdiIcon } from './MdiIcon';
import { mdiCodeJson, mdiDownload, mdiFileDelimitedOutline } from '@mdi/js';
import { Button } from './ui';
import { OverflowMenuItem, useOverflowMenu } from './HeaderOverflow';
import { createPortal } from 'react-dom';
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
  const overflow = useOverflowMenu();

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
    await download(url);
  };

  async function download(url: string) {
    setBusy(true);
    try {
      await downloadFile(url);
    } catch (err) {
      toast.error(`Export failed: ${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setBusy(false);
    }
  }

  // Mobile page header: one menu item per format in the top bar's menu
  if (overflow) {
    return createPortal(
      <>
        <OverflowMenuItem icon={mdiFileDelimitedOutline} label={`${label} CSV`} disabled={busy} onClick={() => download(csvUrl)} />
        {jsonUrl && <OverflowMenuItem icon={mdiCodeJson} label={`${label} JSON`} disabled={busy} onClick={() => download(jsonUrl)} />}
      </>,
      overflow.target,
    );
  }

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
