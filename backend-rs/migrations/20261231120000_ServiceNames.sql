START TRANSACTION;

-- What an admin calls a published service. Apart from the marks: a name says nothing about whether it should be public
CREATE TABLE "ServiceNames" (
    "ClientIp" character varying(45) NOT NULL,
    "Port" integer NOT NULL,
    "Name" character varying(100) NOT NULL,
    CONSTRAINT "PK_ServiceNames" PRIMARY KEY ("ClientIp", "Port")
);

COMMIT;
