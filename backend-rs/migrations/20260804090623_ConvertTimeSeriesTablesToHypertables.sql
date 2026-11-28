START TRANSACTION;
ALTER TABLE "TrafficEntries" DROP CONSTRAINT "PK_TrafficEntries";

ALTER TABLE "LatencyMeasurements" DROP CONSTRAINT "PK_LatencyMeasurements";

ALTER TABLE "DnsQueries" DROP CONSTRAINT "PK_DnsQueries";

ALTER TABLE "DeviceMetrics" DROP CONSTRAINT "PK_DeviceMetrics";

ALTER TABLE "TrafficEntries" ADD CONSTRAINT "PK_TrafficEntries" PRIMARY KEY ("Id", "Timestamp");

ALTER TABLE "LatencyMeasurements" ADD CONSTRAINT "PK_LatencyMeasurements" PRIMARY KEY ("Id", "Timestamp");

ALTER TABLE "DnsQueries" ADD CONSTRAINT "PK_DnsQueries" PRIMARY KEY ("Id", "Timestamp");

ALTER TABLE "DeviceMetrics" ADD CONSTRAINT "PK_DeviceMetrics" PRIMARY KEY ("Id", "Timestamp");

SELECT create_hypertable('"TrafficEntries"', by_range('Timestamp'), migrate_data => true, if_not_exists => true);

SELECT create_hypertable('"LatencyMeasurements"', by_range('Timestamp'), migrate_data => true, if_not_exists => true);

SELECT create_hypertable('"DnsQueries"', by_range('Timestamp'), migrate_data => true, if_not_exists => true);

SELECT create_hypertable('"DeviceMetrics"', by_range('Timestamp'), migrate_data => true, if_not_exists => true);

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260804090623_ConvertTimeSeriesTablesToHypertables', '11.0.0');

COMMIT;

