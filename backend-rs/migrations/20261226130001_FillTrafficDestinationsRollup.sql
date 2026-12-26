-- Materializes the traffic history that existed before "TrafficDestinations1Hour" (its policy only covers
-- the last day). Cannot run in a transaction.
CALL refresh_continuous_aggregate('"TrafficDestinations1Hour"', NULL, NULL);
