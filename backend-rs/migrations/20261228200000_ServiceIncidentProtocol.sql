START TRANSACTION;

-- The PublicServices migration put the protocol in the key of open port-forward incidents only. Resolved ones need it, too:
-- a visitor who comes back resumes the incident by its key. Version 1.1.4 had one incident for a port used over TCP and
-- UDP, without a protocol; it goes on for the one its evidence starts with.
UPDATE "IdsIncidents" i SET "Key" = regexp_replace(i."Key", '\|([^|]*)$', '|' || p.protocol || '|\1'), "Protocol" = p.protocol
FROM (SELECT "Id", upper(COALESCE("Protocol", substring("EvidenceJson" from '"protocol":"([A-Za-z]+)"'))) AS protocol FROM "IdsIncidents" WHERE "RuleId" = 'port-forward') p
WHERE i."Id" = p."Id" AND p.protocol IN ('TCP', 'UDP') AND i."Key" ~ '^port-forward\|[^|]+\|[^|]+$';

COMMIT;
