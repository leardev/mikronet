import { type ClientDto } from '../../api';
import { LiveNumber } from '../../components/ui';
import { ClientIcon } from '../../components/ClientIcon';
import { formatBytes, formatBitsPerSec } from '../../utils';
import { MdiIcon } from '../../components/MdiIcon';
import { mdiArrowDown, mdiArrowUp, mdiEthernet, mdiWifi } from '@mdi/js';
import { MobileListRow, Facts } from '../../components/MobileList';
import styles from '../ClientsPage.module.css';
import { VendorLabel } from './VendorLabel';
import { type SortKey, macSuffix, PRIVATE_MAC_HINT, isWirelessClient, getConnectionLabel } from './clientFormat';

/** Mobile list item: name, then address · connection · vendor; current rates (or volume) on the right. */
export function ClientListRow({ client: c, sortKey, onClick }: { client: ClientDto; sortKey: SortKey; onClick: () => void }) {
  const name = c.displayName || c.hostname || c.macAddress;
  const totalBytes = c.txBytes + c.rxBytes;
  const byVolume = sortKey === 'total';
  return (
    <MobileListRow
      onClick={onClick}
      leading={<>
        <span className={`${styles.statusDot} ${c.isConnected ? styles.online : styles.offline}`} />
        <ClientIcon client={c} size={20} />
      </>}
      title={name}
      subtitle={<Facts items={[
        c.ipAddress,
        <span className={styles.connectionInline}>
          <MdiIcon path={isWirelessClient(c) ? mdiWifi : mdiEthernet} size={12} />
          {getConnectionLabel(c)}
        </span>,
        c.macVendor ?? (c.isRandomizedMac ? 'Private address' : null),
      ]} />}
      value={byVolume
        ? (totalBytes > 0 ? <LiveNumber value={totalBytes} format={formatBytes} /> : '—')
        : <span className={styles.download}><MdiIcon path={mdiArrowDown} size={11} /><LiveNumber value={c.rxRate} format={formatBitsPerSec} /></span>}
      subValue={byVolume
        ? <LiveNumber value={c.txRate + c.rxRate} format={formatBitsPerSec} />
        : <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={11} /><LiveNumber value={c.txRate} format={formatBitsPerSec} /></span>}
    />
  );
}

export function ClientRow({ client: c, active, onClick, hiddenCols }: { client: ClientDto; active: boolean; onClick: () => void; hiddenCols: Set<number> }) {
  const name = c.displayName || c.hostname || c.macAddress;
  const suffix = macSuffix(c.macAddress);
  const connectionLabel = getConnectionLabel(c);

  return (
    <tr className={`${styles.clickableRow} ${active ? styles.activeRow : ''}`} onClick={onClick}>
      <td className={styles.nameCell}>
        <span className={`${styles.statusDot} ${styles.nameDot} ${c.isConnected ? styles.online : styles.offline}`} />
        <ClientIcon client={c} size={16} className={styles.nameIcon} />
        <button type="button" className={`${styles.clientName} ${styles.nameButton}`} title={name} aria-expanded={active} onClick={e => { e.stopPropagation(); onClick(); }}>{name}</button>
        {' '}
        <span className={styles.macSuffix}>{suffix}</span>
      </td>
      {!hiddenCols.has(1) && (
        <td className={styles.vendorCell} title={c.macVendor ?? (c.isRandomizedMac ? PRIVATE_MAC_HINT : '')}>
          <VendorLabel client={c} />
        </td>
      )}
      <td className={styles.connectionCell}>
        <span className={styles.connectionIcon}>
          {c.isWired === false ? <MdiIcon path={mdiWifi} size={12} /> : <MdiIcon path={mdiEthernet} size={12} />}
        </span>
        {connectionLabel}
      </td>
      <td className={`${styles.ipCell} mono`}>
        <div className={styles.ipCellContent}>
          <span className={styles.ipCellText}>{c.ipAddress ?? '—'}</span>
          {c.ipv6Address && (() => {
            const addrs = c.ipv6Address!.split(',');
            return <span className={styles.ipv6Badge} title={addrs.join('\n')}>+{addrs.length} IP</span>;
          })()}
        </div>
      </td>
      {!hiddenCols.has(4) && (
        <td className={`${styles.bandwidthCell} mono`}>
          <LiveNumber value={c.txRate + c.rxRate} format={formatBitsPerSec} />
        </td>
      )}
      {!hiddenCols.has(5) && (
        <td className={`${styles.bandwidthCell} mono`}>
          {(c.txBytes + c.rxBytes) > 0 ? <LiveNumber value={c.txBytes + c.rxBytes} format={formatBytes} /> : '—'}
        </td>
      )}
      <td className={`${styles.bandwidthCell} mono`}>
        <span className={styles.download}>
          <MdiIcon path={mdiArrowDown} size={11} />
          <LiveNumber value={c.rxRate} format={formatBitsPerSec} />
        </span>
      </td>
      <td className={`${styles.bandwidthCell} mono`}>
        <span className={styles.upload}>
          <MdiIcon path={mdiArrowUp} size={11} />
          <LiveNumber value={c.txRate} format={formatBitsPerSec} />
        </span>
      </td>
    </tr>
  );
}
