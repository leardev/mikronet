-- Materializes the DNS history that existed before "DnsQueries5Min" (its policy only covers the last
-- hours). Cannot run in a transaction.
CALL refresh_continuous_aggregate('"DnsQueries5Min"', NULL, NULL);
