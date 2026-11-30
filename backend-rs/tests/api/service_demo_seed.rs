use mikrotik_network::services::demo_seed;

use crate::common::TestApp;

#[tokio::test]
async fn seeds_an_empty_database() {
    let app = TestApp::new().await;
    demo_seed::seed(&app.db).await.unwrap();

    assert_eq!(app.count("Devices").await, 3);
    assert_eq!(app.count("Clients").await, 12);
    assert_eq!(app.count("WanInfos").await, 1);
    for table in ["DeviceMetrics", "TrafficEntries", "LatencyMeasurements", "GeoTrafficSummaries", "MonitoredHosts"] {
        assert!(app.count(table).await > 0, "{table} is empty");
    }
}

#[tokio::test]
async fn seeding_twice_is_idempotent() {
    let app = TestApp::new().await;
    demo_seed::seed(&app.db).await.unwrap();
    let (devices, clients, traffic) = (app.count("Devices").await, app.count("Clients").await, app.count("TrafficEntries").await);

    demo_seed::seed(&app.db).await.unwrap();

    assert_eq!(app.count("Devices").await, devices);
    assert_eq!(app.count("Clients").await, clients);
    assert_eq!(app.count("TrafficEntries").await, traffic);
}

#[tokio::test]
async fn demo_devices_stay_on_the_fixed_demo_subnet() {
    // E2E runs poll the seeded devices; e2e/docker-compose.yml keeps these addresses unreachable
    let app = TestApp::new().await;
    demo_seed::seed(&app.db).await.unwrap();
    let hosts: Vec<String> = sqlx::query_scalar(r#"SELECT "Host" FROM "Devices""#).fetch_all(&app.db).await.unwrap();
    assert!(hosts.iter().all(|h| h.starts_with("192.168.1.")), "{hosts:?}");
}
