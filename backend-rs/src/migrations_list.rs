//! Database migrations in apply order. `20261211000000_Initial` is the complete initial schema; add new
//! scripts at the end (see "Adding a migration" in README.md).

pub const MIGRATIONS: &[(&str, &str)] = &[
    ("20261211000000_Initial", include_str!("../migrations/20261211000000_Initial.sql")),
    ("20261211130000_CompressionAndDnsRollup", include_str!("../migrations/20261211130000_CompressionAndDnsRollup.sql")),
    ("20261211130001_FillDnsRollup", include_str!("../migrations/20261211130001_FillDnsRollup.sql")),
    ("20261212090000_UnifiCertificatePin", include_str!("../migrations/20261212090000_UnifiCertificatePin.sql")),
    ("20261213220000_RemoveCloudflare", include_str!("../migrations/20261213220000_RemoveCloudflare.sql")),
    ("20261214120000_LocalAccounts", include_str!("../migrations/20261214120000_LocalAccounts.sql")),
    ("20261215090000_ApiKeysWithoutExpiry", include_str!("../migrations/20261215090000_ApiKeysWithoutExpiry.sql")),
    ("20261218100000_NetworkAlerts", include_str!("../migrations/20261218100000_NetworkAlerts.sql")),
    ("20261220090000_Presence", include_str!("../migrations/20261220090000_Presence.sql")),
    ("20261226120000_TrafficTalkersRollup", include_str!("../migrations/20261226120000_TrafficTalkersRollup.sql")),
    ("20261226120001_FillTrafficTalkersRollup", include_str!("../migrations/20261226120001_FillTrafficTalkersRollup.sql")),
    ("20261226130000_TrafficDestinationsRollup", include_str!("../migrations/20261226130000_TrafficDestinationsRollup.sql")),
    ("20261226130001_FillTrafficDestinationsRollup", include_str!("../migrations/20261226130001_FillTrafficDestinationsRollup.sql")),
    ("20261227180000_TrafficDirection", include_str!("../migrations/20261227180000_TrafficDirection.sql")),
    ("20261227190000_PublicServices", include_str!("../migrations/20261227190000_PublicServices.sql")),
    ("20261227200000_IncidentDirection", include_str!("../migrations/20261227200000_IncidentDirection.sql")),
    ("20261228120000_ServicesByAddress", include_str!("../migrations/20261228120000_ServicesByAddress.sql")),
    ("20261228200000_ServiceIncidentProtocol", include_str!("../migrations/20261228200000_ServiceIncidentProtocol.sql")),
    ("20261229120000_SharedAddresses", include_str!("../migrations/20261229120000_SharedAddresses.sql")),
    ("20261231120000_ServiceNames", include_str!("../migrations/20261231120000_ServiceNames.sql")),
    ("20261231130000_AlertNotificationLink", include_str!("../migrations/20261231130000_AlertNotificationLink.sql")),
];
