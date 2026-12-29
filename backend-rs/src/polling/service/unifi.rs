//! UniFi Network Application: adopted devices, clients and networks.

use super::*;
use super::clients::{client_eq, idle_after, insert_client, update_client};

impl PollingService {
    pub async fn poll_unifi(ctx: &AppCtx) {
        // Demo mode (E2E): the seeded console keeps its state, there is none behind it
        if ctx.config.seed_demo_data {
            return;
        }
        let cfg = match sqlx::query_as::<_, crate::models::UnifiConfig>(r#"SELECT * FROM "UnifiConfigs" LIMIT 1"#).fetch_optional(&ctx.db).await {
            Ok(c) => c.filter(|c| c.enabled && c.site_name.is_some()),
            Err(_) => return,
        };
        let Some(cfg) = cfg else {
            ctx.ext.polling.unifi_connected_macs.store(Arc::new(None));
            return;
        };
        if let Err(e) = Self::poll_unifi_inner(ctx, &cfg).await {
            tracing::warn!("UniFi polling failed: {e:#}");
            let status = crate::services::unifi_api::error_status(&e);
            let _ = sqlx::query(r#"UPDATE "UnifiConfigs" SET "ConnectionStatus" = $2 WHERE "Id" = $1"#).bind(cfg.id).bind(status).execute(&ctx.db).await;
        }
    }

    async fn poll_unifi_inner(ctx: &AppCtx, cfg: &crate::models::UnifiConfig) -> anyhow::Result<()> {
        let key = ctx.creds.unprotect(&cfg.encrypted_api_key);
        let site = cfg.site_name.clone().unwrap_or_default();
        let api = ctx.ext.unifi.connect(&cfg.api_host, &key, &crate::services::unifi_api::UnifiTls::for_config(cfg))?;
        let devices = api.devices(&site).await?;
        crate::services::unifi_api::pin_first_certificate(&ctx.db, cfg.id, &api).await?;
        let mut dev_rows = vec![];
        for d in &devices {
            let dtype = d.features.as_ref().filter(|f| !f.is_empty()).map(|f| {
                if f.iter().any(|x| x == "accessPoint") {
                    "AP".to_string()
                } else if f.iter().any(|x| x == "switching") {
                    "Switch".into()
                } else if f.iter().any(|x| x == "gateway") {
                    "Gateway".into()
                } else {
                    f[0].clone()
                }
            });
            let mut uptime = None;
            if let Some(id) = &d.id
                && let Ok(Some(s)) = api.device_stats(&site, id).await
            {
                uptime = s.uptime_sec;
            }
            dev_rows.push((d.clone(), dtype, uptime));
        }
        let api_clients = api.clients(&site).await?;
        let mut details = vec![];
        for c in &api_clients {
            let d = match &c.id {
                Some(id) => api.client_detail(&site, id).await.ok().flatten(),
                None => None,
            };
            details.push(d);
        }
        let networks = api.networks(&site).await?;

        let idle_after = idle_after(ctx).await?.to_std()?;
        let polling = &ctx.ext.polling;
        let polls_settled = polling.started.get().is_some_and(|s| s.elapsed() >= idle_after);
        let no_device_reports = |mac: &str| polls_settled && polling.client_polled.get(mac).is_none_or(|at| at.elapsed() >= idle_after);

        // Same rows as the device polls write
        let _one_at_a_time = ctx.ext.polling.client_sync.lock().await;
        let now = Utc::now();
        let mut tx = ctx.db.begin().await?;
        sqlx::query(r#"DELETE FROM "UnifiDevices" WHERE "UnifiConfigId" = $1"#).bind(cfg.id).execute(&mut *tx).await?;
        for (d, dtype, uptime) in &dev_rows {
            sqlx::query(
                r#"INSERT INTO "UnifiDevices" ("UnifiConfigId","UnifiDeviceId","Name","Mac","Model","FirmwareVersion","Status","Ip","UptimeSeconds","DeviceType","LastSeenAt")
                   VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11) ON CONFLICT ("UnifiConfigId","Mac") DO NOTHING"#,
            )
            .bind(cfg.id)
            .bind(&d.id)
            .bind(&d.name)
            .bind(d.mac_address.clone().unwrap_or_default())
            .bind(&d.model)
            .bind(&d.firmware_version)
            .bind(d.state.clone().unwrap_or_else(|| "Unknown".into()))
            .bind(&d.ip_address)
            .bind(uptime)
            .bind(dtype)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(r#"DELETE FROM "UnifiClients" WHERE "UnifiConfigId" = $1"#).bind(cfg.id).execute(&mut *tx).await?;
        let loaded = sqlx::query_as::<_, Client>(r#"SELECT * FROM "Clients""#).fetch_all(&mut *tx).await?;
        let originals: HashMap<i64, Client> = loaded.iter().map(|c| (c.id, c.clone())).collect();
        let mut order: Vec<String> = vec![];
        let mut unified: HashMap<String, Client> = HashMap::new();
        for c in loaded {
            let k = c.mac_address.to_uppercase();
            if !unified.contains_key(&k) {
                order.push(k.clone());
            }
            unified.insert(k, c);
        }
        let dev_id_to_mac: HashMap<String, String> = devices
            .iter()
            .filter_map(|d| Some((d.id.clone()?, d.mac_address.clone()?.to_uppercase())))
            .collect();
        for (c, detail) in api_clients.iter().zip(details.iter()) {
            let wired = c.type_.as_deref().is_some_and(|t| t.eq_ignore_ascii_case("WIRED"));
            let mac = c.mac_address.clone().or(c.id.clone()).unwrap_or_default();
            sqlx::query(
                r#"INSERT INTO "UnifiClients" ("UnifiConfigId","Hostname","Ip","Mac","IsWired","LastSeenAt") VALUES ($1,$2,$3,$4,$5,$6)
                   ON CONFLICT ("UnifiConfigId","Mac") DO NOTHING"#,
            )
            .bind(cfg.id)
            .bind(&c.name)
            .bind(&c.ip_address)
            .bind(&mac)
            .bind(wired)
            .bind(now)
            .execute(&mut *tx)
            .await?;
            let mu = mac.to_uppercase();
            if mu.trim().is_empty() {
                continue;
            }
            match unified.get_mut(&mu) {
                Some(u) => {
                    if let Some(ip) = &c.ip_address
                        && ctx.ext.shared_addresses.may_replace(u.ip_address.as_deref(), ip)
                    {
                        u.ip_address = Some(ip.clone());
                    }
                    if c.name.is_some() && (u.hostname.is_none() || u.source == "UniFi") {
                        u.hostname = c.name.clone();
                    }
                    u.is_wired = Some(wired);
                    mark_seen(u, no_device_reports(&mu), now);
                    if u.source == "Mikrotik" {
                        u.source = "Multiple".into();
                    } else if u.source != "Multiple" {
                        u.source = "UniFi".into();
                    }
                    if u.mac_vendor.is_none() {
                        u.mac_vendor = ctx.mac_vendor.lookup(Some(&mac));
                    }
                    if let Some(d) = detail {
                        apply_unifi_detail(u, d, wired, &dev_id_to_mac);
                    }
                }
                None => {
                    let mut n = Client {
                        mac_address: mac.clone(),
                        ip_address: c.ip_address.clone(),
                        hostname: c.name.clone(),
                        source: "UniFi".into(),
                        icon: "unknown".into(),
                        is_wired: Some(wired),
                        is_connected: true,
                        mac_vendor: ctx.mac_vendor.lookup(Some(&mac)),
                        first_seen_at: now,
                        last_seen_at: now,
                        ..Default::default()
                    };
                    if let Some(d) = detail {
                        apply_unifi_detail(&mut n, d, wired, &dev_id_to_mac);
                    }
                    order.push(mu.clone());
                    unified.insert(mu, n);
                }
            }
        }
        for d in &devices {
            let m = d.mac_address.clone().unwrap_or_default().to_uppercase();
            if m.trim().is_empty() || d.name.is_none() {
                continue;
            }
            if let Some(u) = unified.get_mut(&m)
                && u.hostname.is_none()
            {
                u.hostname = d.name.clone();
            }
        }
        let current: HashSet<String> = api_clients
            .iter()
            .map(|c| c.mac_address.clone().or(c.id.clone()).unwrap_or_default().to_uppercase())
            .filter(|m| !m.trim().is_empty())
            .collect();
        for (m, u) in unified.iter_mut() {
            if current.contains(m) || u.source != "UniFi" {
                continue;
            }
            u.is_connected = false;
            u.tx_rate = 0;
            u.rx_rate = 0;
        }
        ctx.ext.polling.unifi_connected_macs.store(Arc::new(Some((Instant::now(), current))));
        let mut joined: Vec<Client> = vec![];
        for m in &order {
            let Some(c) = unified.get_mut(m) else { continue };
            if c.id == 0 {
                let (id, new) = insert_client(&mut tx, c).await?;
                c.id = id;
                if new && !m.starts_with(SYNTHETIC_MAC_PREFIX) {
                    joined.push(c.clone());
                }
            } else if originals.get(&c.id).is_some_and(|o| !client_eq(o, c)) {
                update_client(&mut tx, c).await?;
            }
        }
        sqlx::query(r#"DELETE FROM "UnifiNetworks" WHERE "UnifiConfigId" = $1"#).bind(cfg.id).execute(&mut *tx).await?;
        for n in &networks {
            sqlx::query(
                r#"INSERT INTO "UnifiNetworks" ("UnifiConfigId","Name","VlanId","Purpose","DhcpEnabled","LastUpdatedAt") VALUES ($1,$2,$3,$4,$5,$6)
                   ON CONFLICT ("UnifiConfigId","Name") DO NOTHING"#,
            )
            .bind(cfg.id)
            .bind(n.name.clone().unwrap_or_default())
            .bind(n.vlan_id)
            .bind(&n.management)
            .bind(n.enabled.unwrap_or(false))
            .bind(Utc::now())
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(r#"UPDATE "UnifiConfigs" SET "LastPolledAt" = $2, "ConnectionStatus" = 'Connected' WHERE "Id" = $1"#)
            .bind(cfg.id)
            .bind(Utc::now())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        if cfg.last_polled_at.is_some() && !originals.is_empty() {
            alert_new_clients(ctx, &joined);
        }
        Ok(())
    }
}

/// UniFi lists the client as connected. A device that reports it too decides whether it is online (it pings idle
/// clients) and how fast; once none does, that is UniFi's word, and the device's last rates are over.
fn mark_seen(c: &mut Client, no_device_reports: bool, now: Ts) {
    c.last_seen_at = now;
    if c.source == "UniFi" {
        c.is_connected = true;
    } else if no_device_reports {
        c.is_connected = true;
        c.tx_rate = 0;
        c.rx_rate = 0;
    }
}

fn apply_unifi_detail(c: &mut Client, d: &crate::services::unifi_api::ClientDetailApi, wired: bool, dev: &HashMap<String, String>) {
    c.rssi = d.rssi;
    c.signal = d.signal;
    c.uptime_seconds = d.uptime;
    c.uplink_device_mac = d.uplink_device_id.as_ref().and_then(|id| dev.get(id).cloned());
    if wired {
        c.wifi_technology = None;
        c.wifi_channel = None;
        c.link_speed_mbps = d.wired_rate_mbps;
    } else {
        c.wifi_technology = d.wifi_technology.clone();
        c.wifi_channel = d.channel;
    }
    if let (Some(tx), Some(rx)) = (d.tx_bytes, d.rx_bytes) {
        let (ptx, prx) = (c.prev_tx_bytes, c.prev_rx_bytes);
        c.tx_bytes = tx;
        c.rx_bytes = rx;
        if ptx > 0 || prx > 0 {
            c.tx_rate = if tx > ptx { (tx - ptx) / 5 } else { 0 };
            c.rx_rate = if rx > prx { (rx - prx) / 5 } else { 0 };
        } else if let (Some(tr), Some(rr)) = (d.tx_rate, d.rx_rate) {
            c.tx_rate = tr;
            c.rx_rate = rr;
        }
        c.prev_tx_bytes = tx;
        c.prev_rx_bytes = rx;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_only_unifi_still_reports_is_online_without_the_routers_rates() {
        let now = Utc::now();
        let client = |source: &str, is_connected| Client { source: source.into(), is_connected, tx_rate: 5, rx_rate: 7, ..Default::default() };
        let after = |mut c: Client, no_device_reports| {
            mark_seen(&mut c, no_device_reports, now);
            assert_eq!(c.last_seen_at, now);
            (c.is_connected, c.tx_rate, c.rx_rate)
        };
        // The router still answers: its ping check and rates stand
        assert_eq!(after(client("Multiple", false), false), (false, 5, 7));
        assert_eq!(after(client("Multiple", true), false), (true, 5, 7));
        assert_eq!(after(client("Multiple", false), true), (true, 0, 0));
        assert_eq!(after(client("Mikrotik", true), true), (true, 0, 0));
        assert_eq!(after(client("UniFi", false), true), (true, 5, 7));
    }

    #[test]
    fn what_unifi_reported_expires() {
        assert!(super::super::clients::still_counts(StdDuration::from_secs(60)));
        assert!(!super::super::clients::still_counts(UNIFI_MAX_AGE));
    }
}
