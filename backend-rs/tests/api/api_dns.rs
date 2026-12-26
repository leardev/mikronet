use serde_json::Value;

use crate::common::{TestApp, device};

async fn query(app: &TestApp, client: &str, domain: &str, qtype: &str, minutes_ago: i32) {
    sqlx::query(
        r#"INSERT INTO "DnsQueries" ("Timestamp","ClientIp","Domain","QueryType") VALUES (now() - make_interval(mins => $4),$1,$2,$3)"#,
    )
    .bind(client)
    .bind(domain)
    .bind(qtype)
    .bind(minutes_ago)
    .execute(&app.db)
    .await
    .unwrap();
}

async fn neighbor(app: &TestApp, interface: &str, identity: &str, ip: &str) {
    let router = device(app, "test-router").await;
    sqlx::query(
        r#"INSERT INTO "TopologyLinks" ("DeviceId","LocalInterface","RemoteIdentity","RemoteIp","LastSeenAt") VALUES ($1,$2,$3,$4,now())"#,
    )
    .bind(router)
    .bind(interface)
    .bind(identity)
    .bind(ip)
    .execute(&app.db)
    .await
    .unwrap();
}

#[tokio::test]
async fn client_names_include_neighbor_identity_for_link_local_ipv6() {
    let app = TestApp::new().await;
    neighbor(&app, "ether5", "Living-Room-TV", "fe80::d5:103c:440e:809d").await;
    assert_eq!(app.get("/api/v1/dns/client-names").await.ok()["fe80::d5:103c:440e:809d"], "Living-Room-TV");
}

#[tokio::test]
async fn client_names_normalize_scoped_ipv6_addresses() {
    let app = TestApp::new().await;
    neighbor(&app, "bridge", "Desktop-PC", "fe80::abcd%bridge").await;
    assert_eq!(app.get("/api/v1/dns/client-names").await.ok()["fe80::abcd"], "Desktop-PC");
}

#[tokio::test]
async fn client_names_prefer_the_client_table_over_neighbor_identity() {
    let app = TestApp::new().await;
    app.sql(
        r#"INSERT INTO "Clients" ("MacAddress","LinkLocalIpv6","DisplayName","IsConnected","Icon","Source","TxRate","RxRate","TxBytes","RxBytes","PrevTxBytes","PrevRxBytes","FirstSeenAt","LastSeenAt")
           VALUES ('AA:BB:CC:DD:EE:FF','fe80::1','Known-Client',true,'device','Mikrotik',0,0,0,0,0,0,now(),now())"#,
    )
    .await;
    neighbor(&app, "ether2", "Neighbor-Name", "fe80::1").await;
    assert_eq!(app.get("/api/v1/dns/client-names").await.ok()["fe80::1"], "Known-Client");
}

fn item<'a>(page: &'a Value, key: &str, value: &str) -> &'a Value {
    page["items"].as_array().unwrap().iter().find(|i| i[key] == value).unwrap_or_else(|| panic!("no {key}={value} in {page}"))
}

#[tokio::test]
async fn top_clients_count_distinct_domains_and_totals() {
    let app = TestApp::new().await;
    // Client A: 3 queries, 2 distinct domains (one repeated); client B: 1 query
    query(&app, "10.0.0.1", "a.example.com", "A", 30).await;
    query(&app, "10.0.0.1", "a.example.com", "A", 20).await;
    query(&app, "10.0.0.1", "b.example.com", "A", 10).await;
    query(&app, "10.0.0.2", "c.example.com", "AAAA", 5).await;

    let page = app.get("/api/v1/dns/top-clients?hours=1&page=1&pageSize=20").await.ok();
    assert_eq!(page["total"], 2);
    assert_eq!(page["items"].as_array().unwrap().len(), 2);
    let a = item(&page, "clientIp", "10.0.0.1");
    assert_eq!((a["queryCount"].as_i64(), a["domainCount"].as_i64()), (Some(3), Some(2)));
    let b = item(&page, "clientIp", "10.0.0.2");
    assert_eq!((b["queryCount"].as_i64(), b["domainCount"].as_i64()), (Some(1), Some(1)));
}

#[tokio::test]
async fn top_domains_count_distinct_clients_and_totals() {
    let app = TestApp::new().await;
    // Domain X: 3 queries from 2 clients (one repeated); domain Y: 1 query
    query(&app, "10.0.0.1", "x.example.com", "A", 30).await;
    query(&app, "10.0.0.1", "x.example.com", "A", 20).await;
    query(&app, "10.0.0.2", "x.example.com", "A", 10).await;
    query(&app, "10.0.0.3", "y.example.com", "AAAA", 5).await;

    let page = app.get("/api/v1/dns/top-domains?hours=1&page=1&pageSize=50").await.ok();
    assert_eq!(page["total"], 2);
    let x = item(&page, "domain", "x.example.com");
    assert_eq!((x["queryCount"].as_i64(), x["clientCount"].as_i64()), (Some(3), Some(2)));
    let y = item(&page, "domain", "y.example.com");
    assert_eq!((y["queryCount"].as_i64(), y["clientCount"].as_i64()), (Some(1), Some(1)));

    // Any part of the name, in any case; "_" and "%" are no wildcards
    let found = app.get("/api/v1/dns/top-domains?hours=1&search=Y.EXAMPLE").await.ok();
    assert_eq!((found["total"].as_i64(), found["items"][0]["domain"].as_str()), (Some(1), Some("y.example.com")));
    assert_eq!(app.get("/api/v1/dns/top-domains?hours=1&search=_").await.ok()["total"], 0);
}

#[tokio::test]
async fn client_domains_report_the_top_query_type_and_total_count() {
    let app = TestApp::new().await;
    query(&app, "10.0.0.1", "a.example.com", "A", 30).await;
    query(&app, "10.0.0.1", "a.example.com", "A", 20).await;
    query(&app, "10.0.0.1", "a.example.com", "AAAA", 10).await;
    query(&app, "10.0.0.2", "b.example.com", "A", 5).await; // another client: excluded

    let items = app.get("/api/v1/dns/client-domains?client=10.0.0.1&hours=1&pageSize=50").await.ok();
    let items = items.as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["domain"], "a.example.com");
    assert_eq!(items[0]["queryCount"], 3);
    assert_eq!(items[0]["topQueryType"], "A");
}

#[tokio::test]
async fn top_clients_merge_every_address_of_a_device_into_one_row() {
    let app = TestApp::new().await;
    app.sql(
        r#"INSERT INTO "Clients" ("MacAddress","IpAddress","Ipv6Address","LinkLocalIpv6","DisplayName","Icon","Source","TxRate","RxRate","TxBytes","RxBytes","PrevTxBytes","PrevRxBytes","FirstSeenAt","LastSeenAt")
           VALUES ('aa:bb:cc:dd:ee:01','10.32.0.21','2a00:6020::21,2a00:6020::beef','fe80::14c2:ec69:d03:42e7','MacBook','device','Mikrotik',0,0,0,0,0,0,now(),now())"#,
    )
    .await;
    query(&app, "fe80::14c2:ec69:d03:42e7", "a.example.com", "AAAA", 5).await;
    query(&app, "fe80::14c2:ec69:d03:42e7", "b.example.com", "AAAA", 4).await;
    query(&app, "fe80::14c2:ec69:d03:42e7", "b.example.com", "A", 3).await;
    query(&app, "10.32.0.21", "a.example.com", "A", 2).await;
    query(&app, "2a00:6020::beef", "c.example.com", "A", 1).await;
    query(&app, "10.5.250.5", "d.example.com", "A", 1).await; // no client owns it: its own row

    let page = app.get("/api/v1/dns/top-clients?hours=1&page=1&pageSize=20").await.ok();
    assert_eq!(page["total"], 2);
    let device = &page["items"][0];
    assert_eq!(device["clientIp"], "10.32.0.21", "the device's IPv4 leads even though fe80:: queried more");
    assert_eq!(device["queryCount"], 5);
    assert_eq!(device["domainCount"], 3, "the union a, b, c, not 2 + 1 + 1");
    assert_eq!(device["addresses"], serde_json::json!(["10.32.0.21", "fe80::14c2:ec69:d03:42e7", "2a00:6020::beef"]));
    let stranger = &page["items"][1];
    assert_eq!(stranger["clientIp"], "10.5.250.5");
    assert_eq!(stranger["addresses"], serde_json::json!(["10.5.250.5"]));
}

#[tokio::test]
async fn top_clients_page_after_merging() {
    let app = TestApp::new().await;
    for i in 1..=3 {
        for n in 0..i {
            query(&app, &format!("10.0.0.{i}"), "x.example.com", "A", n + 1).await;
        }
    }
    let page = app.get("/api/v1/dns/top-clients?hours=1&page=2&pageSize=2").await.ok();
    assert_eq!(page["total"], 3);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["clientIp"], "10.0.0.1");
}

#[tokio::test]
async fn drill_downs_accept_all_addresses_of_a_merged_device() {
    let app = TestApp::new().await;
    query(&app, "10.0.0.1", "a.example.com", "A", 3).await;
    query(&app, "fe80::1", "a.example.com", "AAAA", 2).await;
    query(&app, "fe80::1", "b.example.com", "AAAA", 1).await;
    query(&app, "10.0.0.9", "z.example.com", "A", 1).await;

    let domains = app.get("/api/v1/dns/client-domains?client=10.0.0.1,fe80::1&hours=1&pageSize=50").await.ok();
    let names: Vec<&str> = domains.as_array().unwrap().iter().map(|d| d["domain"].as_str().unwrap()).collect();
    assert_eq!(names, ["a.example.com", "b.example.com"]);
    assert_eq!(domains[0]["queryCount"], 2);

    let queries = app.get("/api/v1/dns/queries?hours=1&page=1&pageSize=50&client=10.0.0.1,%20fe80::1").await.ok();
    assert_eq!(queries["total"], 3);
}

#[tokio::test]
async fn paging_clamps_out_of_range_page_and_size() {
    let app = TestApp::new().await;
    query(&app, "10.0.0.1", "x.example.com", "A", 5).await;
    query(&app, "10.0.0.2", "y.example.com", "A", 5).await;
    for path in ["top-domains", "queries", "top-clients"] {
        let page = app.get(&format!("/api/v1/dns/{path}?hours=1&page=0&pageSize=-5")).await.ok();
        assert_eq!((page["page"].as_i64(), page["pageSize"].as_i64()), (Some(1), Some(1)), "{path}");
        assert_eq!(page["items"].as_array().unwrap().len(), 1, "{path}");
        assert_eq!(page["total"], 2, "{path}");
    }
    let page = app.get("/api/v1/dns/queries?hours=1&pageSize=100000").await.ok();
    assert_eq!(page["pageSize"], 200);
}

fn domains(page: &Value) -> Vec<&str> {
    page["items"].as_array().unwrap().iter().map(|i| i["domain"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn scope_splits_internet_names_from_local_ones() {
    let app = TestApp::new().await;
    query(&app, "10.0.0.1", "github.com", "A", 5).await;
    query(&app, "10.0.0.1", "pve01.home.loc", "A", 5).await;
    query(&app, "10.0.0.1", "nas", "A", 5).await;
    query(&app, "10.0.0.2", "1.0.0.10.in-addr.arpa", "PTR", 5).await;
    query(&app, "fd00::2", "backup.example.org", "AAAA", 5).await;
    query(&app, "fd00::2", "example.org", "A", 5).await;
    query(&app, "fd00::2", "notexample.org", "A", 5).await;
    app.put("/api/v1/settings", serde_json::json!({ "dnsLocalDomains": ["Example.org"] })).await.ok();

    let internet = app.get("/api/v1/dns/top-domains?hours=1&scope=internet").await.ok();
    let mut names = domains(&internet);
    names.sort();
    assert_eq!(names, ["github.com", "notexample.org"]);
    let local = app.get("/api/v1/dns/top-domains?hours=1&scope=local").await.ok();
    assert_eq!(local["total"], 5);
    assert_eq!(app.get("/api/v1/dns/top-domains?hours=1").await.ok()["total"], 7);

    let stats = app.get("/api/v1/dns/stats?hours=1&scope=internet").await.ok();
    assert_eq!((stats["totalQueries"].as_i64(), stats["uniqueClients"].as_i64(), stats["uniqueDomains"].as_i64()), (Some(2), Some(2), Some(2)));
    assert_eq!(app.get("/api/v1/dns/stats?hours=1&scope=all").await.ok()["totalQueries"], 7);

    let log = app.get("/api/v1/dns/queries?hours=1&scope=local&client=fd00::2").await.ok();
    assert_eq!(log["total"], 2);
    let clients = app.get("/api/v1/dns/top-clients?hours=1&scope=internet").await.ok();
    assert_eq!(item(&clients, "clientIp", "10.0.0.1")["domainCount"], 1);
    let per_client = app.get("/api/v1/dns/client-domains?hours=1&scope=internet&client=fd00::2").await.ok();
    assert_eq!(per_client[0]["domain"], "notexample.org");
    assert_eq!(per_client.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn unknown_scope_is_rejected() {
    let app = TestApp::new().await;
    assert_eq!(app.get("/api/v1/dns/top-domains?scope=lan").await.status, axum::http::StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn scope_ignores_letter_case_and_includes_subdomains_of_local_domains() {
    let app = TestApp::new().await;
    query(&app, "10.0.0.1", "NAS.LAN", "A", 5).await;
    query(&app, "10.0.0.1", "a.b.Lab.Example.net", "A", 5).await;
    query(&app, "10.0.0.1", "lab-example.net", "A", 5).await;
    app.put("/api/v1/settings", serde_json::json!({ "dnsLocalDomains": ["lab.example.net"] })).await.ok();
    assert_eq!(domains(&app.get("/api/v1/dns/top-domains?hours=1&scope=internet").await.ok()), ["lab-example.net"]);
    assert_eq!(app.get("/api/v1/dns/stats?hours=1&scope=local").await.ok()["totalQueries"], 2);
}

/// The page asks for its totals and lists at the same time: they are worked out once and agree with each other.
#[tokio::test]
async fn totals_and_lists_of_a_window_share_one_result() {
    let app = TestApp::new().await;
    query(&app, "10.0.0.1", "a.example.com", "A", 5).await;
    assert_eq!(app.get("/api/v1/dns/stats?hours=1").await.ok()["totalQueries"], 1);
    query(&app, "10.0.0.2", "b.example.com", "A", 5).await;
    for path in ["top-domains?hours=1", "top-domains?hours=1&pageSize=200&scope=internet", "top-clients?hours=1"] {
        assert_eq!(app.get(&format!("/api/v1/dns/{path}")).await.ok()["total"], 1, "{path}");
    }
    // Another window and a pinned start are results of their own
    assert_eq!(app.get("/api/v1/dns/stats?hours=2").await.ok()["totalQueries"], 2);
    let from = (chrono::Utc::now() - chrono::Duration::minutes(6)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    assert_eq!(app.get(&format!("/api/v1/dns/stats?hours=1&from={from}")).await.ok()["totalQueries"], 2);
    let from = (chrono::Utc::now() - chrono::Duration::minutes(4)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    assert_eq!(app.get(&format!("/api/v1/dns/stats?hours=1&from={from}")).await.ok()["totalQueries"], 0);

    // The log's rows are always current; its total never says less than they do
    let log = app.get("/api/v1/dns/queries?hours=1").await.ok();
    assert_eq!((log["total"].as_i64(), log["items"].as_array().map(Vec::len)), (Some(2), Some(2)));
}

#[tokio::test]
async fn a_flood_of_names_is_cut_to_the_busiest_ones() {
    let app = TestApp::new().await;
    for (domain, times) in [("rare.example.com", 1), ("busy.example.com", 3), ("some.example.com", 2)] {
        for _ in 0..times {
            query(&app, "10.0.0.1", domain, "A", 5).await;
        }
    }
    let since = chrono::Utc::now() - chrono::Duration::hours(1);
    let pairs = mikrotik_network::api::dns::load_pairs(&app.db, since, 2).await.unwrap();
    assert_eq!(pairs.iter().map(|p| (p.domain.as_str(), p.count)).collect::<Vec<_>>(), [("busy.example.com", 3), ("some.example.com", 2)]);
}

async fn refresh_rollup(app: &TestApp) {
    app.sql(r#"CALL refresh_continuous_aggregate('"DnsQueries5Min"', NULL, NULL)"#).await;
}

#[tokio::test]
async fn window_totals_are_exact_across_the_rollup_and_raw_rows() {
    let app = TestApp::new().await;
    // 30 min: newest hour (raw); 90–178 min: whole rollup buckets and the partial first bucket of a
    // 3-hour window; 182 min: just outside it
    for m in [30, 90, 150, 178, 182] {
        query(&app, "10.0.0.1", "a.example.com", "A", m).await;
    }
    query(&app, "10.0.0.2", "b.example.com", "AAAA", 100).await;
    refresh_rollup(&app).await;

    let stats = app.get("/api/v1/dns/stats?hours=3").await.ok();
    assert_eq!((stats["totalQueries"].as_i64(), stats["uniqueClients"].as_i64(), stats["uniqueDomains"].as_i64()), (Some(5), Some(2), Some(2)));

    // Rows older than an hour are read from the rollup: they still count after leaving the raw table
    app.sql(r#"DELETE FROM "DnsQueries" WHERE "Timestamp" < now() - INTERVAL '1 hour'"#).await;
    let page = app.get("/api/v1/dns/top-domains?hours=2").await.ok();
    assert_eq!(item(&page, "domain", "a.example.com")["queryCount"], 2);
    assert_eq!(item(&page, "domain", "b.example.com")["queryCount"], 1);
    let types = app.get("/api/v1/dns/query-types?hours=2").await.ok();
    assert_eq!(types, serde_json::json!([{ "type": "A", "count": 2 }, { "type": "AAAA", "count": 1 }]));
    let clients = app.get("/api/v1/dns/domain-clients?domain=a.example.com&hours=2").await.ok();
    assert_eq!(clients[0]["queryCount"], 2);
    let log = app.get("/api/v1/dns/queries?hours=2&client=10.0.0.1").await.ok();
    assert_eq!((log["total"].as_i64(), log["items"].as_array().map(Vec::len)), (Some(2), Some(1)));

    // A window inside the newest hour reads raw rows only
    let from = (chrono::Utc::now() - chrono::Duration::minutes(40)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let recent = app.get(&format!("/api/v1/dns/top-domains?from={from}")).await.ok();
    assert_eq!((recent["total"].as_i64(), item(&recent, "domain", "a.example.com")["queryCount"].as_i64()), (Some(1), Some(1)));
}

#[tokio::test]
async fn rollup_retention_follows_the_setting() {
    let app = TestApp::new().await;
    mikrotik_network::services::retention::sync_policy(&app.db, "DnsQueries5Min", 7).await.unwrap();
    let days: Vec<String> = sqlx::query_scalar(
        r#"SELECT config->>'drop_after' FROM timescaledb_information.jobs WHERE hypertable_name = 'DnsQueries5Min' AND proc_name = 'policy_retention'"#,
    )
    .fetch_all(&app.db)
    .await
    .unwrap();
    assert_eq!(days, ["7 days"]);
}

#[tokio::test]
async fn categories_come_from_the_traffic_signatures_and_leave_unknown_domains_out() {
    let app = TestApp::new().await;
    let r = app
        .post("/api/v1/dns/categories", serde_json::json!({ "domains": ["www.netflix.com.", "Chat.TeamSpeak.com", "unknown.example", ""] }))
        .await
        .ok();
    assert_eq!(r["www.netflix.com."], serde_json::json!({ "application": "Netflix", "category": "streaming" }));
    assert_eq!(r["Chat.TeamSpeak.com"]["category"], "messaging");
    assert_eq!(r.as_object().unwrap().len(), 2, "{r}");

    let long = format!("{}.netflix.com", "a".repeat(250));
    let cases = [
        (serde_json::json!([]), serde_json::json!({})),
        (serde_json::json!(["  WWW.YouTube.COM.  "]), serde_json::json!({ "  WWW.YouTube.COM.  ": { "application": "YouTube", "category": "streaming" } })),
        (serde_json::json!(["Unknown.Example."]), serde_json::json!({})),
        (serde_json::json!([long]), serde_json::json!({})),
    ];
    for (domains, expected) in cases {
        let r = app.post("/api/v1/dns/categories", serde_json::json!({ "domains": domains })).await.ok();
        assert_eq!(r, expected, "{domains}");
    }
}

#[tokio::test]
async fn categories_take_at_most_500_domains_and_need_a_viewer() {
    use crate::common::As;
    use axum::http::{Method, StatusCode};
    let app = TestApp::new().await;
    let many: Vec<String> = (0..501).map(|i| format!("d{i}.example")).collect();
    assert_eq!(app.post("/api/v1/dns/categories", serde_json::json!({ "domains": many })).await.status, StatusCode::BAD_REQUEST);
    let body = Some(serde_json::json!({ "domains": ["github.com"] }));
    assert_eq!(app.request(Method::POST, "/api/v1/dns/categories", body.clone(), As::Anonymous).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.request(Method::POST, "/api/v1/dns/categories", body, As::Viewer).await.status, StatusCode::OK);
}

#[tokio::test]
async fn domain_info_answers_many_domains_at_once_and_leaves_unknown_ones_out() {
    use crate::common::As;
    use axum::http::{Method, StatusCode};
    let app = crate::common::app_with_geoip().await;
    // An address needs no DNS server
    let names = serde_json::json!({ "domains": ["9.9.9.9", "2620:fe::fe", "10.0.0.1", "", "a".repeat(254)] });
    let quad9 = app.get("/api/v1/dns/domain-info?domain=9.9.9.9").await.ok();
    assert_eq!((quad9["countryCode"].as_str(), quad9["asName"].as_str()), (Some("US"), Some("Quad9")));
    assert_eq!(app.post("/api/v1/dns/domain-info", names.clone()).await.ok(), serde_json::json!({ "9.9.9.9": quad9, "2620:fe::fe": quad9 }));
    assert_eq!(app.get("/api/v1/dns/domain-info?domain=10.0.0.1").await.status, StatusCode::NO_CONTENT);

    let many: Vec<String> = (0..101).map(|i| format!("d{i}.example")).collect();
    assert_eq!(app.post("/api/v1/dns/domain-info", serde_json::json!({ "domains": many })).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(app.request(Method::POST, "/api/v1/dns/domain-info", Some(names.clone()), As::Anonymous).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.request(Method::POST, "/api/v1/dns/domain-info", Some(names), As::Viewer).await.status, StatusCode::OK);
}
