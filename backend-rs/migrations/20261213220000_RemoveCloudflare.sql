-- The Cloudflare domain categorization is removed: its Intel quota (100 lookups a month on Free and Pro
-- plans) is far too small for a network's DNS traffic. Malware lookups are covered by the IDS blocklists.
START TRANSACTION;

DROP TABLE IF EXISTS "CloudflareConfigs";
DROP TABLE IF EXISTS "DomainCategoryCache";
-- Incidents of the retired dns-category rule can't resolve on their own any more; past ones stay as history
UPDATE "IdsIncidents" SET "ResolvedAt" = now() WHERE "RuleId" = 'dns-category' AND "ResolvedAt" IS NULL;

COMMIT;
