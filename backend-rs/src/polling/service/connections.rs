//! Connection tracking: reads the router's connection tables, classifies and aggregates traffic,
//! and keeps the live and recently closed connections.

use super::*;

impl PollingService {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn poll_connections(
        &self,
        ctx: &AppCtx,
        c: &mut RouterOsClient,
        device: &Device,
        lan: &CiSet,
        own: &CiSet,
        ip_to_mac: &CiMap<String>,
        elapsed: f64,
        modules: &ModuleState,
        read_dns: bool,
    ) -> (ClientBytes, Subnets, (i64, i64)) {
        let mut per_client: ClientBytes = HashMap::new();
        let mut router = (0i64, 0i64);
        if !modules.connections() {
            self.active_connections.remove(&device.id);
            self.closed_connections.remove(&device.id);
            self.conn_last_active.remove(&device.id);
        }
        if !modules.map() {
            self.active_geo.store(Arc::new(vec![]));
        }
        if device.device_type == DeviceType::RouterOsSwitch || !modules.needs_connection_table() {
            self.active_connections.remove(&device.id);
            self.closed_connections.remove(&device.id);
            self.conn_last_active.remove(&device.id);
            self.prev_connection_bytes.remove(&device.id);
            if read_dns && self.dns_schedule.should_dump(device.id, Utc::now(), std::iter::empty(), |_| true) {
                self.poll_dns_cache(c).await;
            }
            let subnets = fetch_local_subnets(c, lan).await;
            return (per_client, subnets, router);
        }
        let flow_details = modules.needs_flow_details();
        let write_traffic = modules.writes_traffic_entries();

        let r: anyhow::Result<Subnets> = async {
            let mut all = c.execute_words("/ip/firewall/connection/print", &[CONNECTION_PROPLIST]).await?;
            if let Ok(c6) = c.execute_words("/ipv6/firewall/connection/print", &[CONNECTION_PROPLIST]).await {
                all.extend(c6);
            }
            if read_dns {
                let dsts = connection_destination_ips(&all);
                if self.dns_schedule.should_dump(device.id, Utc::now(), dsts.iter().map(String::as_str), |ip| {
                    self.dns_reverse_map.contains_key(&ip.to_lowercase())
                }) {
                    self.poll_dns_cache(c).await;
                }
            }
            let subnets = fetch_local_subnets(c, lan).await;
            // A lost reply left a read empty or partial: flows would count as closed and clients as idle
            c.ensure_usable()?;
            let now = Utc::now();
            let bucket = now.with_minute(0).and_then(|t| t.with_second(0)).and_then(|t| t.with_nanosecond(0)).unwrap_or(now);

            #[derive(Clone)]
            struct Agg {
                protocol: String,
                port: i32,
                src_port: i32,
                dst_ip: Option<String>,
                dst_domain: Option<String>,
                dst_asn: Option<String>,
                tx: i64,
                rx: i64,
                router_own: bool,
            }
            #[derive(Clone)]
            struct Live {
                mac: Option<String>,
                domain: Option<String>,
                cname_target: Option<String>,
                app: String,
                as_name: Option<String>,
                as_domain: Option<String>,
                country_code: Option<String>,
                country_name: Option<String>,
                tx: i64,
                rx: i64,
                dtx: i64,
                drx: i64,
                count: i32,
                tcp_state: Option<String>,
                router_own: bool,
                src_port: Option<i32>,
                has_new: bool,
                timeout: Option<f64>,
                inbound: bool,
            }
            let mut traffic: Vec<((String, Option<String>, Option<String>), Agg)> = vec![];
            let mut traffic_idx: HashMap<(String, Option<String>, Option<String>), usize> = HashMap::new();
            let mut geo_agg: Vec<(String, (Option<String>, i64, i64, i64))> = vec![];
            let mut live: Vec<((String, String, i32, String), Live)> = vec![];
            let mut live_idx: HashMap<(String, String, i32, String), usize> = HashMap::new();
            let mut active_keys: HashSet<String> = HashSet::with_capacity(all.len());
            let mut prev = self.prev_connection_bytes.entry(device.id).or_default();

            for conn in &all {
                let (Some(src_raw), Some(dst_raw)) = (conn.get("src-address"), conn.get("dst-address")) else { continue };
                let proto = conn.get("protocol").cloned().unwrap_or_else(|| "tcp".into());
                let Some(src_ip) = parse_address(src_raw).0 else { continue };
                if is_link_local_ip(&src_ip) {
                    continue;
                }
                let src_local = is_in_local_subnet(&src_ip, &subnets);
                let src_router = own.contains(&src_ip);
                let mut dstnat_local: Option<String> = None;
                if !src_local && !src_router
                    && let Some(r) = conn.get("reply-src-address")
                    && let Some(rip) = parse_address(r).0
                    && is_in_local_subnet(&rip, &subnets)
                {
                    dstnat_local = Some(rip);
                }
                if !src_local && !src_router && dstnat_local.is_none() {
                    continue;
                }
                let is_dstnat = dstnat_local.is_some();
                let p = |k: &str| conn.get(k).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
                let (ob, rb, oft, rft) = (p("orig-bytes"), p("repl-bytes"), p("orig-fasttrack-bytes"), p("repl-fasttrack-bytes"));
                let mut total_tx = if oft <= ob { ob } else { ob + oft };
                let mut total_rx = if rft <= rb { rb } else { rb + rft };
                if is_dstnat {
                    std::mem::swap(&mut total_tx, &mut total_rx);
                }
                let dst_port_str = conn.get("dst-port");
                let src_port_str = conn.get("src-port");
                let mut dst_port = dst_port_str.and_then(|v| v.parse::<i32>().ok());
                let mut dst_ip = Some(dst_raw.clone());
                if dst_port.is_none() {
                    let (ip, pt) = parse_address(dst_raw);
                    dst_ip = ip;
                    dst_port = pt;
                }
                let Some(dst_ip) = dst_ip else { continue };
                let key = format!(
                    "{src_raw}:{}:{dst_raw}:{}:{proto}",
                    src_port_str.map(String::as_str).unwrap_or(""),
                    dst_port_str.map(String::as_str).unwrap_or("")
                );
                active_keys.insert(key.clone());
                let current = total_tx + total_rx;
                let prev_total = prev.insert(key, current);
                let is_new = prev_total.is_none();
                let delta = if is_new { 0 } else if current > prev_total.unwrap() { current - prev_total.unwrap() } else { 0 };
                let (mut dtx, mut drx) = (0i64, 0i64);
                if delta > 0 && current > 0 {
                    let ratio = total_tx as f64 / current as f64;
                    dtx = (delta as f64 * ratio) as i64;
                    drx = delta - dtx;
                }
                let client_ip = if is_dstnat { dstnat_local.clone().unwrap() } else { src_ip.clone() };
                let peer_ip = if is_dstnat { src_ip.clone() } else { dst_ip.clone() };
                let is_router_own = own.contains(&client_ip);

                let mut geo = None;
                let mut dst_domain: Option<String> = None;
                let mut app = String::new();
                let mut src_port: Option<i32> = None;
                if flow_details {
                    geo = ctx.geo.lookup(&peer_ip);
                    let dns = self.dns_name(&peer_ip);
                    dst_domain = dns.as_ref().map(|d| d.name.clone());
                    let cname_target = dns.as_ref().and_then(|d| d.cname_target.clone());
                    src_port = src_port_str.and_then(|v| v.parse().ok());
                    app = classifier::classify_named(
                        &proto,
                        dst_port,
                        geo.as_ref().and_then(|g| g.as_name.as_deref()),
                        geo.as_ref().and_then(|g| g.as_domain.as_deref()),
                        dst_domain.as_deref(),
                        cname_target.as_deref(),
                        dns.as_ref().is_some_and(|d| d.from_ptr),
                        src_port,
                    );
                    let lkey = (client_ip.clone(), peer_ip.clone(), dst_port.unwrap_or(0), proto.to_uppercase());
                    let client_mac = ip_to_mac.get(&client_ip).cloned();
                    let timeout = conn.get("timeout").and_then(|t| parse_routeros_duration(Some(t)));
                    match live_idx.get(&lkey) {
                        Some(&i) => {
                            let lc = &mut live[i].1;
                            if lc.mac.is_none() {
                                lc.mac = client_mac;
                            }
                            if lc.domain.is_none() {
                                lc.domain = dst_domain.clone();
                                lc.cname_target = cname_target.clone();
                            }
                            if lc.as_name.is_none() {
                                lc.as_name = geo.as_ref().and_then(|g| g.as_name.clone());
                            }
                            if lc.as_domain.is_none() {
                                lc.as_domain = geo.as_ref().and_then(|g| g.as_domain.clone());
                            }
                            lc.tx += total_tx;
                            lc.rx += total_rx;
                            lc.dtx += dtx;
                            lc.drx += drx;
                            lc.count += 1;
                            if lc.tcp_state.is_none() {
                                lc.tcp_state = conn.get("tcp-state").cloned();
                            }
                            if lc.src_port != src_port {
                                lc.src_port = None;
                            }
                            lc.has_new |= is_new;
                            if lc.timeout.is_none() || timeout.zip(lc.timeout).is_some_and(|(a, b)| a > b) {
                                lc.timeout = timeout.or(lc.timeout);
                            }
                        }
                        None => {
                            live_idx.insert(lkey.clone(), live.len());
                            live.push((
                                lkey,
                                Live {
                                    mac: client_mac,
                                    domain: dst_domain.clone(),
                                    cname_target: cname_target.clone(),
                                    app: app.clone(),
                                    as_name: geo.as_ref().and_then(|g| g.as_name.clone()),
                                    as_domain: geo.as_ref().and_then(|g| g.as_domain.clone()),
                                    country_code: geo.as_ref().map(|g| g.country_code.clone()).filter(|c| c != "??"),
                                    country_name: geo.as_ref().and_then(|g| g.country_name.clone()),
                                    tx: total_tx,
                                    rx: total_rx,
                                    dtx,
                                    drx,
                                    count: 1,
                                    tcp_state: conn.get("tcp-state").cloned(),
                                    router_own: is_router_own,
                                    src_port,
                                    has_new: is_new,
                                    timeout,
                                    inbound: is_dstnat,
                                },
                            ));
                        }
                    }
                }
                let dst_asn = geo.as_ref().and_then(|g| g.as_name.clone());
                if dtx == 0 && drx == 0 {
                    continue;
                }
                if is_router_own {
                    router.0 += dtx;
                    router.1 += drx;
                } else {
                    let e = per_client.entry(client_ip.to_lowercase()).or_insert((0, 0));
                    e.0 += dtx;
                    e.1 += drx;
                }
                if write_traffic {
                    let k = (app.clone(), Some(client_ip.clone()), dst_domain.clone());
                    match traffic_idx.get(&k) {
                        Some(&i) => {
                            let a = &mut traffic[i].1;
                            if a.dst_asn.is_none() {
                                a.dst_asn = dst_asn.clone();
                            }
                            a.tx += dtx;
                            a.rx += drx;
                            a.router_own |= is_router_own;
                        }
                        None => {
                            traffic_idx.insert(k.clone(), traffic.len());
                            traffic.push((
                                k,
                                Agg {
                                    protocol: proto.to_uppercase(),
                                    port: dst_port.unwrap_or(0),
                                    src_port: src_port.unwrap_or(0),
                                    dst_ip: Some(peer_ip.clone()),
                                    dst_domain: dst_domain.clone(),
                                    dst_asn: dst_asn.clone(),
                                    tx: dtx,
                                    rx: drx,
                                    router_own: is_router_own,
                                },
                            ));
                        }
                    }
                }
                if modules.map() && !is_router_own
                    && let Some(g) = geo.as_ref().filter(|g| g.country_code != "??")
                {
                    match geo_agg.iter_mut().find(|(cc, _)| *cc == g.country_code) {
                        Some((_, e)) => {
                            e.1 += dtx;
                            e.2 += drx;
                            e.3 += 1;
                        }
                        None => geo_agg.push((g.country_code.clone(), (g.country_name.clone(), dtx, drx, 1))),
                    }
                }
            }
            prev.retain(|k, _| active_keys.contains(k));
            drop(prev);

            // Batched PTR resolution for unnamed peers, busiest first
            let cutoff = Utc::now() - ptr_retry_after();
            let mut peer_bytes: HashMap<String, (String, i64)> = HashMap::new();
            for ((_, peer, _, _), l) in &live {
                let k = peer.to_lowercase();
                if self.dns_reverse_map.contains_key(&k) {
                    continue;
                }
                if self.ptr_attempted.get(&k).is_some_and(|f| *f >= cutoff) {
                    continue;
                }
                peer_bytes.entry(k).or_insert((peer.clone(), 0)).1 += l.tx + l.rx;
            }
            let mut unmapped: Vec<(String, i64)> = peer_bytes.into_values().collect();
            unmapped.sort_by_key(|a| std::cmp::Reverse(a.1));
            unmapped.truncate(MAX_PTR_LOOKUPS_PER_POLL);
            if !unmapped.is_empty() {
                let resolver = &ctx.ext.resolver;
                let deadline = tokio::time::Instant::now() + PTR_LOOKUP_TIMEOUT;
                let futs = unmapped.into_iter().map(|(ip, _)| async move {
                    let key = ip.to_lowercase();
                    self.ptr_attempted.insert(key.clone(), Utc::now());
                    let Ok(addr) = ip.parse::<IpAddr>() else { return };
                    let r = tokio::time::timeout_at(deadline, async {
                        let _permit = PTR_LOOKUP_GATE.acquire().await.ok()?;
                        resolver.reverse_lookup(addr).await.ok()
                    })
                    .await;
                    match r {
                        Ok(Some(names)) => {
                            if let Some(n) = crate::services::net::first_ptr(&names) {
                                let name = n.to_utf8().trim_end_matches('.').to_lowercase();
                                if !name.is_empty() && name != key {
                                    self.dns_reverse_map.entry(key.clone()).or_insert(DnsName { name, cname_target: None, from_ptr: true });
                                    self.ptr_attempted.remove(&key);
                                }
                            }
                        }
                        Ok(None) => {}
                        Err(_) => {
                            self.ptr_attempted.remove(&key);
                        }
                    }
                });
                futures::future::join_all(futs).await;
            }

            for ((_, peer, port, proto), lc) in live.iter_mut() {
                let Some(dns) = self.dns_name(peer) else { continue };
                if Some(&dns.name) == lc.domain.as_ref() && dns.cname_target == lc.cname_target {
                    continue;
                }
                let geo = ctx.geo.lookup(peer);
                lc.domain = Some(dns.name.clone());
                lc.cname_target = dns.cname_target.clone();
                lc.app = classifier::classify_named(
                    proto,
                    if *port == 0 { None } else { Some(*port) },
                    geo.as_ref().and_then(|g| g.as_name.as_deref()),
                    geo.as_ref().and_then(|g| g.as_domain.as_deref()),
                    Some(&dns.name),
                    dns.cname_target.as_deref(),
                    dns.from_ptr,
                    lc.src_port,
                );
            }

            if modules.map() {
                let mut by_cc: Vec<(String, ActiveGeoCountryDto)> = vec![];
                for (_, l) in &live {
                    if l.router_own {
                        continue;
                    }
                    let Some(cc) = &l.country_code else { continue };
                    match by_cc.iter_mut().find(|(k, _)| k == cc) {
                        Some((_, e)) => {
                            if e.country_name.is_none() {
                                e.country_name = l.country_name.clone();
                            }
                            e.connection_count += l.count as i64;
                            e.tx_bytes += l.tx;
                            e.rx_bytes += l.rx;
                        }
                        None => by_cc.push((
                            cc.clone(),
                            ActiveGeoCountryDto {
                                country_code: cc.clone(),
                                country_name: l.country_name.clone(),
                                connection_count: l.count as i64,
                                tx_bytes: l.tx,
                                rx_bytes: l.rx,
                            },
                        )),
                    }
                }
                let mut v: Vec<ActiveGeoCountryDto> = by_cc.into_iter().map(|(_, d)| d).collect();
                v.sort_by_key(|a| std::cmp::Reverse(a.tx_bytes + a.rx_bytes));
                self.active_geo.store(Arc::new(v));
            }

            if modules.connections() || modules.security() {
                let snap = Utc::now();
                let mut last_active = self.conn_last_active.entry(device.id).or_default();
                let mut open: Vec<ActiveConnectionDto> = live
                    .iter()
                    .map(|((cip, pip, port, proto), l)| {
                        let key = format!("{cip}|{pip}|{port}|{proto}");
                        let active = l.dtx + l.drx > 0 || l.has_new;
                        if active || !last_active.contains_key(&key) {
                            last_active.insert(key.clone(), snap);
                        }
                        let idle = last_active.get(&key).map(|s| (snap - *s).num_milliseconds() as f64 / 1000.0);
                        ActiveConnectionDto {
                            id: format!("{}|{key}", device.id),
                            device_id: device.id,
                            device_name: device.name.clone(),
                            protocol: proto.clone(),
                            client_ip: cip.clone(),
                            client_mac: l.mac.clone(),
                            client_name: None,
                            client_icon: None,
                            client_id: None,
                            peer_ip: pip.clone(),
                            port: if *port == 0 { None } else { Some(*port) },
                            source_port: l.src_port,
                            domain: l.domain.clone(),
                            cname_target: l.cname_target.clone(),
                            application: l.app.clone(),
                            as_name: l.as_name.clone(),
                            as_domain: l.as_domain.clone(),
                            country_code: l.country_code.clone(),
                            country_name: l.country_name.clone(),
                            tx_bytes: l.tx,
                            rx_bytes: l.rx,
                            total_bytes: l.tx + l.rx,
                            tx_rate: (l.dtx as f64 / elapsed) as i64,
                            rx_rate: (l.drx as f64 / elapsed) as i64,
                            connection_count: l.count,
                            tcp_state: l.tcp_state.clone(),
                            is_router_originated: l.router_own,
                            is_active: active,
                            idle_seconds: idle,
                            is_open: true,
                            closed_seconds: None,
                            timeout_seconds: l.timeout,
                            is_inbound: l.inbound,
                        }
                    })
                    .collect();
                open.sort_by_key(|a| std::cmp::Reverse(a.total_bytes));
                let flagged: HashSet<String> =
                    if modules.security() { ctx.ext.ids.evaluate_connections(ctx, device.id, &open, snap) } else { HashSet::new() };
                if modules.connections() {
                    let published: Vec<ActiveConnectionDto> = if open.len() <= MAX_LIVE_CONNECTIONS {
                        open
                    } else {
                        let mut p: Vec<ActiveConnectionDto> = open[..MAX_LIVE_CONNECTIONS].to_vec();
                        p.extend(open[MAX_LIVE_CONNECTIONS..].iter().filter(|c| flagged.contains(&c.id)).take(MAX_FLAGGED_BEYOND_CAP).cloned());
                        p
                    };
                    let closed = self.track_closed(device.id, &published, snap);
                    let mut all_items = published;
                    all_items.extend(closed);
                    self.active_connections.insert(device.id, (snap, Arc::new(all_items)));
                }
                let live_keys: HashSet<String> = live.iter().map(|((a, b, c, d), _)| format!("{a}|{b}|{c}|{d}")).collect();
                last_active.retain(|k, _| live_keys.contains(k));
            }

            // Second-pass reclassification with the freshest names
            let mut reclassified: Vec<((String, Option<String>, Option<String>), Agg)> = vec![];
            let mut remove: HashSet<usize> = HashSet::new();
            for (i, ((app, src, domain), data)) in traffic.iter().enumerate() {
                let mut new_domain = None;
                let mut cname_target = None;
                let mut from_ptr = false;
                if let Some(d) = data.dst_ip.as_ref().and_then(|ip| self.dns_name(ip)) {
                    new_domain = Some(d.name);
                    cname_target = d.cname_target;
                    from_ptr = d.from_ptr;
                }
                let new_domain = new_domain.or(domain.clone());
                let Some(nd) = new_domain else { continue };
                let geo = data.dst_ip.as_ref().and_then(|ip| ctx.geo.lookup(ip));
                let fresh = classifier::classify_named(
                    &data.protocol,
                    Some(data.port),
                    geo.as_ref().and_then(|g| g.as_name.as_deref()),
                    geo.as_ref().and_then(|g| g.as_domain.as_deref()),
                    Some(&nd),
                    cname_target.as_deref(),
                    from_ptr,
                    Some(data.src_port),
                );
                if fresh == *app && Some(&nd) == domain.as_ref() {
                    continue;
                }
                remove.insert(i);
                let nk = (fresh, src.clone(), Some(nd.clone()));
                let mut nd_data = data.clone();
                nd_data.dst_domain = Some(nd);
                match reclassified.iter_mut().find(|(k, _)| *k == nk) {
                    Some((_, e)) => {
                        if e.dst_asn.is_none() {
                            e.dst_asn = nd_data.dst_asn.clone();
                        }
                        e.tx += nd_data.tx;
                        e.rx += nd_data.rx;
                        e.router_own |= nd_data.router_own;
                    }
                    None => reclassified.push((nk, nd_data)),
                }
            }
            let mut final_traffic: Vec<((String, Option<String>, Option<String>), Agg)> =
                traffic.into_iter().enumerate().filter(|(i, _)| !remove.contains(i)).map(|(_, t)| t).collect();
            for (k, v) in reclassified {
                match final_traffic.iter_mut().find(|(fk, _)| *fk == k) {
                    Some((_, e)) => *e = v,
                    None => final_traffic.push((k, v)),
                }
            }

            // Persist traffic rows in one batch
            let rows: Vec<_> = final_traffic.iter().filter(|(_, d)| d.tx != 0 || d.rx != 0).collect();
            if !rows.is_empty() {
                let mut geo_cache: HashMap<String, Option<String>> = HashMap::new();
                let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
                    r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","Port","TxBytes","RxBytes","SourceIp","SourceMac","DestinationIp","DestinationDomain","DestinationAsn","DestinationCountry","IsRouterOriginated") "#,
                );
                qb.push_values(rows, |mut b, ((app, src, _), d)| {
                    let gk = d.dst_ip.clone().unwrap_or_default();
                    let cc = geo_cache.entry(gk.clone()).or_insert_with(|| ctx.geo.lookup(&gk).map(|g| g.country_code.clone())).clone();
                    b.push_bind(device.id)
                        .push_bind(now)
                        .push_bind(truncate(app, 100))
                        .push_bind(truncate(&d.protocol, 10))
                        .push_bind(d.port)
                        .push_bind(d.tx)
                        .push_bind(d.rx)
                        .push_bind(src.clone())
                        .push_bind(src.as_ref().and_then(|s| ip_to_mac.get(s).cloned()))
                        .push_bind(d.dst_ip.clone())
                        .push_bind(d.dst_domain.as_deref().map(|s| truncate(s, 255)))
                        .push_bind(d.dst_asn.as_deref().map(|s| truncate(s, 200)))
                        .push_bind(cc)
                        .push_bind(d.router_own);
                });
                qb.build().execute(&ctx.db).await?;
            }
            for (cc, (name, tx, rx, count)) in geo_agg {
                if tx == 0 && rx == 0 {
                    continue;
                }
                sqlx::query(
                    r#"INSERT INTO "GeoTrafficSummaries" ("BucketTime","CountryCode","CountryName","TxBytes","RxBytes","ConnectionCount")
                       VALUES ($1,$2,$3,$4,$5,$6)
                       ON CONFLICT ("BucketTime","CountryCode") DO UPDATE SET "TxBytes" = "GeoTrafficSummaries"."TxBytes" + EXCLUDED."TxBytes",
                         "RxBytes" = "GeoTrafficSummaries"."RxBytes" + EXCLUDED."RxBytes",
                         "ConnectionCount" = "GeoTrafficSummaries"."ConnectionCount" + EXCLUDED."ConnectionCount""#,
                )
                .bind(bucket)
                .bind(&cc)
                .bind(name)
                .bind(tx)
                .bind(rx)
                .bind(count)
                .execute(&ctx.db)
                .await?;
            }
            Ok(subnets)
        }
        .await;
        match r {
            Ok(s) => (per_client, s, router),
            Err(e) => {
                tracing::warn!("Failed to fetch connection tracking from {}: {e:#}", device.name);
                (per_client, vec![], router)
            }
        }
    }

    fn track_closed(&self, device: Uuid, open: &[ActiveConnectionDto], now: Ts) -> Vec<ActiveConnectionDto> {
        let open_ids: HashSet<&str> = open.iter().map(|c| c.id.as_str()).collect();
        let mut store = self.closed_connections.entry(device).or_default();
        if let Some(prev) = self.active_connections.get(&device) {
            for c in prev.1.iter() {
                if c.is_open && !open_ids.contains(c.id.as_str()) {
                    store.entry(c.id.clone()).or_insert((now, c.clone()));
                }
            }
        }
        store.retain(|id, (closed_at, _)| !open_ids.contains(id.as_str()) && now - *closed_at <= closed_connection_retention());
        let mut out: Vec<ActiveConnectionDto> = store
            .values()
            .map(|(at, d)| {
                let mut d = d.clone();
                d.is_open = false;
                d.is_active = false;
                d.tx_rate = 0;
                d.rx_rate = 0;
                d.closed_seconds = Some((now - *at).num_milliseconds() as f64 / 1000.0);
                d.timeout_seconds = None;
                d
            })
            .collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.total_bytes));
        out
    }
}
