START TRANSACTION;
ALTER TABLE "WatchdogTargets" ADD "DnsServer" character varying(100);

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260825193328_AddWatchdogDnsServer', '11.0.0');

COMMIT;

