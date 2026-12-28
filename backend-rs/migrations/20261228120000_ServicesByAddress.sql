START TRANSACTION;

-- Services go by their own address now: one host can answer for several addresses, and an address can move to another
-- host. Marks made for a MAC go to its client's IPv4 address.
ALTER TABLE "PublicServices" RENAME COLUMN "ClientKey" TO "ClientIp";
INSERT INTO "PublicServices" ("ClientIp", "Protocol", "Port", "MarkedBy", "MarkedAt")
SELECT c."IpAddress", p."Protocol", p."Port", p."MarkedBy", p."MarkedAt"
FROM "PublicServices" p JOIN "Clients" c ON upper(c."MacAddress") = p."ClientIp"
WHERE c."IpAddress" <> ''
ON CONFLICT DO NOTHING;
DELETE FROM "PublicServices" WHERE "ClientIp" ~ '^([0-9A-F]{2}:){5}[0-9A-F]{2}$';

-- So do the incidents about them. Resolved ones too: a visitor who comes back resumes the incident by its key.
UPDATE "IdsIncidents" SET "Key" = "RuleId" || '|' || "ClientIp" || substr("Key", length("RuleId") + length("ClientKey") + 2)
WHERE "RuleId" IN ('port-forward', 'risky-port', 'inbound-transfer') AND "ClientIp" IS NOT NULL
  AND starts_with("Key", "RuleId" || '|' || "ClientKey" || '|');

COMMIT;
