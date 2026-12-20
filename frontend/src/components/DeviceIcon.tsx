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

/** What each device type is called on screen (tooltips, screen readers, the type picker). */
const LABELS: Record<string, string> = {
  laptop: 'Laptop', desktop: 'Desktop', phone: 'Phone', tablet: 'Tablet', tv: 'TV or streaming',
  speaker: 'Smart speaker', camera: 'Camera', printer: 'Printer', console: 'Game console', server: 'Server',
  router: 'Router', switch: 'Switch', ap: 'Access point', iot: 'Smart home device', thermostat: 'Thermostat',
  doorbell: 'Doorbell', light: 'Light', plug: 'Smart plug', watch: 'Watch', headphones: 'Headphones',
  nas: 'NAS', vacuum: 'Robot vacuum', unknown: 'Unknown device',
};

export function deviceTypeLabel(icon: string): string {
  return LABELS[icon] ?? LABELS.unknown;
}

/**
 * A device type's icon. With `labelled`, screen readers and the tooltip name the type; leave it off where
 * the type is already in the text next to it.
 */
export function DeviceIcon({ icon, size = 16, className, labelled = false }: { icon: string; size?: number; className?: string; labelled?: boolean }) {
  const path = ICON_MAP[icon] ?? ICON_MAP.unknown;
  const label = deviceTypeLabel(icon);
  return (
    <svg
      viewBox="0 0 24 24" width={size} height={size} className={className} fill="currentColor" style={{ flexShrink: 0 }}
      {...(labelled ? { role: 'img', 'aria-label': label } : { 'aria-hidden': true })}
    >
      {labelled && <title>{label}</title>}
      <path d={path} />
    </svg>
  );
}
