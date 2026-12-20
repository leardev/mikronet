//! Prometheus metrics: a snapshot of devices, interfaces, latency, clients and incidents in the text
//! exposition format (version 0.0.4). Built from the latest values the pollers already stored, with a
//! few small queries, and cached briefly so frequent scrapes stay cheap. Labels name devices,
//! interfaces, sensors and monitored hosts only: never clients, client addresses or secrets.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::time::Duration;

use axum::body::Bytes;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::ids::models::{CRITICAL, INFO, WARNING, severity_name};
use crate::polling::health::SensorKind;
use crate::polling::insights::Port;
use crate::state::AppCtx;

pub const CONTENT_TYPE: &str = "text/plain; version=0.0.4; charset=utf-8";
const CACHE_KEY: &str = "metrics.exposition";
/// Long enough to absorb several scrapers, short enough to stay below any sensible scrape interval.
const CACHE_TTL: Duration = Duration::from_secs(10);
/// The window for latency quantiles and loss.
const LATENCY_WINDOW_MINUTES: i32 = 15;

#[derive(Clone, Copy)]
enum Kind {
    Gauge,
    Counter,
}

/// One metric family: its samples are rendered under a single HELP/TYPE header.
struct Family {
    name: &'static str,
    help: &'static str,
    kind: Kind,
    samples: Vec<(Vec<(&'static str, String)>, f64)>,
}

impl Family {
    fn new(name: &'static str, kind: Kind, help: &'static str) -> Self {
        Family { name, help, kind, samples: vec![] }
    }

    fn add(&mut self, labels: Vec<(&'static str, String)>, value: f64) {
        self.samples.push((labels, value));
    }

    /// Adds the sample only when there is a value.
    fn add_opt(&mut self, labels: Vec<(&'static str, String)>, value: Option<f64>) {
        if let Some(v) = value {
            self.add(labels, v);
        }
    }
}

/// Label values escape backslash, double quote and line feed (exposition format 0.0.4).
fn escape_label(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for c in v.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out
}

fn format_value(v: f64) -> String {
    if v.is_nan() {
        "NaN".into()
    } else if v.is_infinite() {
        if v > 0.0 { "+Inf".into() } else { "-Inf".into() }
    } else {
        v.to_string()
    }
}

/// Renders the families in order; families without samples are left out.
fn render(families: &[Family]) -> String {
    let mut out = String::new();
    for f in families.iter().filter(|f| !f.samples.is_empty()) {
        let kind = match f.kind {
            Kind::Gauge => "gauge",
            Kind::Counter => "counter",
        };
        let _ = writeln!(out, "# HELP {} {}", f.name, f.help);
        let _ = writeln!(out, "# TYPE {} {kind}", f.name);
        for (labels, value) in &f.samples {
            out.push_str(f.name);
            if !labels.is_empty() {
                out.push('{');
                for (i, (k, v)) in labels.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    let _ = write!(out, "{k}=\"{}\"", escape_label(v));
                }
                out.push('}');
            }
            let _ = writeln!(out, " {}", format_value(*value));
        }
    }
    out
}

/// The exposition text, from the cache when it is fresh (`Bytes`: each scrape shares it without a copy).
pub async fn exposition(ctx: &AppCtx) -> anyhow::Result<Bytes> {
    if let Some(text) = ctx.ext.cache.get::<Bytes>(CACHE_KEY) {
        return Ok(text);
    }
    let text = Bytes::from(render(&collect(ctx).await?));
    ctx.ext.cache.set(CACHE_KEY, text.clone(), CACHE_TTL);
    Ok(text)
}

type DeviceRow = (Uuid, String, String, String, Option<f64>, Option<i64>, Option<i64>, Option<i64>, Option<DateTime<Utc>>, Option<String>);
type LatencyRow = (String, String, Option<f64>, Option<f64>, Option<f64>, i64, i64);

/// `device` (the name people know) plus `device_id`, so two devices with the same name stay apart.
fn device_labels(names: &HashMap<Uuid, String>, id: Uuid) -> Vec<(&'static str, String)> {
    vec![("device", names.get(&id).cloned().unwrap_or_default()), ("device_id", id.to_string())]
}

/// The sensor metric family (index into the families in `collect`) and the value in its base unit, for
/// sensors with a number; RouterOS 6 reports current in mA.
fn sensor_sample(name: &str, unit: &str, value: f64) -> Option<(usize, f64)> {
    match SensorKind::of(name, unit) {
        SensorKind::Temperature => Some((0, value)),
        SensorKind::Voltage => Some((1, value)),
        SensorKind::Current if unit == "mA" => Some((2, value / 1000.0)),
        SensorKind::Current => Some((2, value)),
        SensorKind::Power => Some((3, value)),
        SensorKind::Fan => Some((4, value)),
        SensorKind::FanState | SensorKind::PowerSupply | SensorKind::Other => None,
    }
}

async fn collect(ctx: &AppCtx) -> anyhow::Result<Vec<Family>> {
    let db = &ctx.db;
    let mut out = vec![];

    let mut build = Family::new("mikronet_build_info", Kind::Gauge, "MikroNet build; the value is always 1.");
    build.add(vec![("version", crate::version::APP_VERSION.to_string())], 1.0);
    out.push(build);

    // Devices
    let devices: Vec<DeviceRow> = sqlx::query_as(
        r#"SELECT "Id","Name","DeviceType","Status","CpuUsage","MemoryUsed","MemoryTotal","UptimeSeconds","LastSeenAt","LastError"
           FROM "Devices" ORDER BY "Name","Id""#,
    )
    .fetch_all(db)
    .await?;
    let names: HashMap<Uuid, String> = devices.iter().map(|d| (d.0, d.1.clone())).collect();
    let mut info = Family::new("mikronet_device_info", Kind::Gauge, "Managed device; the value is always 1.");
    let mut up = Family::new("mikronet_device_up", Kind::Gauge, "1 when the device answered its last poll, else 0.");
    let mut poll_error = Family::new("mikronet_device_poll_error", Kind::Gauge, "1 when the last poll of the device failed, else 0.");
    let mut cpu = Family::new("mikronet_device_cpu_usage_ratio", Kind::Gauge, "CPU usage of the device (0 to 1).");
    let mut mem_used = Family::new("mikronet_device_memory_used_bytes", Kind::Gauge, "Memory in use on the device.");
    let mut mem_total = Family::new("mikronet_device_memory_total_bytes", Kind::Gauge, "Total memory of the device.");
    let mut uptime = Family::new("mikronet_device_uptime_seconds", Kind::Gauge, "Time since the device last started.");
    let mut last_seen = Family::new("mikronet_device_last_seen_timestamp_seconds", Kind::Gauge, "When the device last answered a poll (Unix time).");
    for (id, _, device_type, status, cpu_usage, used, total, up_secs, seen, last_error) in &devices {
        let l = || device_labels(&names, *id);
        let mut il = l();
        il.push(("type", device_type.clone()));
        info.add(il, 1.0);
        up.add(l(), if status == "Online" { 1.0 } else { 0.0 });
        poll_error.add(l(), if last_error.is_some() { 1.0 } else { 0.0 });
        cpu.add_opt(l(), cpu_usage.map(|c| c / 100.0));
        mem_used.add_opt(l(), used.map(|v| v as f64));
        mem_total.add_opt(l(), total.map(|v| v as f64));
        uptime.add_opt(l(), up_secs.map(|v| v as f64));
        last_seen.add_opt(l(), seen.map(|t| t.timestamp() as f64));
    }
    out.extend([info, up, poll_error, cpu, mem_used, mem_total, uptime, last_seen]);

    // Hardware sensors
    let mut sensors = [
        Family::new("mikronet_device_temperature_celsius", Kind::Gauge, "Temperature sensor reading."),
        Family::new("mikronet_device_voltage_volts", Kind::Gauge, "Voltage sensor reading."),
        Family::new("mikronet_device_current_amperes", Kind::Gauge, "Current sensor reading."),
        Family::new("mikronet_device_power_watts", Kind::Gauge, "Power sensor reading."),
        Family::new("mikronet_device_fan_speed_rpm", Kind::Gauge, "Fan speed."),
    ];
    let rows: Vec<(Uuid, String, f64, String)> = sqlx::query_as(
        r#"SELECT "DeviceId","Name","Value","Unit" FROM "DeviceHealthSensors" WHERE "Value" IS NOT NULL ORDER BY "DeviceId","Name""#,
    )
    .fetch_all(db)
    .await?;
    for (id, name, value, unit) in rows {
        if let Some((i, v)) = sensor_sample(&name, &unit, value) {
            let mut l = device_labels(&names, id);
            l.push(("sensor", name));
            sensors[i].add(l, v);
        }
    }
    out.extend(sensors);

    // Interfaces: the latest port reading each device stored
    let mut iface_up = Family::new("mikronet_interface_up", Kind::Gauge, "1 when the interface has a link (running), else 0.");
    let mut counters = [
        Family::new("mikronet_interface_receive_bytes_total", Kind::Counter, "Bytes received on the interface (device counter; resets when the device restarts)."),
        Family::new("mikronet_interface_transmit_bytes_total", Kind::Counter, "Bytes sent on the interface (device counter)."),
        Family::new("mikronet_interface_receive_errors_total", Kind::Counter, "Receive errors on the interface."),
        Family::new("mikronet_interface_transmit_errors_total", Kind::Counter, "Transmit errors on the interface."),
        Family::new("mikronet_interface_fcs_errors_total", Kind::Counter, "CRC/FCS errors on the interface."),
        Family::new("mikronet_interface_receive_drops_total", Kind::Counter, "Received packets dropped on the interface."),
        Family::new("mikronet_interface_transmit_drops_total", Kind::Counter, "Packets to send dropped on the interface."),
        Family::new("mikronet_interface_link_downs_total", Kind::Counter, "Times the interface link went down."),
    ];
    let mut sfp_rx = Family::new("mikronet_interface_sfp_rx_power_dbm", Kind::Gauge, "Receive power of the SFP module.");
    let mut sfp_tx = Family::new("mikronet_interface_sfp_tx_power_dbm", Kind::Gauge, "Transmit power of the SFP module.");
    let rows: Vec<(Uuid, serde_json::Value)> = sqlx::query_as(
        r#"SELECT "DeviceId","Data"->'ports' FROM "DeviceInsightAreas"
           WHERE "Area" = 'ports' AND jsonb_typeof("Data"->'ports') = 'array' ORDER BY "DeviceId""#,
    )
    .fetch_all(db)
    .await?;
    for (id, data) in rows {
        let ports = match serde_json::from_value::<Vec<Port>>(data) {
            Ok(ports) => ports,
            Err(e) => {
                tracing::warn!(device_id = %id, "Metrics: skipping the stored ports of a device that can't be read: {e}");
                continue;
            }
        };
        for p in ports {
            let l = || {
                let mut l = device_labels(&names, id);
                l.push(("interface", p.name.clone()));
                l
            };
            let mut ul = l();
            ul.push(("type", p.kind.clone()));
            iface_up.add(ul, if p.running { 1.0 } else { 0.0 });
            let values = [p.rx_bytes, p.tx_bytes, p.rx_errors, p.tx_errors, p.fcs_errors, p.rx_drops, p.tx_drops, p.link_downs];
            for (family, v) in counters.iter_mut().zip(values) {
                family.add_opt(l(), v.map(|v| v as f64));
            }
            if let Some(sfp) = &p.sfp {
                sfp_rx.add_opt(l(), sfp.rx_power_dbm);
                sfp_tx.add_opt(l(), sfp.tx_power_dbm);
            }
        }
    }
    out.push(iface_up);
    out.extend(counters);
    out.extend([sfp_rx, sfp_tx]);

    // WAN
    let mut wan = Family::new("mikronet_wan_uptime_seconds", Kind::Gauge, "Time the WAN connection has been up.");
    let rows: Vec<(Uuid, Option<String>, Option<i64>)> =
        sqlx::query_as(r#"SELECT "DeviceId","Interface","UptimeSeconds" FROM "WanInfos" ORDER BY "DeviceId""#).fetch_all(db).await?;
    for (id, iface, secs) in rows {
        let mut l = device_labels(&names, id);
        l.push(("interface", iface.unwrap_or_default()));
        wan.add_opt(l, secs.map(|s| s as f64));
    }
    out.push(wan);

    // Latency, over the last minutes
    let rows: Vec<LatencyRow> = sqlx::query_as(
        r#"SELECT h."Label", h."Host",
                  (SELECT CASE WHEN l."IsTimeout" THEN NULL ELSE l."LatencyMs" END FROM "LatencyMeasurements" l
                   WHERE l."MonitoredHostId" = h."Id" AND l."Timestamp" > now() - make_interval(mins => $1)
                   ORDER BY l."Timestamp" DESC LIMIT 1),
                  percentile_cont(0.5) WITHIN GROUP (ORDER BY m."LatencyMs") FILTER (WHERE NOT m."IsTimeout"),
                  percentile_cont(0.95) WITHIN GROUP (ORDER BY m."LatencyMs") FILTER (WHERE NOT m."IsTimeout"),
                  COUNT(m."Timestamp"), COUNT(*) FILTER (WHERE m."IsTimeout")
           FROM "MonitoredHosts" h
           LEFT JOIN "LatencyMeasurements" m ON m."MonitoredHostId" = h."Id" AND m."Timestamp" > now() - make_interval(mins => $1)
           WHERE h."Enabled"
           GROUP BY h."Id", h."Label", h."Host", h."SortOrder"
           ORDER BY h."SortOrder", h."Host""#,
    )
    .bind(LATENCY_WINDOW_MINUTES)
    .fetch_all(db)
    .await?;
    let monitored = !rows.is_empty();
    let mut last = Family::new("mikronet_latency_last_seconds", Kind::Gauge, "Round-trip time of the last answered ping (absent after a timeout).");
    let mut median = Family::new("mikronet_latency_median_seconds", Kind::Gauge, "Median round-trip time over the last 15 minutes.");
    let mut p95 = Family::new("mikronet_latency_p95_seconds", Kind::Gauge, "95th percentile round-trip time over the last 15 minutes.");
    let mut loss = Family::new("mikronet_latency_loss_ratio", Kind::Gauge, "Share of pings without an answer over the last 15 minutes (0 to 1).");
    for (label, host, last_ms, median_ms, p95_ms, count, lost) in rows {
        let l = || vec![("name", label.clone()), ("target", host.clone())];
        last.add_opt(l(), last_ms.map(|v| v / 1000.0));
        median.add_opt(l(), median_ms.map(|v| v / 1000.0));
        p95.add_opt(l(), p95_ms.map(|v| v / 1000.0));
        if count > 0 {
            loss.add(l(), lost as f64 / count as f64);
        }
    }
    out.extend([last, median, p95, loss]);

    // Internet: known from the latency checks only
    if monitored {
        let down: bool = sqlx::query_scalar(r#"SELECT EXISTS (SELECT 1 FROM "Incidents" WHERE "ResolvedAt" IS NULL AND "Type" = $1)"#)
            .bind(crate::services::problems::INTERNET)
            .fetch_one(db)
            .await?;
        let mut internet = Family::new("mikronet_internet_up", Kind::Gauge, "0 while MikroNet reports the internet connection as down, else 1.");
        internet.add(vec![], if down { 0.0 } else { 1.0 });
        out.push(internet);
    }

    // Clients: counts only
    let (connected, known): (i64, i64) =
        sqlx::query_as(r#"SELECT COUNT(*) FILTER (WHERE "IsConnected"), COUNT(*) FROM "Clients""#).fetch_one(db).await?;
    let mut clients = Family::new("mikronet_clients_connected", Kind::Gauge, "Clients connected now.");
    clients.add(vec![], connected as f64);
    let mut clients_known = Family::new("mikronet_clients_known", Kind::Gauge, "Clients MikroNet knows, connected or not.");
    clients_known.add(vec![], known as f64);
    out.extend([clients, clients_known]);

    // UniFi devices
    let rows: Vec<(String, Option<String>, Option<String>, String)> =
        sqlx::query_as(r#"SELECT "Mac","Name","Model","Status" FROM "UnifiDevices" ORDER BY "Mac""#).fetch_all(db).await?;
    let mut unifi = Family::new("mikronet_unifi_device_up", Kind::Gauge, "1 when the UniFi device is online, else 0.");
    for (mac, name, model, status) in rows {
        let l = vec![("name", name.unwrap_or_default()), ("mac", mac), ("model", model.unwrap_or_default())];
        unifi.add(l, if crate::models::map_unifi_state(&status) == "Online" { 1.0 } else { 0.0 });
    }
    out.push(unifi);

    // Open incidents
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        r#"SELECT "Type","Severity",COUNT(*) FROM "Incidents" WHERE "ResolvedAt" IS NULL GROUP BY 1,2 ORDER BY 1,2"#,
    )
    .fetch_all(db)
    .await?;
    let mut incidents = Family::new("mikronet_incidents_open", Kind::Gauge, "Open incidents (problems) by type and severity.");
    for (kind, severity, n) in rows {
        incidents.add(vec![("type", kind), ("severity", severity)], n as f64);
    }
    out.push(incidents);

    let rows: Vec<(i32, i64)> =
        sqlx::query_as(r#"SELECT "Severity",COUNT(*) FROM "IdsIncidents" WHERE "ResolvedAt" IS NULL GROUP BY 1 ORDER BY 1"#).fetch_all(db).await?;
    let mut ids = Family::new("mikronet_ids_incidents_open", Kind::Gauge, "Open intrusion detection incidents by severity.");
    // Every severity, also at 0, so alert rules see the series drop back
    for severity in [INFO, WARNING, CRITICAL].map(severity_name) {
        let n: i64 = rows.iter().filter(|(s, _)| severity_name(*s) == severity).map(|r| r.1).sum();
        ids.add(vec![("severity", severity.to_string())], n as f64);
    }
    out.push(ids);

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_help_type_and_samples() {
        let mut g = Family::new("mikronet_test_up", Kind::Gauge, "Test gauge.");
        g.add(vec![("device", "core".into()), ("device_id", "1".into())], 1.0);
        g.add(vec![("device", "edge".into()), ("device_id", "2".into())], 0.5);
        let mut c = Family::new("mikronet_test_total", Kind::Counter, "Test counter.");
        c.add(vec![], 1234567890123.0);
        let empty = Family::new("mikronet_empty", Kind::Gauge, "Never rendered.");
        assert_eq!(
            render(&[g, empty, c]),
            "# HELP mikronet_test_up Test gauge.\n# TYPE mikronet_test_up gauge\n\
             mikronet_test_up{device=\"core\",device_id=\"1\"} 1\n\
             mikronet_test_up{device=\"edge\",device_id=\"2\"} 0.5\n\
             # HELP mikronet_test_total Test counter.\n# TYPE mikronet_test_total counter\n\
             mikronet_test_total 1234567890123\n"
        );
    }

    #[test]
    fn escapes_label_values_and_special_floats() {
        let mut g = Family::new("m", Kind::Gauge, "h");
        g.add(vec![("name", "a\"b\\c\nd".into())], f64::NAN);
        g.add(vec![("name", "x".into())], f64::INFINITY);
        g.add(vec![("name", "y".into())], f64::NEG_INFINITY);
        let text = render(&[g]);
        assert!(text.contains("m{name=\"a\\\"b\\\\c\\nd\"} NaN\n"), "{text}");
        assert!(text.contains("m{name=\"x\"} +Inf\n"));
        assert!(text.contains("m{name=\"y\"} -Inf\n"));
    }

    #[test]
    fn add_opt_skips_missing_values() {
        let mut g = Family::new("m", Kind::Gauge, "h");
        g.add_opt(vec![], None);
        assert_eq!(render(&[g]), "");
    }

    #[test]
    fn sensors_map_to_families_in_base_units() {
        assert_eq!(sensor_sample("cpu-temperature", "C", 48.0), Some((0, 48.0)));
        assert_eq!(sensor_sample("psu1-voltage", "V", 24.1), Some((1, 24.1)));
        assert_eq!(sensor_sample("psu1-current", "A", 1.5), Some((2, 1.5)));
        // RouterOS 6 reports current in mA
        assert_eq!(sensor_sample("current", "mA", 250.0), Some((2, 0.25)));
        assert_eq!(sensor_sample("power-consumption", "W", 12.0), Some((3, 12.0)));
        assert_eq!(sensor_sample("fan1-speed", "RPM", 3200.0), Some((4, 3200.0)));
        assert_eq!(sensor_sample("psu1-state", "", 1.0), None);
        assert_eq!(sensor_sample("board-id", "%", 3.0), None);
    }
}
