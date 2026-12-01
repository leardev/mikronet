//! Hardware health: the current sensor table, sensor history, and hardware findings for the
//! insights engine.

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use uuid::Uuid;

use crate::models::Ts;
use crate::polling::health::{HealthSensor, SensorKind};
use crate::services::insights::{AREA_HARDWARE, Finding, Level, Pair, Thresholds, temp_level};
use crate::state::AppCtx;

/// The threshold pair of a temperature sensor: CPU, SFP or board (everything else).
pub fn temp_pair<'a>(name: &str, t: &'a Thresholds) -> &'a Pair {
    let n = name.to_ascii_lowercase();
    if n.starts_with("cpu") {
        &t.cpu_temp
    } else if n.contains("sfp") {
        &t.sfp_temp
    } else {
        &t.board_temp
    }
}

/// The level of a sensor reading; `None` for informational sensors (voltage, rpm, power).
pub fn sensor_level(s: &HealthSensor, prev: Level, t: &Thresholds) -> Option<Level> {
    match SensorKind::of(&s.name, &s.unit) {
        SensorKind::Temperature => s.value.map(|v| temp_level(v, *temp_pair(&s.name, t), prev)),
        SensorKind::PowerSupply => s.text.as_deref().map(|v| if v == "ok" { Level::Normal } else { Level::Critical }),
        SensorKind::FanState => s.text.as_deref().map(|v| if v == "ok" { Level::Normal } else { Level::Warning }),
        _ => None,
    }
}

/// Hardware findings for the evaluated sensors (temperatures, PSU and fan states).
pub fn findings(sensors: &[HealthSensor], prev: &HashMap<String, Level>, t: &Thresholds) -> Vec<Finding> {
    sensors
        .iter()
        .filter_map(|s| {
            let level = sensor_level(s, prev.get(&s.name).copied().unwrap_or(Level::Normal), t)?;
            let label = sensor_label(&s.name);
            let kind = SensorKind::of(&s.name, &s.unit);
            let (title, message) = match kind {
                SensorKind::PowerSupply | SensorKind::FanState => {
                    let bad = format!("{label} failed");
                    let good = format!("{label} OK again");
                    (bad.clone(), if level.is_issue() { bad } else { good })
                }
                _ => {
                    let reading = format_reading(s);
                    let bad = format!("{label} {reading}");
                    (bad.clone(), if level.is_issue() { bad } else { format!("{label} back to normal ({reading})") })
                }
            };
            Some(
                Finding::new(AREA_HARDWARE, s.name.clone(), label, level)
                    .text(title, message)
                    .value(s.value, &s.unit)
                    // A failed power supply is reported at once
                    .immediate(kind == SensorKind::PowerSupply && level == Level::Critical)
                    .alert("HardwareHealth", true),
            )
        })
        .collect()
}

/// "cpu-temperature" → "CPU temperature", "psu1-state" → "PSU 1", "fan2-speed" → "Fan 2".
pub fn sensor_label(name: &str) -> String {
    let n = name.to_ascii_lowercase();
    if let Some(rest) = n.strip_prefix("psu").and_then(|r| r.strip_suffix("-state")) {
        return format!("PSU {rest}").trim_end().to_string();
    }
    if let Some(rest) = n.strip_prefix("fan").and_then(|r| r.strip_suffix("-speed").or_else(|| r.strip_suffix("-state"))) {
        return format!("Fan {rest}").trim_end().to_string();
    }
    let words: Vec<String> = n
        .split('-')
        .filter(|w| !w.is_empty())
        .map(|w| {
            // "temperature1" → "temperature 1"
            let split = w.find(|c: char| c.is_ascii_digit()).filter(|i| *i > 0);
            let (word, num) = match split {
                Some(i) => (&w[..i], format!(" {}", &w[i..])),
                None => (w, String::new()),
            };
            let word = match word {
                "cpu" | "sfp" | "psu" | "phy" => word.to_ascii_uppercase(),
                "poe" => "PoE".to_string(),
                _ => word.to_string(),
            };
            format!("{word}{num}")
        })
        .collect();
    let mut s = words.join(" ");
    if let Some(first) = s.get(0..1)
        && first.chars().all(|c| c.is_ascii_lowercase())
    {
        s.replace_range(0..1, &first.to_ascii_uppercase());
    }
    s
}

fn format_reading(s: &HealthSensor) -> String {
    match (s.value, s.text.as_deref()) {
        (Some(v), _) if s.unit == "C" => format!("{v:.0} °C"),
        (Some(v), _) => format!("{v} {}", s.unit).trim_end().to_string(),
        (None, Some(t)) => t.to_string(),
        _ => "—".into(),
    }
}

/// Tile group on the Health tab.
pub fn sensor_group(s: &HealthSensor) -> &'static str {
    match SensorKind::of(&s.name, &s.unit) {
        SensorKind::Temperature => "temperature",
        SensorKind::Voltage | SensorKind::Current | SensorKind::Power | SensorKind::PowerSupply => "power",
        SensorKind::Fan | SensorKind::FanState => "fans",
        SensorKind::Other => "other",
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SensorView {
    pub key: String,
    pub label: String,
    pub group: &'static str,
    pub kind: &'static str,
    pub unit: String,
    pub value: Option<f64>,
    pub text: Option<String>,
    /// "normal" | "warning" | "critical" | "info" | "ignored"
    pub state: &'static str,
    pub thresholds: Option<Pair>,
    pub ignored: bool,
}

/// Sensors as the Health tab shows them, with the engine's (debounced) state.
pub fn sensor_views(sensors: &[HealthSensor], states: &HashMap<String, Level>, ignored: &HashSet<String>, t: &Thresholds) -> Vec<SensorView> {
    sensors
        .iter()
        .map(|s| {
            let kind = SensorKind::of(&s.name, &s.unit);
            let evaluated = sensor_level(s, Level::Normal, t).is_some();
            let is_ignored = ignored.contains(&s.name);
            let state = if is_ignored {
                "ignored"
            } else if !evaluated {
                "info"
            } else {
                states.get(&s.name).copied().unwrap_or(Level::Normal).as_str()
            };
            SensorView {
                key: s.name.clone(),
                label: sensor_label(&s.name),
                group: sensor_group(s),
                kind: kind.as_str(),
                unit: s.unit.clone(),
                value: s.value,
                text: s.text.clone(),
                state,
                thresholds: (kind == SensorKind::Temperature).then(|| *temp_pair(&s.name, t)),
                ignored: is_ignored,
            }
        })
        .collect()
}

/// Replaces a device's current sensors and appends numeric readings to the history.
pub async fn save_sensors(ctx: &AppCtx, device: Uuid, sensors: &[HealthSensor], now: Ts) -> anyhow::Result<()> {
    let mut tx = ctx.db.begin().await?;
    sqlx::query(r#"DELETE FROM "DeviceHealthSensors" WHERE "DeviceId" = $1 AND NOT ("Name" = ANY($2))"#)
        .bind(device)
        .bind(sensors.iter().map(|s| s.name.clone()).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
    for s in sensors {
        sqlx::query(
            r#"INSERT INTO "DeviceHealthSensors" ("DeviceId","Name","Value","TextValue","Unit","UpdatedAt") VALUES ($1,$2,$3,$4,$5,$6)
               ON CONFLICT ("DeviceId","Name") DO UPDATE SET "Value"=EXCLUDED."Value","TextValue"=EXCLUDED."TextValue",
               "Unit"=EXCLUDED."Unit","UpdatedAt"=EXCLUDED."UpdatedAt""#,
        )
        .bind(device)
        .bind(truncate(&s.name, 64))
        .bind(s.value)
        .bind(s.text.as_deref().map(|t| truncate(t, 64)))
        .bind(truncate(&s.unit, 16))
        .bind(now)
        .execute(&mut *tx)
        .await?;
        if let Some(v) = s.value {
            sqlx::query(r#"INSERT INTO "DeviceHealthReadings" ("DeviceId","Name","Timestamp","Value") VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING"#)
                .bind(device)
                .bind(truncate(&s.name, 64))
                .bind(now)
                .bind(v)
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

pub async fn load_sensors(db: &sqlx::PgPool, device: Uuid) -> anyhow::Result<Vec<HealthSensor>> {
    let rows: Vec<(String, Option<f64>, Option<String>, String)> =
        sqlx::query_as(r#"SELECT "Name","Value","TextValue","Unit" FROM "DeviceHealthSensors" WHERE "DeviceId" = $1 ORDER BY "Name""#)
            .bind(device)
            .fetch_all(db)
            .await?;
    Ok(rows.into_iter().map(|(name, value, text, unit)| HealthSensor { name, value, text, unit }).collect())
}

fn truncate(s: &str, max: usize) -> String {
    crate::polling::service::truncate(s, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn num(name: &str, v: f64, unit: &str) -> HealthSensor {
        HealthSensor { name: name.into(), value: Some(v), text: None, unit: unit.into() }
    }
    fn state(name: &str, t: &str) -> HealthSensor {
        HealthSensor { name: name.into(), value: None, text: Some(t.into()), unit: String::new() }
    }

    #[test]
    fn per_kind_temperature_thresholds() {
        let t = Thresholds::default();
        let lvl = |s: HealthSensor| sensor_level(&s, Level::Normal, &t);
        assert_eq!(lvl(num("cpu-temperature", 69.0, "C")), Some(Level::Normal));
        assert_eq!(lvl(num("cpu-temperature", 74.0, "C")), Some(Level::Warning));
        assert_eq!(lvl(num("board-temperature1", 66.0, "C")), Some(Level::Warning), "board warns at 65");
        assert_eq!(lvl(num("sfp-temperature", 80.0, "C")), Some(Level::Critical));
        assert_eq!(lvl(num("temperature", 81.0, "C")), Some(Level::Critical));
        assert_eq!(lvl(state("psu2-state", "fail")), Some(Level::Critical));
        assert_eq!(lvl(state("fan1-state", "fail")), Some(Level::Warning));
        assert_eq!(lvl(num("voltage", 11.0, "V")), None);
        assert_eq!(lvl(num("fan1-speed", 0.0, "RPM")), None);
    }

    #[test]
    fn findings_titles_and_immediacy() {
        let t = Thresholds::default();
        let f = findings(&[num("cpu-temperature", 74.0, "C"), state("psu2-state", "fail"), num("voltage", 24.0, "V")], &HashMap::new(), &t);
        assert_eq!(f.len(), 2, "voltage is informational");
        assert_eq!(f[0].title, "CPU temperature 74 °C");
        assert!(!f[0].immediate);
        assert_eq!(f[1].title, "PSU 2 failed");
        assert!(f[1].immediate);
        let ok = findings(&[num("cpu-temperature", 60.0, "C")], &[("cpu-temperature".to_string(), Level::Warning)].into(), &t);
        assert_eq!(ok[0].message, "CPU temperature back to normal (60 °C)");
    }

    #[test]
    fn views_mark_ignored_and_info_sensors() {
        let t = Thresholds::default();
        let sensors = vec![state("psu2-state", "fail"), num("voltage", 24.0, "V"), num("cpu-temperature", 50.0, "C")];
        let v = sensor_views(&sensors, &HashMap::new(), &["psu2-state".to_string()].into(), &t);
        assert_eq!(v[0].state, "ignored");
        assert_eq!(v[0].group, "power");
        assert_eq!(v[1].state, "info");
        assert_eq!(v[2].thresholds, Some(Pair { warn: 70.0, crit: 85.0 }));
    }

    #[test]
    fn labels() {
        assert_eq!(sensor_label("cpu-temperature"), "CPU temperature");
        assert_eq!(sensor_label("sfp-temperature"), "SFP temperature");
        assert_eq!(sensor_label("psu1-state"), "PSU 1");
        assert_eq!(sensor_label("fan2-speed"), "Fan 2");
        assert_eq!(sensor_label("fan1-state"), "Fan 1");
        assert_eq!(sensor_label("poe-out-consumption"), "PoE out consumption");
        assert_eq!(sensor_label("voltage"), "Voltage");
        assert_eq!(sensor_label("board-temperature1"), "Board temperature 1");
    }
}
