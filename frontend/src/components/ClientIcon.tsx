/* eslint-disable react-refresh/only-export-components */
import { useQuery } from '@tanstack/react-query';
import { mdiRouter } from '@mdi/js';
import { api, type ClientDto } from '../api';
import { DeviceIcon, effectiveIcon, guessIcon } from './DeviceIcon';
import { MdiIcon } from './MdiIcon';

/*
 * The one place that decides which icon (and name) a client gets. Pages only know whatever
 * identifiers their own data carries — a MAC, an IPv4 or IPv6 address, a hostname — so they pass
 * those in and get exactly what the Clients page shows for that device: the icon the user picked,
 * or else the guess from hostname, vendor and DHCP hints.
 */

/** Whatever a page knows about a client. Any field may be missing. */
export interface ClientRef {
    mac?: string | null;
    ip?: string | null;
    hostname?: string | null;
    /** Icon the row's own DTO carries — used only when the client isn't in the directory */
    icon?: string | null;
    vendor?: string | null;
}

export interface ClientDirectory {
    clients: ClientDto[];
    /** The known client behind a reference: by MAC, then any of its addresses, then its name. */
    find(ref: ClientRef): ClientDto | undefined;
    /** True when the address belongs to one of our own clients (IPv4 or IPv6). */
    hasIp(ip: string | null | undefined): boolean;
}

function addressesOf(c: ClientDto): string[] {
    const out: string[] = [];
    if (c.ipAddress) out.push(c.ipAddress);
    for (const ip6 of c.ipv6Address?.split(',') ?? []) {
        const trimmed = ip6.trim();
        if (trimmed) out.push(trimmed.toLowerCase());
    }
    return out;
}

export function buildClientDirectory(clients: ClientDto[]): ClientDirectory {
    const byMac = new Map<string, ClientDto>();
    const byIp = new Map<string, ClientDto>();
    const byName = new Map<string, ClientDto>();
    for (const c of clients) {
        byMac.set(c.macAddress.toUpperCase(), c);
        for (const ip of addressesOf(c)) byIp.set(ip, c);
        for (const name of [c.displayName, c.hostname]) {
            if (name && !byName.has(name.toLowerCase())) byName.set(name.toLowerCase(), c);
        }
    }
    return {
        clients,
        find(ref) {
            return (ref.mac ? byMac.get(ref.mac.toUpperCase()) : undefined)
                ?? (ref.ip ? byIp.get(ref.ip.toLowerCase()) : undefined)
                ?? (ref.hostname ? byName.get(ref.hostname.toLowerCase()) : undefined);
        },
        hasIp(ip) {
            return !!ip && byIp.has(ip.toLowerCase());
        },
    };
}

const EMPTY: ClientDto[] = [];
// One directory per fetched list, shared by every component that renders from it
const directoryCache = new WeakMap<ClientDto[], ClientDirectory>();

/** The client roster as a lookup. Shares the ['clients'] query (and its cache) with every page. */
export function useClientDirectory(): ClientDirectory {
    const { data } = useQuery({
        queryKey: ['clients'],
        queryFn: () => api.getClients(),
        staleTime: 30_000,
        refetchInterval: 60_000,
    });
    const list = data ?? EMPTY;
    let dir = directoryCache.get(list);
    if (!dir) {
        dir = buildClientDirectory(list);
        directoryCache.set(list, dir);
    }
    return dir;
}

/** The icon key for a client reference — identical to the Clients page for known clients. */
export function clientIconFor(ref: ClientRef, dir: ClientDirectory): string {
    const known = dir.find(ref);
    if (known) return effectiveIcon(known);
    if (ref.icon && ref.icon !== 'unknown') return ref.icon;
    return guessIcon(ref.hostname ?? null, ref.vendor ?? null);
}

/** Display name of a known client: the user's name, else hostname, else MAC. */
export function clientDisplayName(c: Pick<ClientDto, 'displayName' | 'hostname' | 'macAddress'>): string {
    return c.displayName ?? c.hostname ?? c.macAddress;
}

/** The name a client reference should show: the known client's name, else what the row carried. */
export function clientNameFor(ref: ClientRef, dir: ClientDirectory): string | null {
    const known = dir.find(ref);
    return known ? clientDisplayName(known) : ref.hostname ?? ref.ip ?? ref.mac ?? null;
}

interface ClientIconProps extends ClientRef {
    size?: number;
    className?: string;
    /** Traffic the router sent itself: shows the router icon instead of a client */
    router?: boolean;
    /** Skip the lookup when the caller already holds the full client */
    client?: ClientDto;
}

/** A client's icon from whatever the page knows about it. Use this everywhere a client is shown. */
export function ClientIcon({ size = 16, className, router, client, ...ref }: ClientIconProps) {
    const dir = useClientDirectory();
    if (router) return <MdiIcon path={mdiRouter} size={size} className={className} />;
    const icon = client ? effectiveIcon(client) : clientIconFor(ref, dir);
    return <DeviceIcon icon={icon} size={size} className={className} />;
}
