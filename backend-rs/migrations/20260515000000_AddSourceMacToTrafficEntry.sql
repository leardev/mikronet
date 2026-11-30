START TRANSACTION;
ALTER TABLE "TrafficEntries" ADD "SourceMac" character varying(17);

CREATE INDEX "IX_TrafficEntries_SourceMac" ON "TrafficEntries" ("SourceMac");

COMMIT;

UPDATE "TrafficEntries" t
SET "SourceMac" = UPPER(a."MacAddress")
FROM "ArpEntries" a
WHERE t."SourceMac" IS NULL
  AND t."SourceIp" IS NOT NULL
  AND t."SourceIp" = a."IpAddress";

UPDATE "TrafficEntries" t
SET "SourceMac" = UPPER(a."MacAddress")
FROM "ArpEntries" a
WHERE t."SourceMac" IS NULL
  AND t."SourceIp" IS NOT NULL
  AND a."Ipv6Address" IS NOT NULL
  AND t."SourceIp" = ANY(string_to_array(a."Ipv6Address", ','));

UPDATE "TrafficEntries" t
SET "SourceMac" = UPPER(d."MacAddress")
FROM "Devices" d
WHERE t."SourceMac" IS NULL
  AND t."IsRouterOriginated" = true
  AND t."DeviceId" = d."Id"
  AND d."MacAddress" IS NOT NULL;

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260515000000_AddSourceMacToTrafficEntry', '11.0.0');

