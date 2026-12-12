use plist::{Dictionary, Value};

pub struct Battery {
    /// Carga actual, 0–100.
    pub charge: u32,
    pub charging: bool,
    pub plugged: bool,
    pub cycles: u32,
    /// Ciclos para los que Apple diseñó la batería (1000 en los Mac recientes).
    pub cycle_limit: Option<u32>,
    /// Capacidad máxima frente a cuando era nueva, 0–100, como en Ajustes.
    pub max_capacity: Option<u32>,
    /// "Normal", "Necesita servicio"… ya traducido.
    pub health: String,
    pub healthy: bool,
}

/// `None` si el Mac no tiene batería o macOS no da sus datos.
pub fn scan() -> Option<Battery> {
    let sp = std::process::Command::new("system_profiler").args(["SPPowerDataType", "-xml"]).output().ok()?;
    let io = std::process::Command::new("ioreg").args(["-rn", "AppleSmartBattery", "-a"]).output().ok();
    parse(&sp.stdout, io.as_ref().map_or(&[][..], |o| &o.stdout))
}

fn parse(system_profiler: &[u8], ioreg: &[u8]) -> Option<Battery> {
    let sp = Value::from_reader_xml(system_profiler).ok()?;
    let items = sp.as_array()?.first()?.as_dictionary()?.get("_items")?.as_array()?;
    let section = |name: &str| {
        items.iter().filter_map(Value::as_dictionary).find(|d| d.get("_name").and_then(Value::as_string) == Some(name))
    };
    let info = section("spbattery_information")?;
    let charge = info.get("sppower_battery_charge_info")?.as_dictionary()?;
    let health = info.get("sppower_battery_health_info")?.as_dictionary()?;
    let charger = section("sppower_ac_charger_information");

    let raw = health.get("sppower_battery_health").and_then(Value::as_string).unwrap_or("");
    let (name, healthy) = health_name(raw);
    let cycle_limit = Value::from_reader_xml(ioreg)
        .ok()
        .and_then(|v| v.as_array()?.first()?.as_dictionary()?.get("DesignCycleCount9C")?.as_unsigned_integer())
        .map(|n| n as u32);
    Some(Battery {
        charge: int(charge, "sppower_battery_state_of_charge")?,
        charging: yes(charge, "sppower_battery_is_charging"),
        plugged: charger.is_some_and(|c| yes(c, "sppower_battery_charger_connected")),
        cycles: int(health, "sppower_battery_cycle_count").unwrap_or(0),
        cycle_limit,
        max_capacity: health
            .get("sppower_battery_health_maximum_capacity")
            .and_then(Value::as_string)
            .and_then(|s| s.trim_end_matches('%').parse().ok()),
        health: name,
        healthy,
    })
}

fn int(d: &Dictionary, key: &str) -> Option<u32> {
    d.get(key)?.as_unsigned_integer().map(|n| n as u32)
}

fn yes(d: &Dictionary, key: &str) -> bool {
    d.get(key).and_then(Value::as_string) == Some("TRUE")
}

/// Los valores que da system_profiler según el modelo y la versión de macOS.
fn health_name(raw: &str) -> (String, bool) {
    match raw {
        "Good" | "Normal" => ("Normal".into(), true),
        "Fair" => ("Aceptable".into(), false),
        "Poor" => ("Mala".into(), false),
        "Service Recommended" | "Service Battery" | "Check Battery" | "Replace Soon" | "Replace Now" => {
            ("Necesita servicio".into(), false)
        }
        "" => ("Desconocida".into(), true),
        other => (other.into(), false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SP: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><array><dict><key>_items</key><array>
<dict><key>_name</key><string>spbattery_information</string>
  <key>sppower_battery_charge_info</key><dict>
    <key>sppower_battery_is_charging</key><string>FALSE</string>
    <key>sppower_battery_state_of_charge</key><integer>67</integer></dict>
  <key>sppower_battery_health_info</key><dict>
    <key>sppower_battery_cycle_count</key><integer>412</integer>
    <key>sppower_battery_health</key><string>Service Recommended</string>
    <key>sppower_battery_health_maximum_capacity</key><string>78%</string></dict></dict>
<dict><key>_name</key><string>sppower_ac_charger_information</string>
  <key>sppower_battery_charger_connected</key><string>TRUE</string></dict>
</array></dict></array></plist>"#;

    const IOREG: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><array><dict><key>DesignCycleCount9C</key><integer>1000</integer></dict></array></plist>"#;

    #[test]
    fn reads_health_cycles_and_charge() {
        let b = parse(SP.as_bytes(), IOREG.as_bytes()).unwrap();
        assert_eq!((b.charge, b.charging, b.plugged), (67, false, true));
        assert_eq!((b.cycles, b.cycle_limit, b.max_capacity), (412, Some(1000), Some(78)));
        assert_eq!((b.health.as_str(), b.healthy), ("Necesita servicio", false));
        // Sin ioreg sigue funcionando; sin batería no hay datos.
        assert_eq!(parse(SP.as_bytes(), b"").unwrap().cycle_limit, None);
        let desktop = SP.replace("spbattery_information", "otra_cosa");
        assert!(parse(desktop.as_bytes(), b"").is_none());
    }
}
