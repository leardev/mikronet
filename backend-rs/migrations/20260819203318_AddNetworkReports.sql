START TRANSACTION;
CREATE TABLE "NetworkReports" (
    "Id" uuid NOT NULL,
    "DeviceId" uuid,
    "PeriodStart" timestamp with time zone NOT NULL,
    "PeriodEnd" timestamp with time zone NOT NULL,
    "GeneratedAt" timestamp with time zone NOT NULL,
    "DataJson" text NOT NULL,
    "Emailed" boolean NOT NULL,
    CONSTRAINT "PK_NetworkReports" PRIMARY KEY ("Id"),
    CONSTRAINT "FK_NetworkReports_Devices_DeviceId" FOREIGN KEY ("DeviceId") REFERENCES "Devices" ("Id") ON DELETE CASCADE
);

CREATE INDEX "IX_NetworkReports_DeviceId_PeriodStart" ON "NetworkReports" ("DeviceId", "PeriodStart");

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260819203318_AddNetworkReports', '11.0.0');

COMMIT;

