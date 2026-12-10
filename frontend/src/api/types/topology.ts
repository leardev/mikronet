export interface TopologyNodeDto {
  id: string;
  name: string;
  host: string;
  deviceType: string;
  status: string;
  model: string | null;
  isDiscovered: boolean;
  icon: string | null;
  macVendor: string | null;
  vlanId: number | null;
}

export interface TopologyLinkDto {
  sourceDeviceId: string;
  localInterface: string;
  targetDeviceId: string | null;
  effectiveTargetId: string | null;
  remoteIdentity: string | null;
  remoteIp: string | null;
  remoteInterface: string | null;
  remotePlatform: string | null;
  lastSeenAt: string;
  taggedVlans: number[] | null;
  untaggedVlans: number[] | null;
  isVpn: boolean;
}

export interface TopologyVlanDto {
  id: number;
  name: string;
}

export interface TopologyDto {
  nodes: TopologyNodeDto[];
  links: TopologyLinkDto[];
  vlans: TopologyVlanDto[];
}
