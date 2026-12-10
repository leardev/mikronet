import { type ClientDto } from '../../api';

/** Display source: for WiFi clients from "Multiple" sources, show "UniFi" since WiFi data comes from UniFi. */
export function displaySource(c: ClientDto): string {
  if (c.source === 'Multiple' && c.isWired === false) return 'UniFi';
  return c.source;
}

export type SortKey = 'name' | 'ipAddress' | 'vendor' | 'connection' | 'rxRate' | 'txRate' | 'activity' | 'total';

/** Last 5 chars of MAC: "bc:22" */
export function macSuffix(mac: string): string {
  return mac.length >= 5 ? mac.slice(-5) : mac;
}

export function macTail(mac: string, length = 10): string {
  return mac.length > length ? mac.slice(-length) : mac;
}

/** Derive WiFi experience label from signal (dBm) */
export function getExperience(signal: number | null): string | null {
  if (signal === null) return null;
  if (signal > -50) return 'Excellent';
  if (signal > -65) return 'Good';
  if (signal > -75) return 'Fair';
  return 'Poor';
}

/** Format WiFi technology + streams: "WiFi 4, 1x1" */
export function formatWifiTech(tech: string | null): string | null {
  if (!tech) return null;
  const map: Record<string, string> = {
    wifi4: 'WiFi 4', wifi5: 'WiFi 5', wifi6: 'WiFi 6',
    wifi6e: 'WiFi 6E', wifi7: 'WiFi 7',
  };
  return map[tech.toLowerCase()] ?? tech;
}

/** Format channel info: "1 (2.4 GHz)" or "44 (5 GHz)" */
export function formatChannel(ch: number | null): string | null {
  if (ch === null) return null;
  let band = '2.4 GHz';
  if (ch >= 32 && ch <= 177) band = '5 GHz';
  else if (ch > 177) band = '6 GHz';
  return `${ch} (${band})`;
}

/** True when any wireless indicator is present; null isWired without WiFi metadata → wired. */
export const PRIVATE_MAC_HINT = 'Randomized / private MAC address — the device hides its manufacturer';

export function isWirelessClient(c: ClientDto): boolean {
  return c.isWired === false ||
    (c.isWired !== true && (
      c.wifiTechnology != null ||
      c.wifiChannel != null ||
      c.rssi != null ||
      c.signal != null
    ));
}

export function getConnectionLabel(c: ClientDto): string {
  if (c.interface) return c.interface;
  if (isWirelessClient(c)) return 'WiFi';
  if (c.linkSpeedMbps) return `${c.linkSpeedMbps} Mbps`;
  return 'Wired';
}
