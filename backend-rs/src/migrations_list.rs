//! Database migrations in apply order. `20261211000000_Initial` is the complete initial schema; add new
//! scripts at the end (see "Adding a migration" in README.md).

pub const MIGRATIONS: &[(&str, &str)] = &[
    ("20261211000000_Initial", include_str!("../migrations/20261211000000_Initial.sql")),
];
