/* eslint-disable react-refresh/only-export-components */
import {
  mdiViewDashboard, mdiServer, mdiAccountMultiple, mdiChartLine, mdiEarth,
  mdiCog, mdiChevronUp, mdiChevronDown, mdiChevronRight, mdiArrowDown,
  mdiArrowUp, mdiArrowBottomRight, mdiArrowTopRight, mdiMagnify, mdiPlus,
  mdiDelete, mdiWifi, mdiRefresh, mdiClose, mdiArrowExpand, mdiArrowCollapse,
  mdiClock, mdiHistory, mdiEthernet, mdiLock, mdiShieldOutline, mdiEmail,
  mdiConsole, mdiMessageText, mdiVideo, mdiRadio, mdiMonitor, mdiHarddisk,
  mdiEye, mdiLan, mdiMenu, mdiBackburger, mdiForwardburger,
  mdiTrendingUp, mdiFlash, mdiMapMarker, mdiLoading, mdiDatabase,
  mdiAlertOutline, mdiRotateLeft, mdiPencil, mdiRouterWireless,
  mdiCalendar, mdiCellphone, mdiPulse,
} from '@mdi/js';

export const MDI_ICONS: Record<string, string> = {
  'view-dashboard': mdiViewDashboard,
  'server': mdiServer,
  'account-multiple': mdiAccountMultiple,
  'chart-line': mdiChartLine,
  'earth': mdiEarth,
  'cog': mdiCog,
  'chevron-up': mdiChevronUp,
  'chevron-down': mdiChevronDown,
  'chevron-right': mdiChevronRight,
  'arrow-down': mdiArrowDown,
  'arrow-up': mdiArrowUp,
  'arrow-bottom-right': mdiArrowBottomRight,
  'arrow-top-right': mdiArrowTopRight,
  'magnify': mdiMagnify,
  'plus': mdiPlus,
  'delete': mdiDelete,
  'wifi': mdiWifi,
  'refresh': mdiRefresh,
  'close': mdiClose,
  'arrow-expand': mdiArrowExpand,
  'arrow-collapse': mdiArrowCollapse,
  'clock': mdiClock,
  'history': mdiHistory,
  'ethernet': mdiEthernet,
  'lock': mdiLock,
  'shield-outline': mdiShieldOutline,
  'email': mdiEmail,
  'console': mdiConsole,
  'message-text': mdiMessageText,
  'video': mdiVideo,
  'radio': mdiRadio,
  'monitor': mdiMonitor,
  'harddisk': mdiHarddisk,
  'eye': mdiEye,
  'lan': mdiLan,
  'menu': mdiMenu,
  'panel-left-close': mdiBackburger,
  'panel-left-open': mdiForwardburger,
  'trending-up': mdiTrendingUp,
  'flash': mdiFlash,
  'map-marker': mdiMapMarker,
  'loading': mdiLoading,
  'database': mdiDatabase,
  'alert-outline': mdiAlertOutline,
  'rotate-left': mdiRotateLeft,
  'pencil': mdiPencil,
  'router-wireless': mdiRouterWireless,
  'calendar': mdiCalendar,
  'cellphone': mdiCellphone,
  'activity': mdiPulse,
};

interface MdiIconProps {
  path: string;
  size?: number;
  className?: string;
  title?: string;
  style?: React.CSSProperties;
}

export function MdiIcon({ path, size = 16, className, title, style }: MdiIconProps) {
  return (
    <svg
      viewBox="0 0 24 24"
      width={size}
      height={size}
      className={className}
      style={style}
      aria-hidden={!title}
      role={title ? 'img' : undefined}
    >
      {title && <title>{title}</title>}
      <path fill="currentColor" d={path} />
    </svg>
  );
}

/** Convenience: render by icon name from the map */
export function Icon({ name, size = 16, className, title, style }: { name: string; size?: number; className?: string; title?: string; style?: React.CSSProperties }) {
  const path = MDI_ICONS[name];
  if (!path) return null;
  return <MdiIcon path={path} size={size} className={className} title={title} style={style} />;
}
