use axum::http::StatusCode;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde_json::Value;
use uuid::Uuid;

use crate::common::{NewClient, TestApp, Traffic, client, device, traffic};

struct Row<'a> {
    device: Uuid,
    minutes_ago: i64,
    app: &'a str,
    protocol: &'a str,
    tx: i64,
    rx: i64,
    domain: Option<&'a str>,
    ip: Option<&'a str>,
    source_mac: Option<&'a str>,
}

fn row<'a>(device: Uuid, minutes_ago: i64, app: &'a str, protocol: &'a str, tx: i64, rx: i64) -> Row<'a> {
    Row { device, minutes_ago, app, protocol, tx, rx, domain: None, ip: None, source_mac: None }
}

async fn insert(app: &TestApp, r: Row<'_>) {
    sqlx::query(
        r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","TxBytes","RxBytes","DestinationDomain","DestinationIp","SourceMac")
           VALUES ($1, now() - make_interval(mins => $2::int), $3, $4, $5, $6, $7, $8, $9)"#,
    )
    .bind(r.device)
    .bind(r.minutes_ago as i32)
    .bind(r.app)
    .bind(r.protocol)
    .bind(r.tx)
    .bind(r.rx)
    .bind(r.domain)
    .bind(r.ip)
    .bind(r.source_mac)
    .execute(&app.db)
    .await
    .unwrap();
}

fn apps(summary: &Value) -> Vec<&str> {
    summary["applications"].as_array().unwrap().iter().map(|a| a["application"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn by_application_without_traffic_is_empty() {
    let app = TestApp::new().await;
    let s = app.get("/api/v1/traffic/applications?hours=24").await.ok();
    assert_eq!(s["totalTxBytes"], 0);
    assert_eq!(s["totalRxBytes"], 0);
    assert!(apps(&s).is_empty());
}

#[tokio::test]
async fn by_application_groups_by_app() {
    let app = TestApp::new().await;
    let r1 = device(&app, "R1").await;
    insert(&app, row(r1, 5, "HTTPS", "TCP", 1000, 2000)).await;
    insert(&app, row(r1, 3, "HTTPS", "TCP", 500, 1000)).await;
    insert(&app, row(r1, 2, "DNS", "UDP", 100, 200)).await;
    let s = app.get("/api/v1/traffic/applications?hours=1").await.ok();
    assert_eq!(s["totalTxBytes"], 1600);
    assert_eq!(s["totalRxBytes"], 3200);
    assert_eq!(apps(&s), ["HTTPS", "DNS"]);
}

#[tokio::test]
async fn by_application_merges_unclassified_tcp_ports() {
    let app = TestApp::new().await;
    let r1 = device(&app, "R1").await;
    insert(&app, row(r1, 1, "TCP/40800", "TCP", 1000, 500)).await;
    insert(&app, row(r1, 1, "TCP/12345", "TCP", 2000, 1000)).await;
    let s = app.get("/api/v1/traffic/applications?hours=1").await.ok();
    assert_eq!(apps(&s), ["TCP"]);
    let tcp = &s["applications"][0];
    assert_eq!(tcp["txBytes"], 3000);
    assert_eq!(tcp["portBreakdown"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn by_application_filters_by_device() {
    let app = TestApp::new().await;
    let (r1, r2) = (device(&app, "R1").await, device(&app, "R2").await);
    insert(&app, row(r1, 1, "HTTPS", "TCP", 1000, 500)).await;
    insert(&app, row(r2, 1, "DNS", "UDP", 100, 50)).await;
    let s = app.get(&format!("/api/v1/traffic/applications?hours=1&deviceId={r1}")).await.ok();
    assert_eq!(apps(&s), ["HTTPS"]);
}

#[tokio::test]
async fn by_application_excludes_old_data() {
    let app = TestApp::new().await;
    let r1 = device(&app, "R1").await;
    insert(&app, row(r1, 25 * 60, "HTTPS", "TCP", 9000, 9000)).await;
    insert(&app, row(r1, 1, "DNS", "UDP", 100, 50)).await;
    let s = app.get("/api/v1/traffic/applications?hours=24").await.ok();
    assert_eq!(apps(&s), ["DNS"]);
}

#[tokio::test]
async fn top_destinations_are_ranked_and_limited_to_five_per_app() {
    let app = TestApp::new().await;
    let r1 = device(&app, "R1").await;
    // 6 destinations for HTTPS (one without a domain): only the top 5 by bytes come back
    let domains: Vec<String> = (0..6).map(|i| format!("dest{i}.example.com")).collect();
    let ips: Vec<String> = (0..6).map(|i| format!("10.0.1.{i}")).collect();
    for i in 0..6 {
        let bytes = (i as i64 + 1) * 100;
        let domain = (i != 0).then(|| domains[i].as_str());
        insert(&app, Row { domain, ip: Some(&ips[i]), ..row(r1, 1, "HTTPS", "TCP", bytes, bytes) }).await;
    }
    let s = app.get("/api/v1/traffic/applications?hours=1").await.ok();
    let dests = s["applications"][0]["topDestinations"].as_array().unwrap();
    assert_eq!(dests.len(), 5);
    assert_eq!(dests[0]["domain"], "dest5.example.com");
    assert!(dests.iter().all(|d| !d["domain"].is_null()), "the smallest (domainless) destination is dropped");
}

#[tokio::test]
async fn applications_are_exact_across_the_rollup_and_raw_rows() {
    let app = TestApp::new().await;
    let router = device(&app, "Router").await;
    let other = device(&app, "Other router").await;
    // 24-hour window: 30 min is always raw, 200 and 700 min always in the rollup, 1439 min in the partial
    // first hour (raw), 1445 min just outside. One destination over two protocols, by IPv4 and IPv6.
    for (minutes_ago, ip, protocol, tx, country) in [
        (30, "198.18.0.1", "TCP", 1, None),
        (200, "198.18.0.1", "UDP", 20, None),
        (700, "2001:db8::1", "TCP", 300, Some("US")),
        (1439, "2001:db8::1", "TCP", 4000, Some("US")),
        (1445, "198.18.0.1", "TCP", 50000, None),
    ] {
        app.sql(&format!(
            r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","TxBytes","RxBytes","DestinationIp","DestinationCountry","Port","DestinationDomain","DestinationAsn")
               VALUES ('{router}', now() - INTERVAL '{minutes_ago} minutes', 'HTTPS', '{protocol}', {tx}, 0, '{ip}', {}, 443, 'a.example', 'AS64500')"#,
            country.map_or("NULL".into(), |c| format!("'{c}'")),
        ))
        .await;
    }
    insert(&app, row(other, 200, "DNS", "UDP", 7, 3)).await;
    // The router's own traffic is left out, in the rollup as in the raw rows
    insert(&app, row(router, 200, "NTP", "UDP", 900_000, 0)).await;
    app.sql(r#"UPDATE "TrafficEntries" SET "IsRouterOriginated" = true WHERE "Application" = 'NTP'"#).await;
    app.sql(r#"CALL refresh_continuous_aggregate('"TrafficDestinations1Hour"', NULL, NULL)"#).await;

    let totals = |r: &Value| -> Vec<(String, i64)> {
        r["applications"].as_array().unwrap().iter().map(|a| (a["application"].as_str().unwrap().to_string(), a["totalBytes"].as_i64().unwrap())).collect()
    };
    let (https, dns) = (("HTTPS".to_string(), 4321), ("DNS".to_string(), 10));
    let path = "/api/v1/traffic/applications?hours=24";
    let r = app.get(path).await.ok();
    assert_eq!(totals(&r), [https.clone(), dns.clone()]);
    let dests: Vec<_> = r["applications"][0]["topDestinations"].as_array().unwrap().iter().map(|d| (d["ip"].as_str().unwrap(), d["protocol"].as_str().unwrap(), d["totalBytes"].as_i64().unwrap())).collect();
    // One row each: raw and rollup rows agree on every column of the destination
    assert_eq!(dests, [("2001:db8::1", "tcp", 4300), ("198.18.0.1", "tcp/udp", 21)]);
    let first = &r["applications"][0]["topDestinations"][0];
    assert_eq!((first["domain"].as_str(), first["asn"].as_str(), first["port"].as_i64()), (Some("a.example"), Some("AS64500"), Some(443)));
    assert_eq!(totals(&app.get(&format!("{path}&externalOnly=true")).await.ok()), [("HTTPS".to_string(), 4300)]);
    assert_eq!(totals(&app.get(&format!("{path}&deviceId={other}")).await.ok()), std::slice::from_ref(&dns));

    // Rows older than two hours are read from the rollup: they still count after leaving the raw table
    app.sql(r#"DELETE FROM "TrafficEntries" WHERE "Timestamp" BETWEEN now() - INTERVAL '1000 minutes' AND now() - INTERVAL '150 minutes'"#).await;
    assert_eq!(totals(&app.get(path).await.ok()), [https.clone(), dns]);

    // A deleted device takes its traffic with it, also what the rollup still holds
    app.sql(&format!(r#"DELETE FROM "Devices" WHERE "Id" = '{other}'"#)).await;
    assert_eq!(totals(&app.get(path).await.ok()), [https]);
}

#[tokio::test]
async fn reclassified_history_reaches_the_applications_list() {
    let app = TestApp::new().await;
    let router = device(&app, "Router").await;
    // Stored before port 22 had a rule, longer ago than the rollup's policy looks back
    app.sql(&format!(
        r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","Port","TxBytes","RxBytes") VALUES ('{router}', now() - INTERVAL '3 days', 'TCP/22', 'TCP', 22, 10, 0)"#
    ))
    .await;
    app.sql(r#"CALL refresh_continuous_aggregate('"TrafficDestinations1Hour"', NULL, NULL)"#).await;
    let path = "/api/v1/traffic/applications?hours=168";
    assert_eq!(app.get(path).await.ok()["applications"][0]["application"], "TCP");
    assert_eq!(mikrotik_network::services::demo_seed::reclassify_traffic(&app.db).await.unwrap(), 1);
    let r = app.get(path).await.ok();
    assert_eq!(r["applications"].as_array().unwrap().len(), 1);
    assert_eq!((r["applications"][0]["application"].as_str(), r["totalTxBytes"].as_i64()), (Some("SSH"), Some(10)));
    // Rows relabelled by a run that stopped before the refresh are caught up on, with nothing left to relabel
    app.sql(r#"UPDATE "TrafficEntries" SET "Application" = 'Renamed'"#).await;
    assert_eq!(mikrotik_network::services::demo_seed::reclassify_traffic(&app.db).await.unwrap(), 0);
    assert_eq!(app.get(path).await.ok()["applications"][0]["application"], "Renamed");
}

#[tokio::test]
async fn search_ignores_short_queries_and_matches_app_names() {
    let app = TestApp::new().await;
    assert!(app.get("/api/v1/traffic/search?q=a&hours=24").await.ok()["applications"].as_array().unwrap().is_empty());
    let r1 = device(&app, "R1").await;
    insert(&app, Row { domain: Some("steamcommunity.com"), ..row(r1, 1, "Steam", "TCP", 5000, 10000) }).await;
    insert(&app, row(r1, 1, "HTTPS", "TCP", 1000, 2000)).await;
    let s = app.get("/api/v1/traffic/search?q=steam&hours=1").await.ok();
    assert_eq!(apps(&s), ["Steam"]);
}

#[tokio::test]
async fn search_totals_cover_only_matching_rows() {
    let app = TestApp::new().await;
    let router = device(&app, "Router").await;
    client(&app, NewClient { ip: Some("10.0.0.7"), display_name: Some("Laptop"), ..NewClient::new("AA:BB:CC:00:00:07") }).await;
    app.sql(&format!(
        r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","Port","TxBytes","RxBytes","SourceIp","DestinationDomain","DestinationIp","DestinationAsn","DestinationCountry","IsRouterOriginated")
           SELECT '{router}', now() - INTERVAL '2 hours', v.* FROM (VALUES
               ('HTTPS', 'TCP', 443, 100, 5, '10.0.0.7', 'cdn.Example_1.net', '2001:db8::1', 'AS64500 Example', 'US', false),
               ('HTTPS', 'UDP', 443, 20, 0, NULL, 'cdn.Example_1.net', '2001:db8::1', 'AS64500 Example', 'US', false),
               ('HTTPS', 'TCP', 443, 3000, 0, '10.0.0.7', 'other.net', '198.18.0.1', 'AS64501 Other', NULL, false),
               ('100% Orange', 'TCP', 80, 7, 0, '10.0.0.8', NULL, '198.18.0.2', NULL, NULL, false),
               ('HTTPS', 'TCP', 443, 9000, 0, '10.0.0.7', 'cdn.Example_1.net', '2001:db8::1', NULL, 'US', true)) v"#
    ))
    .await;
    let search = async |q: &str| app.get(&format!("/api/v1/traffic/search?hours=24&q={q}")).await.ok()["applications"].clone();
    let total = |r: &Value| r.as_array().unwrap().iter().map(|a| a["totalBytes"].as_i64().unwrap()).collect::<Vec<_>>();

    // By domain: both protocols are one destination, rows without a client still count for the application
    let r = search("EXAMPLE_1").await;
    assert_eq!(total(&r), [125]);
    assert_eq!((r[0]["application"].as_str(), r[0]["percentage"].as_f64()), (Some("HTTPS"), Some(100.0)));
    let d = &r[0]["destinations"];
    assert_eq!(d.as_array().unwrap().len(), 1);
    assert_eq!((d[0]["protocol"].as_str(), d[0]["totalBytes"].as_i64(), d[0]["countryCode"].as_str()), (Some("tcp/udp"), Some(125), Some("US")));
    let c = &r[0]["clients"];
    assert_eq!(c.as_array().unwrap().len(), 1);
    assert_eq!((c[0]["sourceIp"].as_str(), c[0]["hostname"].as_str(), c[0]["txBytes"].as_i64()), (Some("10.0.0.7"), Some("Laptop"), Some(100)));

    // By network, addresses of either family and client
    assert_eq!(total(&search("as64501").await), [3000]);
    assert_eq!(total(&search("2001:db8").await), [125]);
    assert_eq!(total(&search("198.18.0").await), [3000, 7]);
    assert_eq!(total(&search("10.0.0.7").await), [3105]);
    assert_eq!(total(&search("198.18.0&externalOnly=true").await), [0; 0]);

    // LIKE's wildcards are ordinary characters
    assert_eq!(total(&search("0%25").await), [7]);
    assert_eq!(total(&search("%25%25").await), [0; 0]);
    assert_eq!(total(&search("__").await), [0; 0]);
    assert_eq!(total(&search("e%5C").await), [0; 0]);
}

#[tokio::test]
async fn destination_lists_rank_whole_destinations() {
    let app = TestApp::new().await;
    let router = device(&app, "Router").await;
    let id = client(&app, NewClient::new("AA:BB:CC:00:00:07")).await;
    // 60 destinations of 100 to 159 bytes, and one of 160 made of two protocols in two countries; for
    // the client's list it is also used by a second application
    app.sql(&format!(
        r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","Port","TxBytes","RxBytes","SourceMac","DestinationIp","DestinationCountry")
           SELECT '{router}'::uuid, now() - INTERVAL '1 hour', 'HTTPS', 'TCP', 443, 100 + i, 0, 'AA:BB:CC:00:00:07', '203.0.113.' || i, 'DE' FROM generate_series(0, 59) i
           UNION ALL SELECT '{router}'::uuid, now() - INTERVAL '1 hour', v.app, v.proto, 443, v.tx, 0, 'AA:BB:CC:00:00:07', '2001:db8::1', v.cc
           FROM (VALUES ('HTTPS', 'TCP', 90, 'US'), ('HTTPS', 'UDP', 70, 'CA'), ('Steam', 'TCP', 5, 'US')) v(app, proto, tx, cc)"#
    ))
    .await;
    let list = |v: &Value| v.as_array().unwrap().iter().map(|d| (d["ip"].as_str().unwrap().to_string(), d["totalBytes"].as_i64().unwrap())).collect::<Vec<_>>();
    let expected = |first: i64, n: i64| {
        let mut e = vec![("2001:db8::1".to_string(), first)];
        e.extend((0..n - 1).map(|i| (format!("203.0.113.{}", 59 - i), 159 - i)));
        e
    };

    let destinations = app.get("/api/v1/traffic/applications/destinations/HTTPS?hours=24").await.ok();
    assert_eq!(list(&destinations), expected(160, 50));
    assert_eq!((destinations[0]["protocol"].as_str(), destinations[0]["countryCode"].as_str()), (Some("tcp/udp"), Some("US")));

    let search = app.get("/api/v1/traffic/search?hours=24&q=https").await.ok();
    assert_eq!(list(&search["applications"][0]["destinations"]), expected(160, 5));

    let of_client = app.get(&format!("/api/v1/traffic/clients/{id}/applications?hours=24")).await.ok();
    assert_eq!(apps(&of_client), ["HTTPS", "Steam"]);
    assert_eq!(list(&of_client["applications"][0]["topDestinations"]), expected(160, 5));
    assert_eq!(list(&of_client["applications"][1]["topDestinations"]), expected(5, 1));
    assert_eq!(list(&of_client["topDestinations"]), expected(165, 15));
}

#[tokio::test]
async fn visitors_are_ranked_apart_from_destinations() {
    let app = TestApp::new().await;
    let router = device(&app, "Router").await;
    let id = client(&app, NewClient::new("AA:BB:CC:00:00:07")).await;
    // 60 visitors, all larger than the two destinations; one address is both, and one row is from before the direction was stored
    app.sql(&format!(
        r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","Port","TxBytes","RxBytes","SourceMac","DestinationIp","DestinationCountry","IsInbound")
           SELECT '{router}'::uuid, now() - INTERVAL '1 hour', 'HTTPS', 'TCP', 443, 100 + i, 0, 'AA:BB:CC:00:00:07', '203.0.113.' || i, 'DE', true FROM generate_series(0, 59) i
           UNION ALL SELECT '{router}'::uuid, now() - INTERVAL '1 hour', 'HTTPS', 'TCP', 443, 9, 0, 'AA:BB:CC:00:00:07', '203.0.113.59', 'DE', false
           UNION ALL SELECT '{router}'::uuid, now() - INTERVAL '1 hour', 'HTTPS', 'TCP', 443, 8, 0, 'AA:BB:CC:00:00:07', '2001:db8::1', 'DE', NULL"#
    ))
    .await;
    let list = |v: &Value, inbound: bool| {
        let of = v.as_array().unwrap().iter().filter(|d| d["isInbound"] == inbound);
        of.map(|d| (d["ip"].as_str().unwrap().to_string(), d["totalBytes"].as_i64().unwrap())).collect::<Vec<_>>()
    };
    let destinations = [("203.0.113.59".to_string(), 9), ("2001:db8::1".to_string(), 8)];
    let visitors = |n: i64| (0..n).map(|i| (format!("203.0.113.{}", 59 - i), 159 - i)).collect::<Vec<_>>();

    let of_app = app.get("/api/v1/traffic/applications/destinations/HTTPS?hours=24").await.ok();
    let search = app.get("/api/v1/traffic/search?hours=24&q=https").await.ok()["applications"][0]["destinations"].clone();
    let of_client = app.get(&format!("/api/v1/traffic/clients/{id}/applications?hours=24")).await.ok();
    let of_country = app.get("/api/v1/traffic/geo/DE?hours=24").await.ok()["topDestinations"].clone();
    let lists = [(&of_app, 50), (&search, 5), (&of_client["applications"][0]["topDestinations"], 5), (&of_client["topDestinations"], 15), (&of_country, 10)];
    for (i, (l, n)) in lists.into_iter().enumerate() {
        assert_eq!(list(l, false), destinations, "list {i}");
        assert_eq!(list(l, true), visitors(n), "list {i}");
    }
}

#[tokio::test]
async fn a_port_scan_does_not_flood_the_applications_of_a_client() {
    let app = TestApp::new().await;
    let router = device(&app, "Router").await;
    let id = client(&app, NewClient::new("AA:BB:CC:00:00:07")).await;
    // 60 ports of 101 to 160 bytes; the smallest one has a destination of its own
    app.sql(&format!(
        r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","Port","TxBytes","RxBytes","SourceMac","DestinationIp")
           SELECT '{router}'::uuid, now() - INTERVAL '1 hour', 'UDP/' || i, 'UDP', i, i, 100, 'AA:BB:CC:00:00:07', CASE WHEN i = 1 THEN '2001:db8::1' ELSE '203.0.113.5' END
           FROM generate_series(1, 60) i"#
    ))
    .await;
    let s = app.get(&format!("/api/v1/traffic/clients/{id}/applications?hours=24")).await.ok();
    let listed = apps(&s);
    assert_eq!(listed.len(), 51);
    assert_eq!((listed[0], listed[49], listed[50]), ("UDP/60", "UDP/11", "Other applications"));
    let rest = &s["applications"][50];
    assert_eq!((rest["txBytes"].as_i64(), rest["rxBytes"].as_i64(), &rest["topDestinations"]), (Some(55), Some(1_000), &Value::Null));
    assert_eq!((s["totalTxBytes"].as_i64(), s["totalRxBytes"].as_i64()), (Some(1_830), Some(6_000)));
    let destinations: Vec<_> = s["topDestinations"].as_array().unwrap().iter().map(|d| (d["ip"].as_str().unwrap(), d["totalBytes"].as_i64().unwrap())).collect();
    assert_eq!(destinations, [("203.0.113.5", 7_729), ("2001:db8::1", 101)]);

    let a = app.get(&format!("/api/v1/traffic/clients/{id}/activity?hours=24&slots=24")).await.ok();
    let slots = a["slots"].as_array().unwrap();
    assert_eq!((slots.len(), slots[0]["applications"].as_array().unwrap().len()), (1, 51));
    assert_eq!(slots[0]["applications"][0], serde_json::json!({ "name": "Other applications", "txBytes": 55, "rxBytes": 1_000 }));
    assert_eq!(slots[0]["applications"][50]["name"], "UDP/11");
}

#[tokio::test]
async fn summed_connections_are_one_destination_per_country() {
    let app = TestApp::new().await;
    let router = device(&app, "Router").await;
    // One more protocol from Germany, and an address in two countries, which stays one destination
    app.sql(&format!(
        r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","Port","TxBytes","RxBytes","DestinationIp","DestinationCountry")
           SELECT '{router}'::uuid, now() - INTERVAL '1 hour', 'Other connections', v.proto, 0, v.tx, 0, v.ip, v.cc
           FROM (VALUES ('UDP', 90, NULL, '??'), ('UDP', 10, NULL, 'DE'), ('TCP', 5, NULL, 'DE'), ('UDP', 20, NULL, 'US'),
                        ('UDP', 7, '2001:db8::1', 'FR'), ('UDP', 1, '2001:db8::1', '??'), ('UDP', 500, NULL, NULL)) v(proto, tx, ip, cc)"#
    ))
    .await;
    let list = |v: &Value| {
        let row = |d: &Value| (d["ip"].as_str().map(String::from), d["countryCode"].as_str().map(String::from), d["totalBytes"].as_i64().unwrap());
        v.as_array().unwrap().iter().map(row).collect::<Vec<_>>()
    };
    let row = |ip: Option<&str>, country: Option<&str>, bytes| (ip.map(String::from), country.map(String::from), bytes);
    // Traffic from unknown countries is still traffic with the internet; that without any is not
    let expected = [row(None, None, 90), row(None, Some("US"), 20), row(None, Some("DE"), 15), row(Some("2001:db8::1"), Some("FR"), 8)];
    let d = app.get("/api/v1/traffic/applications/destinations/Other%20connections?hours=24&externalOnly=true").await.ok();
    assert_eq!(list(&d), expected);
    let s = app.get("/api/v1/traffic/search?hours=24&q=other&externalOnly=true").await.ok();
    assert_eq!(list(&s["applications"][0]["destinations"]), expected);
}

#[tokio::test]
async fn search_lists_the_largest_clients_with_their_whole_traffic() {
    let app = TestApp::new().await;
    let router = device(&app, "Router").await;
    // 12 clients with two destinations each: 201 to 212 bytes in total
    app.sql(&format!(
        r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","Port","TxBytes","RxBytes","SourceIp","DestinationIp")
           SELECT '{router}'::uuid, now() - INTERVAL '1 hour', 'HTTPS', 'TCP', 443, 100, CASE WHEN d = 1 THEN i ELSE 0 END, '10.0.0.' || i, '203.0.113.' || d
           FROM generate_series(1, 12) i, generate_series(1, 2) d"#
    ))
    .await;
    let s = app.get("/api/v1/traffic/search?hours=24&q=https").await.ok();
    let clients: Vec<_> = s["applications"][0]["clients"].as_array().unwrap().iter()
        .map(|c| (c["sourceIp"].as_str().unwrap().to_string(), c["txBytes"].as_i64().unwrap(), c["rxBytes"].as_i64().unwrap()))
        .collect();
    let expected: Vec<_> = (3..=12).rev().map(|i| (format!("10.0.0.{i}"), 200, i)).collect();
    assert_eq!(clients, expected);
}

/// A client with Steam 3 h ago, HTTPS 90 min ago and DNS 5 min ago.
async fn client_window(app: &TestApp) -> i64 {
    let r1 = device(app, "R1").await;
    let id = client(app, NewClient { ip: Some("10.0.0.50"), ..NewClient::new("AA:BB:CC:DD:EE:01") }).await;
    let mac = Some("AA:BB:CC:DD:EE:01");
    insert(app, Row { source_mac: mac, ..row(r1, 180, "Steam", "TCP", 100, 9000) }).await;
    insert(app, Row { source_mac: mac, ..row(r1, 90, "HTTPS", "TCP", 10, 20) }).await;
    insert(app, Row { source_mac: mac, ..row(r1, 5, "DNS", "UDP", 1, 2) }).await;
    id
}

fn iso(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

#[tokio::test]
async fn client_applications_in_a_from_to_window() {
    let app = TestApp::new().await;
    let id = client_window(&app).await;
    let now = Utc::now();
    let url = format!("/api/v1/traffic/clients/{id}/applications?hours=24&from={}&to={}", iso(now - Duration::hours(2)), iso(now - Duration::hours(1)));
    let s = app.get(&url).await.ok();
    assert_eq!(apps(&s), ["HTTPS"]);
    assert_eq!(s["totalTxBytes"], 10);
    assert_eq!(s["totalRxBytes"], 20);
}

#[tokio::test]
async fn client_applications_without_window_use_rolling_hours() {
    let app = TestApp::new().await;
    let id = client_window(&app).await;
    let s = app.get(&format!("/api/v1/traffic/clients/{id}/applications?hours=2")).await.ok();
    assert_eq!(apps(&s), ["HTTPS", "DNS"]);
}

#[tokio::test]
async fn client_applications_with_from_after_to_is_a_bad_request() {
    let app = TestApp::new().await;
    let id = client_window(&app).await;
    let now = Utc::now();
    let url = format!("/api/v1/traffic/clients/{id}/applications?from={}&to={}", iso(now), iso(now - Duration::hours(1)));
    assert_eq!(app.get(&url).await.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn client_activity_splits_traffic_into_aligned_slots_per_application() {
    let app = TestApp::new().await;
    let id = client_window(&app).await;
    // 2 h in 12 slots: 10-minute slots; the 3 h old Steam entry is outside the range
    let a = app.get(&format!("/api/v1/traffic/clients/{id}/activity?hours=2&slots=12")).await.ok();
    assert_eq!(a["slotMs"], 600_000);
    let slots = a["slots"].as_array().unwrap();
    let names: Vec<&str> = slots
        .iter()
        .map(|s| {
            let apps = s["applications"].as_array().unwrap();
            assert_eq!(apps.len(), 1, "{s}");
            apps[0]["name"].as_str().unwrap()
        })
        .collect();
    assert_eq!(names, ["HTTPS", "DNS"]);
    for s in slots {
        let start: DateTime<Utc> = s["start"].as_str().unwrap().parse().unwrap();
        assert_eq!(start.timestamp_millis() % 600_000, 0, "{start} is not slot-aligned");
    }
    let https_start: DateTime<Utc> = slots[0]["start"].as_str().unwrap().parse().unwrap();
    let age = Utc::now() - https_start;
    assert!(age >= Duration::minutes(90) && age <= Duration::minutes(100), "{age}");
    assert_eq!(slots[0]["applications"][0]["txBytes"], 10);
}

#[tokio::test]
async fn client_activity_rejects_invalid_slot_counts() {
    let app = TestApp::new().await;
    let id = client_window(&app).await;
    assert_eq!(app.get(&format!("/api/v1/traffic/clients/{id}/activity?hours=1&slots=0")).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(app.get(&format!("/api/v1/traffic/clients/{id}/activity?hours=0.000000001")).await.status, StatusCode::OK);
}

#[tokio::test]
async fn talkers_are_added_up_per_bucket_and_the_rest_is_other() {
    let app = TestApp::new().await;
    let router = device(&app, "Router").await;
    client(&app, NewClient { display_name: Some("Laptop"), ..NewClient::new("AA:BB:CC:00:00:01") }).await;
    for (mac, ip, tx) in [(Some("AA:BB:CC:00:00:01"), "10.0.0.1", 6000), (Some("aa:bb:cc:00:00:01"), "10.0.0.1", 3000), (None, "10.0.0.2", 600), (None, "10.0.0.3", 300)] {
        // Ten minutes apart from the other bucket
        for minutes_ago in [5, 15] {
            traffic(&app, Traffic { source_mac: mac, source_ip: Some(ip), minutes_ago, ..Traffic::new(router, "HTTPS", tx, 0) }).await;
        }
    }
    let r = app.get("/api/v1/traffic/timeseries/talkers?hours=1&topN=1").await.ok();
    assert_eq!(r["bucketSeconds"], 30);
    assert_eq!((r["talkers"][0]["hostname"].as_str(), r["talkers"][0]["totalBytes"].as_i64()), (Some("Laptop"), Some(18000)));
    let points = r["points"].as_array().unwrap();
    // Usually two, but the inserts may straddle a bucket's end
    assert!((2..=4).contains(&points.len()), "{points:?}");
    let mut per_name = std::collections::BTreeMap::new();
    for s in points.iter().flat_map(|p| p["series"].as_array().unwrap()) {
        *per_name.entry(s["name"].as_str().unwrap()).or_insert(0) += s["txBytes"].as_i64().unwrap();
    }
    assert_eq!(per_name, [("Laptop", 600), ("Other", 60)].into());
    for (top_n, named) in [("-5", 1), ("0", 1), ("1000", 3)] {
        let r = app.get(&format!("/api/v1/traffic/timeseries/talkers?hours=1&topN={top_n}")).await.ok();
        assert_eq!(r["talkers"].as_array().unwrap().len(), named, "topN={top_n}");
    }
}

#[tokio::test]
async fn talkers_are_exact_across_the_rollup_and_raw_rows() {
    let app = TestApp::new().await;
    let router = device(&app, "Router").await;
    let other = device(&app, "Other router").await;
    let mac = Some("AA:BB:CC:00:00:01");
    // 24-hour window: 30 min is in the newest hour (raw), the rest in the rollup, 1439 min in the partial
    // first bucket (raw), 1445 min just outside. The newest address is the client's current one.
    for (minutes_ago, ip, tx, country) in
        [(30, "fd00::1", 1, None), (90, "10.0.0.1", 20, Some("US")), (700, "10.0.0.9", 300, None), (1439, "10.0.0.1", 4000, Some("DE")), (1445, "10.0.0.1", 50000, None)]
    {
        traffic(&app, Traffic { source_mac: mac, source_ip: Some(ip), minutes_ago, country, ..Traffic::new(router, "HTTPS", tx, 0) }).await;
    }
    traffic(&app, Traffic { source_ip: Some("10.0.0.2"), minutes_ago: 120, ..Traffic::new(other, "DNS", 7, 3) }).await;
    // The router's own traffic belongs to no client, in the rollup as in the raw rows
    traffic(&app, Traffic { source_mac: mac, source_ip: Some("10.0.0.1"), minutes_ago: 200, ..Traffic::new(router, "NTP", 900_000, 0) }).await;
    app.sql(r#"UPDATE "TrafficEntries" SET "IsRouterOriginated" = true WHERE "Application" = 'NTP'"#).await;
    app.sql(r#"CALL refresh_continuous_aggregate('"TrafficTalkers5Min"', NULL, NULL)"#).await;

    let totals = |r: &Value| -> Vec<(String, i64)> {
        r["talkers"].as_array().unwrap().iter().map(|t| (t["ip"].as_str().unwrap().to_string(), t["totalBytes"].as_i64().unwrap())).collect()
    };
    let path = "/api/v1/traffic/timeseries/talkers?hours=24";
    let r = app.get(path).await.ok();
    assert_eq!(r["bucketSeconds"], 300);
    assert_eq!(totals(&r), [("fd00::1".to_string(), 4321), ("10.0.0.2".to_string(), 10)]);
    assert_eq!(totals(&app.get(&format!("{path}&externalOnly=true")).await.ok()), [("10.0.0.1".to_string(), 4020)]);
    assert_eq!(totals(&app.get(&format!("{path}&deviceId={other}")).await.ok()), [("10.0.0.2".to_string(), 10)]);

    // Rows older than an hour are read from the rollup: they still count after leaving the raw table
    app.sql(r#"DELETE FROM "TrafficEntries" WHERE "Timestamp" BETWEEN now() - INTERVAL '1000 minutes' AND now() - INTERVAL '70 minutes'"#).await;
    assert_eq!(totals(&app.get(path).await.ok()), [("fd00::1".to_string(), 4321), ("10.0.0.2".to_string(), 10)]);

    // A deleted device takes its traffic with it, also what the rollup still holds
    app.sql(&format!(r#"DELETE FROM "Devices" WHERE "Id" = '{other}'"#)).await;
    assert_eq!(totals(&app.get(path).await.ok()), [("fd00::1".to_string(), 4321)]);
}

#[tokio::test]
async fn a_talker_seen_with_two_addresses_at_once_shows_the_ipv4_one() {
    let app = TestApp::new().await;
    let router = device(&app, "Router").await;
    app.sql(&format!(
        r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","TxBytes","RxBytes","SourceMac","SourceIp")
           SELECT '{router}', now() - INTERVAL '5 minutes', 'HTTPS', 'TCP', 1, 1, 'AA:BB:CC:00:00:01', ip FROM unnest(ARRAY['10.0.0.1', '2001:db8::1']) ip"#
    ))
    .await;
    for hours in [1, 24] {
        let r = app.get(&format!("/api/v1/traffic/timeseries/talkers?hours={hours}")).await.ok();
        assert_eq!((r["talkers"][0]["ip"].as_str(), r["talkers"][0]["totalBytes"].as_i64()), (Some("10.0.0.1"), Some(4)), "hours={hours}");
    }
}

#[tokio::test]
async fn out_of_range_hours_are_clamped() {
    let app = TestApp::new().await;
    for hours in ["1e15", "-5", "0"] {
        for path in ["applications", "geo", "timeseries", "timeseries/talkers"] {
            assert_eq!(app.get(&format!("/api/v1/traffic/{path}?hours={hours}")).await.status, StatusCode::OK, "{path}?hours={hours}");
        }
    }
    assert_eq!(app.get("/api/v1/traffic/applications?hours=abc").await.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn classify_prefers_the_queried_name_and_falls_back_to_the_cname_target() {
    let app = TestApp::new().await;
    // The queried name has its own signature: it names the service, the target only the hoster.
    let r = app.get("/api/v1/traffic/classify?protocol=TCP&port=443&hostname=formulae.brew.sh&cnameTarget=homebrew.github.io").await.ok();
    assert_eq!(r["app"], "Homebrew");
    assert_eq!(r["matchedName"], "formulae.brew.sh");
    assert_eq!(r["cnameTarget"], "homebrew.github.io");
    // No signature for the queried name: the CNAME target decides, as without CNAME resolution.
    let r = app.get("/api/v1/traffic/classify?protocol=TCP&port=443&hostname=www.schemastore.org&cnameTarget=schemastore.github.io").await.ok();
    assert_eq!(r["app"], "GitHub");
    assert_eq!(r["matchedName"], "schemastore.github.io");
    // Without a CNAME target, or a blank one, nothing changes.
    for q in ["", "&cnameTarget=", "&cnameTarget=%20"] {
        let r = app.get(&format!("/api/v1/traffic/classify?protocol=TCP&port=443&hostname=homebrew.github.io{q}")).await.ok();
        assert_eq!(r["app"], "GitHub", "{q}");
        assert_eq!(r["matchedName"], "homebrew.github.io", "{q}");
        assert_eq!(r["cnameTarget"], Value::Null, "{q}");
    }
    // IPv6 peer: the queried name still decides.
    let r = app.get("/api/v1/traffic/classify?protocol=TCP&port=443&ip=2001:db8::1&hostname=formulae.brew.sh&cnameTarget=homebrew.github.io").await.ok();
    assert_eq!(r["app"], "Homebrew");
}
