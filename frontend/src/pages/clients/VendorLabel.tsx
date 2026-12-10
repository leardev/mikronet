import { type ClientDto } from '../../api';
import { VendorIcon } from '../../components/AppIcons';
import styles from '../ClientsPage.module.css';
import { PRIVATE_MAC_HINT } from './clientFormat';

export function VendorLabel({ client }: { client: ClientDto }) {
  if (client.macVendor) {
    return (
      <span className={styles.vendorInner}>
        <VendorIcon vendor={client.macVendor} size={14} />
        {client.macVendor}
      </span>
    );
  }
  if (client.isRandomizedMac) {
    return <span className={styles.vendorPrivate} title={PRIVATE_MAC_HINT}>Private address</span>;
  }
  return <>—</>;
}
