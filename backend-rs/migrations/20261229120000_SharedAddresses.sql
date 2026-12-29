START TRANSACTION;

-- Addresses that move between hosts on purpose: load balancers, failover and cluster addresses
CREATE TABLE "SharedAddresses" (
    "Id" uuid NOT NULL,
    "Name" character varying(100) NOT NULL,
    -- Addresses, networks (10.0.0.192/27) and ranges (10.0.0.50-10.0.0.69) of both families
    "Addresses" text[] NOT NULL,
    CONSTRAINT "PK_SharedAddresses" PRIMARY KEY ("Id")
);

COMMIT;
