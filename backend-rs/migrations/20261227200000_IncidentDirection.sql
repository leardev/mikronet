START TRANSACTION;

-- These rules now tell the directions apart. With the new key, their incidents keep their acknowledgement
UPDATE "IdsIncidents" SET "Key" = "Key" || CASE WHEN "Inbound" THEN '|inbound' ELSE '|outbound' END
WHERE "Inbound" IS NOT NULL
  AND ("RuleId" = 'threat-intel' AND "Key" ~ '^threat-intel\|[^|]+\|[^|]+$'
    OR "RuleId" = 'risky-port' AND "Key" ~ '^risky-port\|[^|]+\|[^|]+\|[^|]+$');

COMMIT;
