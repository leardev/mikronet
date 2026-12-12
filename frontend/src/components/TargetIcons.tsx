/* eslint-disable react-refresh/only-export-components */
/** Icons and colours for latency targets: built-in brand glyphs, else the site's or network's favicon. */
import { AsnIcon, DestinationIcon } from './AppIcons';

interface IconProps {
  size?: number;
  className?: string;
}

function GoogleIcon({ size = 16, className }: IconProps) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="currentColor" className={className}>
      <path d="M22.56 12.25c0-.78-.07-1.53-.2-2.25H12v4.26h5.92a5.06 5.06 0 0 1-2.2 3.32v2.77h3.57c2.08-1.92 3.28-4.74 3.28-8.1z" />
      <path d="M12 23c2.97 0 5.46-.98 7.28-2.66l-3.57-2.77c-.98.66-2.23 1.06-3.71 1.06-2.86 0-5.29-1.93-6.16-4.53H2.18v2.84C3.99 20.53 7.7 23 12 23z" />
      <path d="M5.84 14.09A6.97 6.97 0 0 1 5.47 12c0-.72.13-1.43.37-2.09V7.07H2.18A11.01 11.01 0 0 0 1 12c0 1.78.43 3.46 1.18 4.93l3.66-2.84z" />
      <path d="M12 5.38c1.62 0 3.06.56 4.21 1.64l3.15-3.15C17.45 2.09 14.97 1 12 1 7.7 1 3.99 3.47 2.18 7.07l3.66 2.84c.87-2.6 3.3-4.53 6.16-4.53z" />
    </svg>
  );
}

function CloudflareIcon({ size = 16, className }: IconProps) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="currentColor" className={className}>
      <path d="M16.51 17.93l.39-1.37c.09-.3.07-.58-.05-.82-.11-.22-.32-.37-.58-.43l-9.16-.39a.18.18 0 0 1-.14-.08.17.17 0 0 1 0-.16c.03-.08.1-.14.19-.15l9.24-.39c.78-.07 1.62-.7 1.91-1.49l.54-1.41a.34.34 0 0 0 .01-.2 5.78 5.78 0 0 0-11.11-1.1 3.48 3.48 0 0 0-5.29 2.56A4.37 4.37 0 0 0 .04 17.2c.12.16.32.25.53.25h15.58c.22 0 .42-.12.52-.32l-.16.8z" />
      <path d="M19.35 11.37a.16.16 0 0 0-.17.07 2.72 2.72 0 0 1-2.28 1.22l-.53 1.87c-.09.3-.07.58.05.82.11.22.32.37.58.43l2.33.1c.09 0 .16.04.19.09a.17.17 0 0 1 0 .16c-.03.08-.1.14-.19.15l-2.41.1a.76.76 0 0 0-.65.52l-.33 1.13a.12.12 0 0 0 .12.16h6.52a.26.26 0 0 0 .25-.19 4.53 4.53 0 0 0-3.48-6.63z" />
    </svg>
  );
}

function FacebookIcon({ size = 16, className }: IconProps) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="currentColor" className={className}>
      <path d="M24 12.073c0-6.627-5.373-12-12-12s-12 5.373-12 12c0 5.99 4.388 10.954 10.125 11.854v-8.385H7.078v-3.47h3.047V9.43c0-3.007 1.792-4.669 4.533-4.669 1.312 0 2.686.235 2.686.235v2.953H15.83c-1.491 0-1.956.925-1.956 1.874v2.25h3.328l-.532 3.47h-2.796v8.385C19.612 23.027 24 18.062 24 12.073z" />
    </svg>
  );
}

// The brands' own colours, the same in both themes
const BRANDS = {
  google: { Icon: GoogleIcon, color: '#4285f4' },
  cloudflare: { Icon: CloudflareIcon, color: '#f48120' },
  facebook: { Icon: FacebookIcon, color: '#1877f2' },
};

interface Target {
  label: string;
  host: string;
  asName: string | null;
  asDomain: string | null;
}

const GOOGLE_DNS = ['8.8.8.8', '8.8.4.4', '2001:4860:4860::8888', '2001:4860:4860::8844'];
const CLOUDFLARE_DNS = ['1.1.1.1', '1.0.0.1', '2606:4700:4700::1111', '2606:4700:4700::1001'];

function targetBrand({ label, host }: Target) {
  const key = `${label} ${host}`.toLowerCase();
  if (key.includes('google') || GOOGLE_DNS.includes(host)) return BRANDS.google;
  if (key.includes('cloudflare') || CLOUDFLARE_DNS.includes(host)) return BRANDS.cloudflare;
  if (key.includes('facebook') || /\bmeta\b/.test(key)) return BRANDS.facebook;
  return null;
}

export function targetColor(target: Target): string {
  return targetBrand(target)?.color ?? 'var(--color-primary)';
}

/** A brand glyph, the favicon of a host name, or the favicon of the network an IP address belongs to. */
export function TargetIcon({ target, size = 16 }: { target: Target; size?: number }) {
  const brand = targetBrand(target);
  if (brand) return <span style={{ display: 'inline-flex', flexShrink: 0, color: brand.color }}><brand.Icon size={size} /></span>;
  const { host, asName, asDomain } = target;
  // Single-label names ("router") are local: there is no site to look up
  const isDomain = host.includes('.') && /[a-z]/i.test(host) && !host.includes(':');
  return isDomain
    ? <DestinationIcon domain={host} size={size} />
    : <AsnIcon asName={asName} asDomain={asDomain} size={size} />;
}
