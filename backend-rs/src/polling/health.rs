//! Hardware sensors from RouterOS `/system/health`.
//!
//! RouterOS 7 returns one row per sensor (`name`, `value`, `type` = unit); RouterOS 6 returns a single
//! row with one key per sensor and no units. Both are turned into [`HealthSensor`]s.

use super::routeros_client::Row;

#[derive(Debug, Clone, PartialEq)]
pub struct HealthSensor {
    /// RouterOS name, e.g. "cpu-temperature", "psu1-state", "fan1-speed".
    pub name: String,
    /// Numeric reading; `None` for state sensors.
    pub value: Option<f64>,
    /// State sensors ("ok", "fail") and anything else that is not a number.
    pub text: Option<String>,
    /// "C", "V", "A", "W", "RPM", "%" or "" (states).
    pub unit: String,
}

/// What a sensor measures, which decides its thresholds and how the UI groups it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SensorKind {
    Temperature,
    Voltage,
    Current,
    Power,
    Fan,
    /// "fan-state" / "fanN-state": ok or fail.
    FanState,
    PowerSupply,
    Other,
}

impl SensorKind {
    pub fn of(name: &str, unit: &str) -> SensorKind {
        let n = name.to_ascii_lowercase();
        if n.contains("temperature") || unit == "C" {
            SensorKind::Temperature
        } else if n.starts_with("psu") && n.ends_with("-state") {
            SensorKind::PowerSupply
        } else if n.starts_with("fan") && n.ends_with("-state") {
            SensorKind::FanState
        } else if n.starts_with("fan") && (n.ends_with("-speed") || unit == "RPM") {
            SensorKind::Fan
        } else if n.contains("voltage") || unit == "V" {
            SensorKind::Voltage
        } else if n.contains("current") || unit == "A" {
            SensorKind::Current
        } else if n.contains("power") || n.contains("consumption") || unit == "W" {
            SensorKind::Power
        } else {
            SensorKind::Other
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            SensorKind::Temperature => "Temperature",
            SensorKind::Voltage => "Voltage",
            SensorKind::Current => "Current",
            SensorKind::Power => "Power",
            SensorKind::Fan => "Fan",
            SensorKind::FanState => "FanState",
            SensorKind::PowerSupply => "PowerSupply",
            SensorKind::Other => "Other",
        }
    }
}

/// Keys of a RouterOS 6 health row that are settings, not sensors.
const V6_NON_SENSOR_KEYS: &[&str] = &[".id", "state-after-reboot", "fan-mode", "use-fan", "active-fan", "fan-switch", "fan-on-threshold", "fan-full-speed-temperature", "fan-min-speed-percent", "fan-control", "temperature-unit"];

pub fn parse_health(rows: &[Row]) -> Vec<HealthSensor> {
    let mut out = vec![];
    for r in rows {
        if let Some(name) = r.get("name").map(|n| n.trim()).filter(|n| !n.is_empty()) {
            // RouterOS 7: one sensor per row
            let raw = r.get("value").map(|v| v.trim()).unwrap_or("");
            let unit = r.get("type").map(|t| t.trim()).unwrap_or("").to_string();
            out.push(sensor(name, raw, unit));
        } else {
            // RouterOS 6: one key per sensor
            let mut keys: Vec<&String> = r.keys().filter(|k| !V6_NON_SENSOR_KEYS.contains(&k.as_str())).collect();
            keys.sort();
            for k in keys {
                let raw = r[k].trim();
                if raw.is_empty() {
                    continue;
                }
                out.push(sensor(k, raw, v6_unit(k).to_string()));
            }
        }
    }
    out
}

fn sensor(name: &str, raw: &str, unit: String) -> HealthSensor {
    match raw.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').trim().parse::<f64>() {
        Ok(v) if v.is_finite() && !raw.is_empty() => HealthSensor { name: name.to_string(), value: Some(v), text: None, unit },
        _ => HealthSensor { name: name.to_string(), value: None, text: Some(raw.to_ascii_lowercase()), unit },
    }
}

fn v6_unit(key: &str) -> &'static str {
    match SensorKind::of(key, "") {
        SensorKind::Temperature => "C",
        SensorKind::Voltage => "V",
        // RouterOS 6 reports current in mA
        SensorKind::Current => "mA",
        SensorKind::Power => "W",
        SensorKind::Fan => "RPM",
        SensorKind::PowerSupply | SensorKind::FanState | SensorKind::Other => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pairs: &[(&str, &str)]) -> Row {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn routeros7_rows_become_one_sensor_each() {
        let rows = vec![
            row(&[(".id", "*1"), ("name", "cpu-temperature"), ("value", "47"), ("type", "C")]),
            row(&[("name", "voltage"), ("value", "24.1"), ("type", "V")]),
            row(&[("name", "psu1-state"), ("value", "ok"), ("type", "")]),
            row(&[("name", "psu2-state"), ("value", "fail"), ("type", "")]),
            row(&[("name", "fan1-speed"), ("value", "3240"), ("type", "RPM")]),
        ];
        let s = parse_health(&rows);
        assert_eq!(s.len(), 5);
        assert_eq!(s[0], HealthSensor { name: "cpu-temperature".into(), value: Some(47.0), text: None, unit: "C".into() });
        assert_eq!(s[1].value, Some(24.1));
        assert_eq!(s[2], HealthSensor { name: "psu1-state".into(), value: None, text: Some("ok".into()), unit: "".into() });
        assert_eq!(s[3].text.as_deref(), Some("fail"));
        assert_eq!(s[4].value, Some(3240.0));
    }

    #[test]
    fn routeros6_single_row_is_split_by_key_with_inferred_units() {
        let rows = vec![row(&[("voltage", "24.3"), ("temperature", "38"), ("cpu-temperature", "52"), ("fan-mode", "auto"), ("psu1-state", "ok"), ("current", "166")])];
        let s = parse_health(&rows);
        let by = |n: &str| s.iter().find(|x| x.name == n).cloned().unwrap();
        assert_eq!(s.len(), 5, "fan-mode is a setting, not a sensor");
        assert_eq!(by("temperature").unit, "C");
        assert_eq!(by("voltage").unit, "V");
        assert_eq!(by("current").unit, "mA");
        assert_eq!(by("psu1-state").text.as_deref(), Some("ok"));
    }

    #[test]
    fn no_rows_means_no_sensors() {
        assert!(parse_health(&[]).is_empty());
    }

    #[test]
    fn sensor_kinds() {
        assert_eq!(SensorKind::of("cpu-temperature", "C"), SensorKind::Temperature);
        assert_eq!(SensorKind::of("sfp-temperature", ""), SensorKind::Temperature);
        assert_eq!(SensorKind::of("psu2-state", ""), SensorKind::PowerSupply);
        assert_eq!(SensorKind::of("psu1-voltage", "V"), SensorKind::Voltage);
        assert_eq!(SensorKind::of("fan3-speed", "RPM"), SensorKind::Fan);
        assert_eq!(SensorKind::of("fan1-state", ""), SensorKind::FanState);
        assert_eq!(SensorKind::of("power-consumption", "W"), SensorKind::Power);
        assert_eq!(SensorKind::of("poe-out-consumption", "W"), SensorKind::Power);
        assert_eq!(SensorKind::of("board-name", ""), SensorKind::Other);
    }
}
