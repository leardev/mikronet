START TRANSACTION;

-- The page with the alert's details, kept after delivery so the history can link to it
ALTER TABLE "AlertNotifications" ADD COLUMN "Link" text;

COMMIT;
