import { mdiHeartPulse, mdiEthernet, mdiVpn, mdiSitemap, mdiSpeedometer, mdiWallFire } from '@mdi/js';
import type { AreaCopy } from './shared';

const switchHint = 'Change Mode to Router in the device settings to collect it.';

/** UI copy of every area state (§3.1). `{type}` is replaced with the device type name. */
export function areaCopy(area: 'health' | 'ports' | 'vpn' | 'routing' | 'queues' | 'firewall', typeName: string, model?: string | null): AreaCopy {
  switch (area) {
    case 'health':
      return {
        icon: mdiHeartPulse,
        name: 'hardware health',
        waiting: 'MikroNet reads hardware sensors every minute.',
        notConfigured: ['No hardware sensors on this device', `${model || 'This model'} doesn't report temperature, voltage, power supply or fan readings. That's normal for virtual routers (CHR) and some small models.`],
        notCollected: ['Hardware health isn\'t collected', ''],
        unsupported: [`Hardware health isn't available for ${typeName} devices`, 'MikroNet reads hardware sensors from RouterOS only.'],
        unavailable: 'Couldn\'t read hardware health',
      };
    case 'ports':
      return {
        icon: mdiEthernet,
        name: 'ports',
        waiting: 'MikroNet reads port statistics every minute.',
        notCollected: ['Port details aren\'t collected', ''],
        unsupported: [`Port details aren't available for ${typeName} devices.`, 'MikroNet reads ports from RouterOS only.'],
        unavailable: 'Couldn\'t read interfaces',
      };
    case 'vpn':
      return {
        icon: mdiVpn,
        name: 'VPN status',
        waiting: 'MikroNet reads VPN status every 30 seconds.',
        notConfigured: ['No VPN configured on this router', 'MikroNet shows WireGuard peers, IPsec peers and PPP sessions here once they exist on the router.'],
        notCollected: ['VPN status isn\'t collected for devices added as Switch.', switchHint],
        unsupported: [`VPN status isn't available for ${typeName} devices.`, 'MikroNet reads VPN status from RouterOS only.'],
        unavailable: 'VPN status isn\'t available',
      };
    case 'routing':
      return {
        icon: mdiSitemap,
        name: 'routing protocol status',
        waiting: 'MikroNet reads routing protocol status every 30 seconds.',
        notConfigured: ['No BGP or OSPF on this router', 'BGP sessions and OSPF neighbors appear here once they\'re configured.'],
        notCollected: ['Routing isn\'t collected for devices added as Switch.', switchHint],
        unsupported: [`Routing isn't available for ${typeName} devices.`, 'MikroNet reads routing from RouterOS only.'],
        unavailable: 'Routing isn\'t available',
      };
    case 'queues':
      return {
        icon: mdiSpeedometer,
        name: 'queue statistics',
        waiting: 'MikroNet reads queue statistics every 30 seconds.',
        notConfigured: ['No queues on this router', 'Simple queues and queue trees appear here once they exist. Queues created automatically (by DHCP or PPP) aren\'t shown.'],
        notCollected: ['Queues aren\'t collected for devices added as Switch.', switchHint],
        unsupported: [`Queues aren't available for ${typeName} devices.`, 'MikroNet reads queues from RouterOS only.'],
        unavailable: 'Couldn\'t read queues',
      };
    case 'firewall':
      return {
        icon: mdiWallFire,
        name: 'firewall counters',
        waiting: 'MikroNet reads firewall counters every minute.',
        notConfigured: ['No firewall filter rules on this router.', ''],
        notCollected: ['Firewall counters aren\'t collected for devices added as Switch.', switchHint],
        unsupported: [`Firewall counters aren't available for ${typeName} devices.`, 'MikroNet reads firewall counters from RouterOS only.'],
        unavailable: 'Couldn\'t read firewall rules',
      };
  }
}
