START TRANSACTION;

-- "Who's home": clients an admin marked for presence, optionally with the person they belong to.
-- Presence history comes from ClientSessions, so it follows the client session retention.
ALTER TABLE "Clients"
    ADD COLUMN "TrackPresence" boolean NOT NULL DEFAULT false,
    ADD COLUMN "Person" character varying(100) NULL;

-- The poller stored "router" for each router's own client row, which now reads as an admin's choice.
-- Those rows (a RouterOS router's MAC, or the placeholder used for a router without one) go back to
-- automatic; the rules in data/device-types.json still make them routers.
UPDATE "Clients" SET "Icon" = 'unknown'
WHERE "Icon" = 'router'
  AND (upper("MacAddress") LIKE '02:FF:%'
       OR upper("MacAddress") IN (SELECT upper("MacAddress") FROM "Devices"
                                  WHERE "DeviceType" = 'RouterOsRouter' AND "MacAddress" IS NOT NULL));

COMMIT;
