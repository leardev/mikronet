-- Network alerts (DuplicateIp, RogueDhcp, InterfaceErrors, LinkFlap, LinkSpeedDrop, UploadAnomaly).
START TRANSACTION;

-- Link speed of a running port per reading, for the usual speed a port is compared with (link speed drops)
ALTER TABLE "DevicePortSamples" ADD COLUMN "LinkMbps" integer;

-- Upload per client (upper-case MAC) and hour, the baseline for unusual upload. Filled from the newest
-- traffic rows by the upload check, which also deletes hours older than 8 days.
CREATE TABLE "ClientUploadHours" (
    "MacAddress" character varying(17) NOT NULL,
    "Hour" timestamp with time zone NOT NULL,
    "TxBytes" bigint NOT NULL,
    CONSTRAINT "PK_ClientUploadHours" PRIMARY KEY ("MacAddress", "Hour")
);
CREATE INDEX "IX_ClientUploadHours_Hour" ON "ClientUploadHours" ("Hour");

COMMIT;
