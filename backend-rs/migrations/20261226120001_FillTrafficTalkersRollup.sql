-- Materializes the traffic history that existed before "TrafficTalkers5Min" (its policy only covers the
-- last day). Cannot run in a transaction.
CALL refresh_continuous_aggregate('"TrafficTalkers5Min"', NULL, NULL);
