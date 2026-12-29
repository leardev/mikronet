//! API and database tests: the real router and services against a migrated TimescaleDB database.

mod common;

mod api_accounts;
mod api_alerts;
mod api_auth;
mod api_backup;
mod api_audit;
mod api_clients;
mod api_config_changes;
mod api_dashboard;
mod api_devices;
mod api_dns;
mod api_export;
mod api_firmware;
mod api_ids;
mod api_latency;
mod api_maintenance;
mod api_metrics;
mod api_modules;
mod api_presence;
mod api_reports;
mod api_security;
mod api_settings;
mod api_shared_addresses;
mod api_topology;
mod api_traffic;
mod api_unifi;
mod api_updates;
mod api_watchdog;

mod chr;
mod db_migrate;

mod service_alerts;
mod service_demo_seed;
mod service_ids;
mod service_network_alerts;
mod service_notify;
mod service_polling;
mod service_problems;
mod service_reports;
mod service_switches;
mod service_unifi;
