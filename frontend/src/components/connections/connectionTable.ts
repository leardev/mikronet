import { type ActiveConnectionDto } from '../../api';
import { type ClientRef } from '../ClientIcon';
import { type Detection, type DetectionSeverity } from './connectionAnalysis';

export type SortKey = 'client' | 'destination' | 'application' | 'protocol' | 'port' | 'sourcePort' | 'asn' | 'connections' | 'rxBytes' | 'txBytes' | 'totalBytes' | 'rate' | 'idle';

/** Everything a flow knows about its client, for ClientIcon and the directory lookup. */
export function clientRef(conn: ActiveConnectionDto): ClientRef {
  return { mac: conn.clientMac, ip: conn.clientIp, hostname: conn.clientName, icon: conn.clientIcon };
}

export type RowFlag = { severity: DetectionSeverity; detections: Detection[] };
