//! Client directory: merges ARP, DHCP, neighbour and bridge data into clients and their sessions.

use super::*;

impl PollingService {
    fn client_hostname(&self, lease: Option<&str>, ipv4: Option<&str>, ipv6s: &[&str]) -> Option<String> {
        if let Some(l) = lease {
            return Some(l.to_string());
        }
        if let Some(n) = ipv4.and_then(|ip| self.dns_name(ip)) {
            return Some(n.record_name());
        }
        for ip in ipv6s {
            if let Some(n) = self.dns_name(ip.trim()) {
                return Some(n.record_name());
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn sync_clients(
        &self,
        ctx: &AppCtx,
        device: &Device,
        arps: &[ArpEntry],
        result: &DevicePollResult,
        per_client: &ClientBytes,
        subnets: &Subnets,
        router_own: (i64, i64),
        secondary: &CiMap<CiSet>,
        elapsed: f64,
        ros: Option<&crate::polling::routeros::SharedClient>,
        clients_module: bool,
    ) -> Vec<(Change, String, Option<String>, Option<String>)> {
        // Devices are polled side by side, and each sync loads all clients and writes whole rows back
        let _one_at_a_time = self.client_sync.lock().await;
        match self.sync_clients_inner(ctx, device, arps, result, per_client, subnets, router_own, secondary, elapsed, ros, clients_module).await {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!("Failed to sync unified clients from {}: {e:#}", device.name);
                vec![]
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn sync_clients_inner(
        &self,
        ctx: &AppCtx,
        device: &Device,
        arps: &[ArpEntry],
        result: &DevicePollResult,
        per_client: &ClientBytes,
        subnets: &Subnets,
        router_own: (i64, i64),
        secondary: &CiMap<CiSet>,
        elapsed: f64,
        ros: Option<&crate::polling::routeros::SharedClient>,
        clients_module: bool,
    ) -> anyhow::Result<Vec<(Change, String, Option<String>, Option<String>)>> {
        let bytes_of = |ip: &str| per_client.get(&ip.to_lowercase()).copied();
        let arp_macs: HashSet<String> = arps.iter().filter(|a| a.is_complete).map(|a| a.mac_address.to_uppercase()).collect();
        let loaded = sqlx::query_as::<_, Client>(r#"SELECT * FROM "Clients""#).fetch_all(&ctx.db).await?;
        let originals: HashMap<i64, Client> = loaded.iter().map(|c| (c.id, c.clone())).collect();
        // Insertion-ordered map by upper-case MAC
        let mut order: Vec<String> = vec![];
        let mut clients: HashMap<String, Client> = HashMap::new();
        for c in loaded {
            let k = c.mac_address.to_uppercase();
            if !clients.contains_key(&k) {
                order.push(k.clone());
            }
            clients.insert(k, c);
        }
        let mut deleted: Vec<i64> = vec![];
        let now = Utc::now();
        let remove = |clients: &mut HashMap<String, Client>, deleted: &mut Vec<i64>, mac: &str| {
            if let Some(c) = clients.remove(mac)
                && c.id != 0
            {
                deleted.push(c.id);
            }
        };

        for ip in result.unresolved_arp_ips.iter() {
            let ghost = synthetic_mac_from_ip(ip).to_uppercase();
            if clients.contains_key(&ghost) {
                remove(&mut clients, &mut deleted, &ghost);
            }
        }
        let expiry = now - synthetic_client_lifetime();
        for mac in order.clone() {
            let Some(c) = clients.get(&mac) else { continue };
            if !mac.starts_with(SYNTHETIC_MAC_PREFIX) {
                continue;
            }
            let Some(ip) = &c.ip_address else { continue };
            if !is_in_local_subnet(ip, subnets) || c.last_seen_at >= expiry {
                continue;
            }
            remove(&mut clients, &mut deleted, &mac);
        }
        for mac in order.clone() {
            let Some(c) = clients.get(&mac) else { continue };
            let Some(ip) = &c.ip_address else { continue };
            if !ip.contains(':') || !synthetic_mac_from_ip(ip).eq_ignore_ascii_case(&mac) {
                continue;
            }
            tracing::info!("Removed legacy IPv6 placeholder client {mac} ({ip})");
            remove(&mut clients, &mut deleted, &mac);
        }

        let mut arp_known: CiSet = result.unresolved_arp_ips.clone();
        for a in arps {
            arp_known.insert(&a.ip_address);
            if let Some(v6) = &a.ipv6_address {
                for ip in v6.split(',').filter(|x| !x.is_empty()) {
                    arp_known.insert(ip);
                }
            }
            if let Some(sec) = secondary.get(&a.mac_address.to_uppercase()) {
                arp_known.extend(sec.iter());
            }
        }

        for a in arps.iter().filter(|a| a.is_complete) {
            let mac = a.mac_address.to_uppercase();
            let lease_owns = result.dhcp_bound_macs.contains(&mac);
            let ip6s: Vec<&str> = a.ipv6_address.as_deref().map(|v| v.split(',').filter(|x| !x.is_empty()).collect()).unwrap_or_default();
            let ipv4 = if a.ip_address.is_empty() { None } else { Some(a.ip_address.as_str()) };
            let hostname = self.client_hostname(a.hostname.as_deref(), Some(a.ip_address.as_str()), &ip6s);
            arp_known.insert(&a.ip_address);
            for ip in &ip6s {
                arp_known.insert(ip);
            }
            let vendor = result.dhcp_vendor_classes.get(&mac).cloned();
            let sec = secondary.get(&mac);
            if let Some(s) = sec {
                arp_known.extend(s.iter());
            }
            let mut cb = bytes_of(&a.ip_address).unwrap_or((0, 0));
            for ip in &ip6s {
                if let Some(b) = bytes_of(ip) {
                    cb.0 += b.0;
                    cb.1 += b.1;
                }
            }
            if let Some(s) = sec {
                for ip in s.iter() {
                    if let Some(b) = bytes_of(ip) {
                        cb.0 += b.0;
                        cb.1 += b.1;
                    }
                }
            }
            let mut merge_ips: Vec<String> = vec![a.ip_address.clone()];
            if let Some(s) = sec {
                merge_ips.extend(s.iter().cloned());
            }
            for ip in merge_ips {
                let syn = synthetic_mac_from_ip(&ip).to_uppercase();
                if syn != mac
                    && let Some(s) = clients.get(&syn)
                {
                    cb.0 += s.tx_bytes;
                    cb.1 += s.rx_bytes;
                    remove(&mut clients, &mut deleted, &syn);
                }
            }
            match clients.get_mut(&mac) {
                Some(c) => {
                    // Another router may only see it with a shared address, which doesn't replace its own unless
                    // another host has that now
                    let is_taken = |own: &str| arps.iter().any(|o| o.is_complete && o.ip_address == own && !o.mac_address.eq_ignore_ascii_case(&mac));
                    if let Some(ip) = ipv4
                        && (ctx.ext.shared_addresses.may_replace(c.ip_address.as_deref(), ip) || c.ip_address.as_deref().is_some_and(is_taken))
                    {
                        c.ip_address = Some(ip.to_string());
                    }
                    c.ipv6_address = a.ipv6_address.clone();
                    if a.link_local_ipv6.is_some() {
                        c.link_local_ipv6 = a.link_local_ipv6.clone();
                    }
                    if hostname.is_some() {
                        c.hostname = hostname.clone();
                    } else if lease_owns && c.source == "Mikrotik" {
                        c.hostname = None;
                    }
                    if vendor.is_some() {
                        c.dhcp_vendor_class = vendor.clone();
                    }
                    if device.device_type == DeviceType::RouterOsRouter || c.interface.is_none() {
                        c.interface = a.interface.clone();
                    }
                    if cb.0 > 0 || cb.1 > 0 || c.is_connected {
                        c.is_connected = true;
                        c.last_seen_at = now;
                    }
                    if cb.0 > 0 || cb.1 > 0 {
                        c.tx_rate = (cb.0 as f64 / elapsed) as i64;
                        c.rx_rate = (cb.1 as f64 / elapsed) as i64;
                        c.tx_bytes += cb.0;
                        c.rx_bytes += cb.1;
                    } else {
                        c.tx_rate = 0;
                        c.rx_rate = 0;
                    }
                    if c.source == "UniFi" {
                        c.source = "Multiple".into();
                    } else if c.source != "Multiple" {
                        c.source = "Mikrotik".into();
                    }
                    if c.mac_vendor.is_none() {
                        c.mac_vendor = ctx.mac_vendor.lookup(Some(&a.mac_address));
                    }
                }
                None => {
                    let c = Client {
                        mac_address: a.mac_address.clone(),
                        ip_address: ipv4.map(str::to_string),
                        ipv6_address: a.ipv6_address.clone(),
                        link_local_ipv6: a.link_local_ipv6.clone(),
                        hostname: hostname.clone(),
                        dhcp_vendor_class: vendor.clone(),
                        interface: a.interface.clone(),
                        source: "Mikrotik".into(),
                        icon: "unknown".into(),
                        mac_vendor: ctx.mac_vendor.lookup(Some(&a.mac_address)),
                        is_connected: true,
                        tx_bytes: cb.0,
                        rx_bytes: cb.1,
                        prev_tx_bytes: cb.0,
                        prev_rx_bytes: cb.1,
                        first_seen_at: now,
                        last_seen_at: now,
                        ..Default::default()
                    };
                    order.push(mac.clone());
                    clients.insert(mac.clone(), c);
                }
            }
        }

        // Fallback: synthetic clients for connection-tracking IPs without an ARP entry
        let mut per_client_sorted: Vec<(&String, &(i64, i64))> = per_client.iter().collect();
        per_client_sorted.sort_by(|a, b| a.0.cmp(b.0));
        let synthetic_eligible =
            |ip: &str| is_synthetic_client_ip(ip) && !arp_known.contains(ip) && is_in_local_subnet(ip, subnets) && !is_link_local_ip(ip);
        for (ip, (tx, rx)) in &per_client_sorted {
            if !synthetic_eligible(ip) {
                continue;
            }
            let syn = synthetic_mac_from_ip(ip);
            let mac = syn.to_uppercase();
            let hostname = self.dns_name(ip).map(DnsName::record_name);
            match clients.get_mut(&mac) {
                Some(c) => {
                    c.ip_address = Some((*ip).clone());
                    if hostname.is_some() {
                        c.hostname = hostname;
                    }
                    c.is_connected = true;
                    c.last_seen_at = now;
                    if *tx > 0 || *rx > 0 {
                        c.tx_rate = (*tx as f64 / elapsed) as i64;
                        c.rx_rate = (*rx as f64 / elapsed) as i64;
                        c.tx_bytes += tx;
                        c.rx_bytes += rx;
                    } else {
                        c.tx_rate = 0;
                        c.rx_rate = 0;
                    }
                    if c.source == "UniFi" {
                        c.source = "Multiple".into();
                    } else if c.source != "Multiple" {
                        c.source = "Mikrotik".into();
                    }
                }
                None => {
                    order.push(mac.clone());
                    clients.insert(
                        mac,
                        Client {
                            mac_address: syn,
                            ip_address: Some((*ip).clone()),
                            hostname,
                            source: "Mikrotik".into(),
                            icon: "unknown".into(),
                            is_connected: true,
                            tx_bytes: *tx,
                            rx_bytes: *rx,
                            tx_rate: (*tx as f64 / elapsed) as i64,
                            rx_rate: (*rx as f64 / elapsed) as i64,
                            first_seen_at: now,
                            last_seen_at: now,
                            ..Default::default()
                        },
                    );
                }
            }
        }

        let router_mac = router_client_mac(device);
        if router_own.0 > 0 || router_own.1 > 0 {
            let mut ip4: Option<String> = None;
            let mut ip6s: Vec<String> = vec![];
            for ip in result.own_ip_addresses.iter() {
                match ip.parse::<IpAddr>() {
                    Ok(IpAddr::V4(_)) => {
                        if ip4.is_none() {
                            ip4 = Some(ip.clone());
                        }
                    }
                    Ok(IpAddr::V6(_)) => ip6s.push(ip.clone()),
                    Err(_) => {}
                }
            }
            let ip6 = if ip6s.is_empty() { None } else { Some(ip6s.join(",")) };
            match clients.get_mut(&router_mac) {
                Some(c) => {
                    c.hostname = Some(device.name.clone());
                    c.ip_address = ip4;
                    c.ipv6_address = ip6;
                    c.tx_rate = (router_own.0 as f64 / elapsed) as i64;
                    c.rx_rate = (router_own.1 as f64 / elapsed) as i64;
                    c.tx_bytes += router_own.0;
                    c.rx_bytes += router_own.1;
                    c.is_connected = true;
                    c.last_seen_at = now;
                    if c.source == "UniFi" {
                        c.source = "Multiple".into();
                    } else if c.source != "Multiple" {
                        c.source = "Mikrotik".into();
                    }
                }
                None => {
                    order.push(router_mac.clone());
                    clients.insert(
                        router_mac.clone(),
                        Client {
                            mac_address: device.mac_address.clone().unwrap_or_else(|| router_mac.clone()),
                            ip_address: ip4,
                            ipv6_address: ip6,
                            hostname: Some(device.name.clone()),
                            // Automatic: the rules make the router's own row a router (by vendor, or its placeholder MAC)
                            icon: crate::services::device_types::AUTOMATIC.into(),
                            source: "Mikrotik".into(),
                            is_connected: true,
                            mac_vendor: ctx.mac_vendor.lookup(Some(device.mac_address.as_deref().unwrap_or(""))),
                            tx_bytes: router_own.0,
                            rx_bytes: router_own.1,
                            tx_rate: (router_own.0 as f64 / elapsed) as i64,
                            rx_rate: (router_own.1 as f64 / elapsed) as i64,
                            is_wired: Some(true),
                            first_seen_at: now,
                            last_seen_at: now,
                            ..Default::default()
                        },
                    );
                }
            }
        } else if let Some(c) = clients.get_mut(&router_mac) {
            c.tx_rate = 0;
            c.rx_rate = 0;
            c.is_connected = true;
            c.last_seen_at = now;
        }

        let mut handled: HashSet<String> = arp_macs.clone();
        for (ip, _) in &per_client_sorted {
            if is_synthetic_client_ip(ip) && !arp_known.contains(ip) && is_in_local_subnet(ip, subnets) {
                handled.insert(synthetic_mac_from_ip(ip).to_uppercase());
            }
        }
        handled.insert(router_mac.clone());
        let polled = Instant::now();
        for mac in &handled {
            self.client_polled.insert(mac.clone(), polled);
        }
        let mut device_known: HashSet<String> = arps.iter().map(|a| a.mac_address.to_uppercase()).collect();
        device_known.insert(router_mac.clone());
        for (ip, _) in &per_client_sorted {
            if is_synthetic_client_ip(ip) && !arp_known.contains(ip) && is_in_local_subnet(ip, subnets) {
                device_known.insert(synthetic_mac_from_ip(ip).to_uppercase());
            }
        }
        for (mac, c) in clients.iter() {
            if mac.starts_with(SYNTHETIC_MAC_PREFIX) && c.ip_address.as_ref().is_some_and(|ip| is_in_local_subnet(ip, subnets)) {
                device_known.insert(mac.clone());
            }
        }
        let unifi = self.unifi_connected_macs.load();
        let in_unifi = |mac: &String| unifi.as_ref().as_ref().is_some_and(|(at, macs)| still_counts(at.elapsed()) && macs.contains(mac));
        let grace = Utc::now() - offline_after();
        for (mac, c) in clients.iter_mut() {
            if handled.contains(mac) || !device_known.contains(mac) {
                continue;
            }
            if c.source != "Mikrotik" && c.source != "Multiple" {
                continue;
            }
            if c.source == "Multiple" && in_unifi(mac) {
                continue;
            }
            if c.last_seen_at < grace {
                c.is_connected = false;
            }
            c.tx_rate = 0;
            c.rx_rate = 0;
        }

        // ARP-ping idle clients from the router to verify they are really still there
        let deadline = tokio::time::Instant::now() + PING_BUDGET;
        if let (Some(ros), true, true) = (ros, device.device_type == DeviceType::RouterOsRouter, clients_module)
            && let Ok(mut rc) = tokio::time::timeout_at(deadline, ros.lock()).await
        {
            let active_ips: HashSet<&String> = per_client.keys().collect();
            let mut port_to_bridge: CiMap<String> = CiMap::new();
            if let Ok(Ok(bp)) = tokio::time::timeout_at(deadline, rc.execute_cached("/interface/bridge/port/print", read_age::CONFIG, &[])).await {
                for b in bp.iter() {
                    if let (Some(p), Some(br)) = (b.get("interface"), b.get("bridge")) {
                        port_to_bridge.insert(p, br.clone());
                    }
                }
            }
            let mut mac_iface: HashMap<String, String> = HashMap::new();
            for a in arps {
                if let Some(i) = &a.interface {
                    mac_iface.insert(a.mac_address.to_uppercase(), i.clone());
                }
            }
            let cooldown = Duration::seconds(60);
            let now2 = Utc::now();
            let mut candidates: Vec<(String, String, Option<String>)> = vec![];
            for mac in &order {
                let Some(c) = clients.get(mac) else { continue };
                if !c.is_connected || !arp_macs.contains(mac) {
                    continue;
                }
                let Some(ip) = &c.ip_address else { continue };
                if c.tx_rate > 0 || c.rx_rate > 0 || active_ips.contains(&ip.to_lowercase()) {
                    self.ping_misses.remove(&ip.to_lowercase());
                    continue;
                }
                if mac.eq_ignore_ascii_case(&router_mac) {
                    continue;
                }
                if self.last_ping_time.get(&ip.to_lowercase()).is_some_and(|l| now2 - *l < cooldown) {
                    continue;
                }
                candidates.push((mac.clone(), ip.clone(), mac_iface.get(mac).cloned()));
            }
            for (mac, ip, iface) in candidates {
                // The rest is verified on the next polls. A ping cut short would cost the connection, so none
                // is started that might not finish in time
                if tokio::time::Instant::now() + PING_TIMEOUT > deadline || rc.ensure_usable().is_err() {
                    break;
                }
                let key = ip.to_lowercase();
                self.last_ping_time.insert(key.clone(), Utc::now());
                let bridge = iface.as_ref().map(|i| port_to_bridge.get(i).cloned().unwrap_or_else(|| i.clone()));
                let mut args = vec![("address", ip.as_str())];
                if let Some(b) = &bridge {
                    args.extend([("arp-ping", "yes"), ("interface", b.as_str())]);
                }
                args.extend([("count", "1"), ("interval", "1")]);
                let res = tokio::time::timeout(PING_TIMEOUT, rc.execute("/ping", &args)).await.unwrap_or_else(|_| Err(anyhow::anyhow!("timed out")));
                match res {
                    Ok(rows) => {
                        let reachable = rows.iter().any(|r| r.contains_key("time") || r.get("received").is_some_and(|v| v != "0"));
                        if reachable {
                            self.ping_misses.remove(&key);
                            continue;
                        }
                        let misses = {
                            let mut e = self.ping_misses.entry(key.clone()).or_insert(0);
                            *e += 1;
                            *e
                        };
                        if misses < PING_MISSES_FOR_OFFLINE {
                            self.last_ping_time.insert(key, Utc::now() - cooldown + Duration::seconds(10));
                            continue;
                        }
                        self.ping_misses.remove(&key);
                        if let Some(c) = clients.get_mut(&mac) {
                            c.is_connected = false;
                        }
                    }
                    Err(e) => tracing::debug!("Ping verify failed for {ip}: {e}"),
                }
            }
        }

        // Merge leftover synthetic duplicates into the client now using their IP. Clients with a MAC of their own
        // stay apart: an address moves on to the next device, and other sites use the same private ranges
        let mut by_ip: Vec<(String, Vec<String>)> = vec![];
        for mac in &order {
            let Some(c) = clients.get(mac) else { continue };
            let Some(ip) = &c.ip_address else { continue };
            match by_ip.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(ip)) {
                Some((_, v)) => v.push(mac.clone()),
                None => by_ip.push((ip.clone(), vec![mac.clone()])),
            }
        }
        for (_, macs) in by_ip {
            if macs.len() < 2 {
                continue;
            }
            let synthetic = |m: &String| m.starts_with(SYNTHETIC_MAC_PREFIX);
            let Some(real) = macs.iter().max_by_key(|m| (!synthetic(m), clients[*m].is_connected, clients[*m].last_seen_at)).cloned() else { continue };
            let (mut tx, mut rx) = (0, 0);
            for m in macs.iter().filter(|m| **m != real && synthetic(m)) {
                tx += clients[m].tx_bytes;
                rx += clients[m].rx_bytes;
                remove(&mut clients, &mut deleted, m);
            }
            if let Some(r) = clients.get_mut(&real) {
                r.tx_bytes += tx;
                r.rx_bytes += rx;
            }
        }

        // Persist clients: deletes, updates (changed rows only), inserts
        let mut joined: Vec<Client> = vec![];
        let mut tx = ctx.db.begin().await?;
        if !deleted.is_empty() {
            sqlx::query(r#"DELETE FROM "Clients" WHERE "Id" = ANY($1)"#).bind(&deleted).execute(&mut *tx).await?;
        }
        for mac in &order {
            let Some(c) = clients.get_mut(mac) else { continue };
            if c.id == 0 {
                let (id, new) = insert_client(&mut tx, c).await?;
                c.id = id;
                if new && !mac.starts_with(SYNTHETIC_MAC_PREFIX) && *mac != router_mac {
                    joined.push(c.clone());
                }
            } else if originals.get(&c.id).is_some_and(|o| !client_eq(o, c)) {
                update_client(&mut tx, c).await?;
            }
        }
        tx.commit().await?;
        // A device's first poll, or the first after clients were reset, finds the whole network "new"
        if device.last_seen_at.is_some() && !originals.is_empty() {
            alert_new_clients(ctx, &joined);
        }

        if !clients_module {
            return Ok(vec![]);
        }

        // Sessions
        let open_rows = sqlx::query_as::<_, ClientSession>(r#"SELECT * FROM "ClientSessions" WHERE "DisconnectedAt" IS NULL"#).fetch_all(&ctx.db).await?;
        let mut open: HashMap<i64, ClientSession> = HashMap::new();
        for s in open_rows {
            match open.get(&s.client_id) {
                Some(e) if e.connected_at >= s.connected_at => {}
                _ => {
                    open.insert(s.client_id, s);
                }
            }
        }
        let grace_start = now - session_tracker::reconnect_grace();
        let closed_rows = sqlx::query_as::<_, ClientSession>(r#"SELECT * FROM "ClientSessions" WHERE "DisconnectedAt" IS NOT NULL AND "DisconnectedAt" >= $1"#)
            .bind(grace_start)
            .fetch_all(&ctx.db)
            .await?;
        let mut recent: HashMap<i64, ClientSession> = HashMap::new();
        for s in closed_rows.into_iter().filter(|s| !open.contains_key(&s.client_id)) {
            match recent.get(&s.client_id) {
                Some(e) if e.disconnected_at >= s.disconnected_at => {}
                _ => {
                    recent.insert(s.client_id, s);
                }
            }
        }
        let client_list: Vec<Client> = order.iter().filter_map(|m| clients.get(m).cloned()).collect();
        let changes = session_tracker::apply(
            &client_list,
            &mut open,
            &mut recent,
            |c| session_traffic(c, per_client, router_own, &router_mac),
            now,
        );
        let mut tx = ctx.db.begin().await?;
        let touched: HashSet<i64> = changes.touched.iter().copied().collect();
        for s in open.values().chain(recent.values()).filter(|s| touched.contains(&s.id)) {
            sqlx::query(r#"UPDATE "ClientSessions" SET "DisconnectedAt"=$2,"TxBytes"=$3,"RxBytes"=$4,"Hostname"=$5 WHERE "Id"=$1"#)
                .bind(s.id)
                .bind(s.disconnected_at)
                .bind(s.tx_bytes)
                .bind(s.rx_bytes)
                .bind(s.hostname.as_deref().map(|h| truncate(h, 200)))
                .execute(&mut *tx)
                .await?;
        }
        for s in &changes.new_sessions {
            sqlx::query(
                r#"INSERT INTO "ClientSessions" ("ClientId","ConnectedAt","DisconnectedAt","TxBytes","RxBytes","IpAddress","Interface","Signal","WifiChannel","Hostname")
                   VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)"#,
            )
            .bind(s.client_id)
            .bind(s.connected_at)
            .bind(s.disconnected_at)
            .bind(s.tx_bytes)
            .bind(s.rx_bytes)
            .bind(&s.ip_address)
            .bind(s.interface.as_deref().map(|h| truncate(h, 100)))
            .bind(s.signal)
            .bind(s.wifi_channel)
            .bind(s.hostname.as_deref().map(|h| truncate(h, 200)))
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(changes
            .transitions
            .into_iter()
            .map(|t: Transition| {
                let c = &client_list[t.client_index];
                if t.change == Change::IdentityChanged {
                    tracing::info!(
                        "Client {}: now {} (was {}) — new session",
                        c.mac_address,
                        c.hostname.as_deref().unwrap_or(""),
                        t.previous_hostname.as_deref().unwrap_or("")
                    );
                }
                (t.change, c.mac_address.clone(), c.hostname.clone(), c.ip_address.clone())
            })
            .collect())
    }
}

pub(super) fn client_eq(a: &Client, b: &Client) -> bool {
    a.ip_address == b.ip_address
        && a.ipv6_address == b.ipv6_address
        && a.link_local_ipv6 == b.link_local_ipv6
        && a.hostname == b.hostname
        && a.display_name == b.display_name
        && a.mac_vendor == b.mac_vendor
        && a.dhcp_vendor_class == b.dhcp_vendor_class
        && a.source == b.source
        && a.interface == b.interface
        && a.is_wired == b.is_wired
        && a.wifi_technology == b.wifi_technology
        && a.wifi_channel == b.wifi_channel
        && a.link_speed_mbps == b.link_speed_mbps
        && a.rssi == b.rssi
        && a.signal == b.signal
        && a.is_connected == b.is_connected
        && a.tx_rate == b.tx_rate
        && a.rx_rate == b.rx_rate
        && a.tx_bytes == b.tx_bytes
        && a.rx_bytes == b.rx_bytes
        && a.prev_tx_bytes == b.prev_tx_bytes
        && a.prev_rx_bytes == b.prev_rx_bytes
        && a.uptime_seconds == b.uptime_seconds
        && a.uplink_device_mac == b.uplink_device_mac
        && a.last_seen_at == b.last_seen_at
}

pub fn alert_new_clients(ctx: &AppCtx, joined: &[Client]) {
    for c in joined {
        let name = c.hostname.as_deref().unwrap_or(&c.mac_address);
        let mut details = vec![format!("MAC: {}", c.mac_address)];
        if crate::services::net::is_randomized_mac(&c.mac_address) {
            details.push("Private address: may be a known device with a new random MAC".into());
        } else if let Some(v) = &c.mac_vendor {
            details.push(format!("Vendor: {v}"));
        }
        if let Some(i) = &c.interface {
            details.push(format!("Interface: {i}"));
        }
        let at = c.ip_address.as_deref().map(|ip| format!(" ({ip})")).unwrap_or_default();
        // A MAC can never parse as a device id, see AlertEvent::device_id
        ctx.alerts.enqueue("NewClient", format!("New client on the network: {name}{at}"), Some(format!("client:{}", c.mac_address)), Some(details.join("\n")), None, None);
    }
}

/// The client's id, and whether it was really new (another poller may have added it meanwhile).
pub(super) async fn insert_client(tx: &mut sqlx::Transaction<'_, Postgres>, c: &Client) -> anyhow::Result<(i64, bool)> {
    Ok(sqlx::query_as(
        r#"INSERT INTO "Clients" ("MacAddress","IpAddress","Ipv6Address","LinkLocalIpv6","Hostname","DisplayName","Icon","MacVendor","DhcpVendorClass",
             "Source","Interface","IsWired","WifiTechnology","WifiChannel","LinkSpeedMbps","Rssi","Signal","IsConnected","TxRate","RxRate","TxBytes",
             "RxBytes","PrevTxBytes","PrevRxBytes","UptimeSeconds","UplinkDeviceMac","FirstSeenAt","LastSeenAt")
           VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22,$23,$24,$25,$26,$27,$28)
           ON CONFLICT ("MacAddress") DO UPDATE SET "LastSeenAt" = EXCLUDED."LastSeenAt" RETURNING "Id", xmax = 0"#,
    )
    .bind(truncate(&c.mac_address, 17))
    .bind(&c.ip_address)
    .bind(&c.ipv6_address)
    .bind(&c.link_local_ipv6)
    .bind(c.hostname.as_deref().map(|s| truncate(s, 200)))
    .bind(&c.display_name)
    .bind(&c.icon)
    .bind(c.mac_vendor.as_deref().map(|s| truncate(s, 200)))
    .bind(c.dhcp_vendor_class.as_deref().map(|s| truncate(s, 100)))
    .bind(&c.source)
    .bind(c.interface.as_deref().map(|s| truncate(s, 50)))
    .bind(c.is_wired)
    .bind(&c.wifi_technology)
    .bind(c.wifi_channel)
    .bind(c.link_speed_mbps)
    .bind(c.rssi)
    .bind(c.signal)
    .bind(c.is_connected)
    .bind(c.tx_rate)
    .bind(c.rx_rate)
    .bind(c.tx_bytes)
    .bind(c.rx_bytes)
    .bind(c.prev_tx_bytes)
    .bind(c.prev_rx_bytes)
    .bind(c.uptime_seconds)
    .bind(&c.uplink_device_mac)
    .bind(c.first_seen_at)
    .bind(c.last_seen_at)
    .fetch_one(&mut **tx)
    .await?)
}

/// Whether what UniFi reported this long ago still holds.
pub(super) fn still_counts(age: StdDuration) -> bool {
    age < UNIFI_MAX_AGE
}

/// A client's rates are out of date after this long without an update: every device had three chances to poll.
pub(super) async fn idle_after(ctx: &AppCtx) -> anyhow::Result<Duration> {
    let slowest: i32 = sqlx::query_scalar(r#"SELECT COALESCE(MAX("PollingIntervalSeconds"), 0) FROM "Devices""#).fetch_one(&ctx.db).await?;
    Ok(Duration::minutes(2).max(Duration::seconds(3 * slowest as i64)))
}

/// A client nobody reports any more counts as connected for this long.
fn offline_after() -> Duration {
    Duration::minutes(30)
}

impl PollingService {
    /// Clients are otherwise only updated by polls that succeed: without this, those of a router that went offline
    /// or was deleted (or of UniFi) stay connected with their last rates. `running` is how long polling has been
    /// going on: after a start, every client looks abandoned until the first polls are through.
    pub async fn expire_stale_clients(ctx: &AppCtx, running: StdDuration) -> anyhow::Result<()> {
        // Demo clients are never polled
        if ctx.config.seed_demo_data {
            return Ok(());
        }
        let idle_after = idle_after(ctx).await?;
        let offline_after = offline_after().max(idle_after);
        let running = Duration::from_std(running)?;
        if running < idle_after {
            return Ok(());
        }
        let _one_at_a_time = ctx.ext.polling.client_sync.lock().await;
        // Older entries say the same as none
        let idle = idle_after.to_std()?;
        ctx.ext.polling.client_polled.retain(|_, at| at.elapsed() < idle);
        let now = Utc::now();
        let mut tx = ctx.db.begin().await?;
        sqlx::query(r#"UPDATE "Clients" SET "TxRate" = 0, "RxRate" = 0 WHERE ("TxRate" <> 0 OR "RxRate" <> 0) AND "LastSeenAt" < $1"#)
            .bind(now - idle_after)
            .execute(&mut *tx)
            .await?;
        let mut gone: Vec<(i64, String, Option<String>)> = vec![];
        if running >= offline_after {
            gone = sqlx::query_as(
                r#"UPDATE "Clients" SET "IsConnected" = false WHERE "IsConnected" AND "LastSeenAt" < $1
                   RETURNING "Id", "MacAddress", COALESCE("DisplayName", "Hostname")"#,
            )
            .bind(now - offline_after)
            .fetch_all(&mut *tx)
            .await?;
            sqlx::query(
                r#"UPDATE "ClientSessions" s SET "DisconnectedAt" = GREATEST(c."LastSeenAt", s."ConnectedAt")
                   FROM "Clients" c WHERE c."Id" = s."ClientId" AND s."DisconnectedAt" IS NULL AND c."Id" = ANY($1)"#,
            )
            .bind(gone.iter().map(|g| g.0).collect::<Vec<_>>())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        if !gone.is_empty() {
            ctx.clients.invalidate();
        }
        for (_, mac, name) in gone {
            ctx.hub.client_disconnected(&mac, name.as_deref());
        }
        Ok(())
    }
}

/// Writes what polling finds out. The name and icon are the user's: they may have changed since the client was loaded.
pub(super) async fn update_client(tx: &mut sqlx::Transaction<'_, Postgres>, c: &Client) -> anyhow::Result<()> {
    sqlx::query(
        r#"UPDATE "Clients" SET "IpAddress"=$2,"Ipv6Address"=$3,"LinkLocalIpv6"=$4,"Hostname"=$5,"MacVendor"=$6,"DhcpVendorClass"=$7,
             "Source"=$8,"Interface"=$9,"IsWired"=$10,"WifiTechnology"=$11,"WifiChannel"=$12,"LinkSpeedMbps"=$13,"Rssi"=$14,"Signal"=$15,
             "IsConnected"=$16,"TxRate"=$17,"RxRate"=$18,"TxBytes"=$19,"RxBytes"=$20,"PrevTxBytes"=$21,"PrevRxBytes"=$22,"UptimeSeconds"=$23,
             "UplinkDeviceMac"=$24,"LastSeenAt"=$25 WHERE "Id"=$1"#,
    )
    .bind(c.id)
    .bind(&c.ip_address)
    .bind(&c.ipv6_address)
    .bind(&c.link_local_ipv6)
    .bind(c.hostname.as_deref().map(|s| truncate(s, 200)))
    .bind(c.mac_vendor.as_deref().map(|s| truncate(s, 200)))
    .bind(c.dhcp_vendor_class.as_deref().map(|s| truncate(s, 100)))
    .bind(&c.source)
    .bind(c.interface.as_deref().map(|s| truncate(s, 50)))
    .bind(c.is_wired)
    .bind(&c.wifi_technology)
    .bind(c.wifi_channel)
    .bind(c.link_speed_mbps)
    .bind(c.rssi)
    .bind(c.signal)
    .bind(c.is_connected)
    .bind(c.tx_rate)
    .bind(c.rx_rate)
    .bind(c.tx_bytes)
    .bind(c.rx_bytes)
    .bind(c.prev_tx_bytes)
    .bind(c.prev_rx_bytes)
    .bind(c.uptime_seconds)
    .bind(&c.uplink_device_mac)
    .bind(c.last_seen_at)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
