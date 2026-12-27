START TRANSACTION;

-- Whether the connection came from outside to one of our own services. NULL for traffic stored before this column.
ALTER TABLE "TrafficEntries" ADD COLUMN "IsInbound" boolean;

-- The destination lists read it, so it belongs in their covering index
DROP INDEX "IX_TrafficEntries_Timestamp_Covering";
CREATE INDEX "IX_TrafficEntries_Timestamp_Covering" ON "TrafficEntries" ("Timestamp")
    INCLUDE ("DeviceId", "Application", "Protocol", "Port", "TxBytes", "RxBytes", "SourceIp", "SourceMac", "DestinationIp", "DestinationDomain", "DestinationAsn", "DestinationCountry", "IsInbound")
    WHERE "IsRouterOriginated" = false;

COMMIT;
