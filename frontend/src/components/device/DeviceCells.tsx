import type { DeviceDto } from '../../api';
import { StatusBadge } from '../ui';
import { CONNECTION_META, ISSUES_CELL_META, connectionState, connectionTooltip, issuesCell } from './deviceInsights';

/** A device's worst open issue as a badge; `iconOnly` keeps just the severity. */
export function IssuesCell({ device, iconOnly }: { device: DeviceDto; iconOnly?: boolean }) {
  const cell = issuesCell(device);
  const m = ISSUES_CELL_META[cell];
  const extra = device.issues.count > 1 ? ` +${device.issues.count - 1}` : '';
  const text = (cell === 'critical' || cell === 'warning') && device.issues.top && !iconOnly
    ? `${m.text} · ${device.issues.top.title}${extra}`
    : m.text;
  const title = cell === 'na' ? `Insights aren't available for ${device.deviceType.replace(/([a-z])([A-Z])/g, '$1 $2')}` : device.issues.top?.title;
  return <StatusBadge status={text} variant={m.variant} icon={m.icon} title={title} />;
}

/** How the app talks to the device (TLS, plain API, changed certificate…) as a badge. */
export function ConnectionCell({ device, iconOnly }: { device: DeviceDto; iconOnly?: boolean }) {
  const state = connectionState(device);
  const m = CONNECTION_META[state];
  return <StatusBadge status={m.text} variant={m.variant} icon={m.icon} title={connectionTooltip(device, state)} iconOnly={iconOnly} />;
}
