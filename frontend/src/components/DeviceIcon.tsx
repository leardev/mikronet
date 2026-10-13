/* eslint-disable react-refresh/only-export-components */
import {
  mdiLaptop, mdiMonitor, mdiCellphone, mdiTablet, mdiTelevision, mdiSpeaker,
  mdiCctv, mdiPrinter, mdiControllerClassic, mdiServer, mdiRouterWireless,
  mdiLanConnect, mdiChip, mdiThermometer, mdiBellOutline,
  mdiLightbulbOnOutline, mdiPowerPlug, mdiWatch, mdiHeadphones, mdiHarddisk,
  mdiHelpCircleOutline, mdiAccessPoint, mdiRobotVacuum,
} from '@mdi/js';

const ICON_MAP: Record<string, string> = {
  laptop: mdiLaptop,
  desktop: mdiMonitor,
  phone: mdiCellphone,
  tablet: mdiTablet,
  tv: mdiTelevision,
  speaker: mdiSpeaker,
  camera: mdiCctv,
  printer: mdiPrinter,
  console: mdiControllerClassic,
  server: mdiServer,
  router: mdiRouterWireless,
  switch: mdiLanConnect,
  ap: mdiAccessPoint,
  iot: mdiChip,
  thermostat: mdiThermometer,
  doorbell: mdiBellOutline,
  light: mdiLightbulbOnOutline,
  plug: mdiPowerPlug,
  watch: mdiWatch,
  headphones: mdiHeadphones,
  nas: mdiHarddisk,
  vacuum: mdiRobotVacuum,
  unknown: mdiHelpCircleOutline,
};

export const ALL_ICONS = Object.keys(ICON_MAP);

export function getIconPath(icon: string): string {
  return ICON_MAP[icon] ?? ICON_MAP.unknown;
}

export interface IconHints {
  /** DHCP vendor class (option 60), e.g. "android-dhcp-14", "MSFT 5.0", "udhcp 1.36.1". */
  dhcpVendorClass?: string | null;
  /** Locally-administered (randomized / private) MAC address. */
  isRandomizedMac?: boolean;
}

/** Map a DHCP vendor class to an icon, or null when it says nothing about the device type. */
function iconFromVendorClass(vendorClass: string): string | null {
  const vc = vendorClass.toLowerCase();
  if (/^android-dhcp/.test(vc)) return 'phone';
  if (/^msft/.test(vc)) return 'laptop';
  if (/^(udhcp|esp32|esp8266|espressif|shelly|tasmota|wled)/.test(vc)) return 'iot';
  if (/xbox/.test(vc)) return 'console';
  if (/^(hp|hewlett|canon|epson|brother|xerox|lexmark)/.test(vc)) return 'printer';
  return null;
}

/** Auto-guess an icon based on hostname, MAC vendor, or other hints. */
export function guessIcon(hostname: string | null, vendor: string | null, hints: IconHints = {}): string {
  const h = (hostname ?? '').toLowerCase();
  const v = (vendor ?? '').toLowerCase();

  // Phones
  if (/iphone|android|pixel|galaxy\s?s|oneplus|huawei\s?p|xperia|redmi|poco|oppo\s?a|realme/i.test(h))
    return 'phone';
  if (/apple/i.test(v) && /iphone/i.test(h)) return 'phone';

  // Tablets
  if (/ipad|galaxy\s?tab|surface\s?go|kindle|fire\s?hd/i.test(h)) return 'tablet';

  // Watches / Wearables
  if (/watch|band|fitbit|garmin/i.test(h)) return 'watch';

  // Headphones / Audio
  if (/airpod|buds|headph|beat|jabra|bose|soundlink/i.test(h)) return 'headphones';
  if (/sonos|homepod|echo|alexa|google\s?home|nest\s?audio/i.test(h)) return 'speaker';

  // TVs / Streaming
  if (/apple\s?tv|chromecast|fire\s?tv|roku|shield|smart\s?tv|samsung.*tv|lg.*tv|bravia|tizen/i.test(h))
    return 'tv';
  if (/samsung/i.test(v) && /tv/i.test(h)) return 'tv';

  // Consoles
  if (/playstation|ps[45]|xbox|nintendo/i.test(h)) return 'console';
  if (/nintendo/i.test(v)) return 'console';

  // Cameras
  if (/cam|hikvision|dahua|reolink|unifi.*protect|doorbell/i.test(h)) return 'camera';
  if (/doorbell/i.test(h)) return 'doorbell';

  // Printers
  if (/printer|epson|canon.*mf|brother.*hl|hp.*laserjet|hp.*officejet/i.test(h)) return 'printer';
  if (/canon|epson|brother|hewlett|xerox|lexmark/i.test(v) && !/laptop|desktop/i.test(h)) return 'printer';

  // Network devices
  if (/mikrotik|routeros|routerboard/i.test(h) || /mikrotik|routerboard/i.test(v)) return 'router';
  if (/ubiquiti|unifi|edgerouter/i.test(h) || /ubiquiti/i.test(v)) return 'ap';
  if (/openwrt|dd-wrt|tp-link.*router|asus.*rt-|netgear.*r[0-9]/i.test(h)) return 'router';

  // Servers / VMs / Infrastructure
  if (/proxmox|pve|esxi|vmware|hyperv|qemu|kvm/i.test(h)) return 'server';
  if (/proxmox|super\s?micro|dell.*server|hpe.*proliant|mellanox/i.test(v)) return 'server';
  if (/docker|k8s|kubernetes|node-|srv-|server|truenas|freenas|unraid|synology|qnap|rack|ha[0-9]|home-?assistant|hass/i.test(h))
    return 'server';
  if (/synology|qnap|netgear.*readynas|buffalo.*nas|western\s?digital.*my\s?cloud/i.test(h))
    return 'nas';
  if (/synology|qnap/i.test(v)) return 'nas';

  // IoT / Smart Home
  if (/nest|hue|shelly|tasmota|tuya|sonoff|zigbee|z-wave|esp32|esp8266|wled/i.test(h))
    return 'iot';
  if (/espressif|tuya|shelly/i.test(v)) return 'iot';
  if (/thermostat|tado|ecobee|honeywell\s?home/i.test(h)) return 'thermostat';
  if (/ring|nest\s?door/i.test(h)) return 'doorbell';
  if (/hue.*bulb|lifx|wiz|nanoleaf|ikea.*tradfri/i.test(h)) return 'light';
  if (/smart\s?plug|tp-link.*hs|kasa|wemo|\bplug\b/i.test(h)) return 'plug';

  // Appliances
  if (/laundry|dishwasher|washing.?machine|dryer|washer/i.test(h)) return 'iot';

  // Robot vacuums
  if (/vacuum|roborock|roomba|irobot|dreame|ecovacs|eufy.*rob|narwal/i.test(h)) return 'vacuum';

  // Laptops (vendor-based)
  if (/macbook|thinkpad|latitude|elitebook|xps|surface\s?pro|surface\s?laptop|zenbook|spectre/i.test(h))
    return 'laptop';

  // Desktops
  if (/imac|mac\s?mini|mac\s?pro|optiplex|precision|desktop|workstation|-pc$|_pc$/i.test(h)) return 'desktop';

  // DHCP vendor class names the OS / firmware; stronger than an OUI guess
  if (hints.dhcpVendorClass) {
    const fromClass = iconFromVendorClass(hints.dhcpVendorClass);
    if (fromClass) return fromClass;
  }

  // Vendor-based phone detection
  if (/apple/i.test(v) && !/(macbook|imac|mac\s?mini|mac\s?pro|apple\s?tv|homepod|airpod)/i.test(h))
    return 'phone';  // Apple devices without specific hostname are often iPhones
  if (/samsung/i.test(v) && !/tv/i.test(h)) return 'phone';
  if (/oneplus|xiaomi|huawei|oppo|vivo|realme|motorola|google/i.test(v)) return 'phone';

  // Vendor-based laptop/desktop
  if (/lenovo|dell|hp|hewlett.*packard|asus|acer|msi/i.test(v)) return 'laptop';
  if (/intel|amd.*corp/i.test(v)) return 'desktop';

  // Vendor-based IoT/network
  if (/raspberry|pi\s?foundation/i.test(v)) return 'iot';
  if (/tp-link|netgear|asus.*tek|d-link|zyxel|linksys/i.test(v)) return 'router';

  // Private Wi-Fi addresses are on by default on iOS and Android, so an otherwise
  // anonymous randomized MAC is most likely a phone.
  if (hints.isRandomizedMac) return 'phone';

  return 'unknown';
}

export function DeviceIcon({ icon, size = 16, className }: { icon: string; size?: number; className?: string }) {
  const path = ICON_MAP[icon] ?? ICON_MAP.unknown;
  return (
    <svg viewBox="0 0 24 24" width={size} height={size} className={className} fill="currentColor" style={{ flexShrink: 0 }}>
      <path d={path} />
    </svg>
  );
}

/** Get the effective icon: use the user-set icon, or auto-guess from hostname/vendor. */
export function effectiveIcon(client: { icon: string; hostname: string | null; macVendor: string | null } & IconHints): string {
  if (client.icon && client.icon !== 'unknown') return client.icon;
  return guessIcon(client.hostname, client.macVendor, client);
}
