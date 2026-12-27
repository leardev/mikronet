START TRANSACTION;

-- Services an admin marked as meant to be reachable from the internet
CREATE TABLE "PublicServices" (
    -- The client's MAC in upper case, or its address when no MAC is known
    "ClientKey" character varying(45) NOT NULL,
    "Protocol" character varying(10) NOT NULL,
    "Port" integer NOT NULL,
    "MarkedBy" character varying(100),
    "MarkedAt" timestamp with time zone NOT NULL,
    CONSTRAINT "PK_PublicServices" PRIMARY KEY ("ClientKey", "Protocol", "Port")
);

-- The rule now tells TCP and UDP apart, so its open incidents would be raised once more
UPDATE "IdsIncidents" SET "Key" = regexp_replace("Key", '\|([^|]*)$', '|' || upper("Protocol") || '|\1')
WHERE "RuleId" = 'port-forward' AND "ResolvedAt" IS NULL AND "Protocol" IS NOT NULL AND "Key" ~ '^port-forward\|[^|]+\|[^|]+$';

COMMIT;
