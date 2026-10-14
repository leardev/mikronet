import { mdiRouterWireless, mdiLan, mdiServerNetwork, mdiWifiStrengthOutline, mdiEarth, mdiLanConnect, mdiHelpCircleOutline, mdiServer } from '@mdi/js';

/* ---- Device type enum values ---- */
export const DeviceTypes = {
  RouterOsRouter: 'RouterOsRouter',
  RouterOsSwitch: 'RouterOsSwitch',
  TpLinkSwitch: 'TpLinkSwitch',
  SwitchOsSwitch: 'SwitchOsSwitch',
} as const;

export type DeviceType = (typeof DeviceTypes)[keyof typeof DeviceTypes];

/* ---- Display labels ---- */
const DEVICE_TYPE_LABELS: Record<string, string> = {
  RouterOsRouter: 'RouterOS Router',
  RouterOsSwitch: 'RouterOS Switch',
  TpLinkSwitch: 'TP-Link Switch',
  SwitchOsSwitch: 'SwitchOS Switch',
  Client: 'Client',
  Internet: 'Internet',
  Hypervisor: 'Hypervisor',
};

export function formatDeviceType(raw: string): string {
  return DEVICE_TYPE_LABELS[raw] ?? raw;
}

/* ---- Default ports per device type ---- */
export function defaultPortForType(deviceType: string): number {
  switch (deviceType) {
    case DeviceTypes.RouterOsRouter:
    case DeviceTypes.RouterOsSwitch:
      return 8728;
    default:
      return 80;
  }
}

/* ---- Icon path for device type ---- */
export function deviceTypeIconPath(deviceType: string, clientIcon?: string | null): string {
  // Exact matches for known Mikrotik/managed types
  switch (deviceType) {
    case DeviceTypes.RouterOsRouter:
      return mdiRouterWireless;
    case DeviceTypes.RouterOsSwitch:
    case DeviceTypes.TpLinkSwitch:
    case DeviceTypes.SwitchOsSwitch:
      return mdiServerNetwork;
  }

  // Special topology types
  const dt = deviceType.toLowerCase();
  if (dt === 'internet') return mdiEarth;
  if (dt === 'hypervisor') return mdiServer;
  if (dt === 'client') return clientIcon ?? mdiLan;

  // UniFi types — fuzzy match on UAP (AP), USW (switch), UGW/UDM (gateway)
  const up = deviceType.toUpperCase();
  if (up.startsWith('UAP') || up.includes('AP')) return mdiWifiStrengthOutline;
  if (up.startsWith('USW') || up.includes('SWITCH')) return mdiServerNetwork;
  if (up.startsWith('UGW') || up.startsWith('UDM') || up.includes('GATEWAY') || up.includes('ROUTER')) return mdiRouterWireless;

  // Generic fuzzy fallback
  if (dt.includes('router')) return mdiRouterWireless;
  if (dt.includes('switch')) return mdiServerNetwork;
  if (dt.includes('access') || dt.includes('ap') || dt === 'wifi') return mdiWifiStrengthOutline;
  if (dt === 'unifi') return mdiLanConnect;

  return mdiHelpCircleOutline;
}

/* ---- Topology tier ---- */
export function tierForType(deviceType: string): number {
  const dt = deviceType.toLowerCase();
  if (dt === 'internet') return 0;
  if (dt.includes('router')) return 1;
  if (dt.includes('switch')) return 2;
  if (dt === 'client') return 4;
  return 3;
}

/* ---- Whether a device type uses RouterOS API (vs HTTP web UI) ---- */
export function isRouterOsType(deviceType: string): boolean {
  return deviceType === DeviceTypes.RouterOsRouter || deviceType === DeviceTypes.RouterOsSwitch;
}

/* ---- Whether a device type supports interface list probing ---- */
export function supportsInterfaceLists(deviceType: string): boolean {
  return isRouterOsType(deviceType);
}
