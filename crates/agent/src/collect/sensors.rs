//! Temperatures, fans, voltages, power and batteries from `/sys/class`.

use lightmon_protocol::state::{Battery, Sensor, SensorKind, Status};

use super::{Batch, Collector, Root, clip};

const MAX_SENSORS: usize = 300;

pub struct SensorCollector(Root);

impl SensorCollector {
    pub fn new(root: Root) -> Self {
        Self(root)
    }
}

impl Collector for SensorCollector {
    fn collect(&mut self, out: &mut Batch) {
        let sensors = read(&self.0);
        if !sensors.is_empty() {
            push(&sensors, out);
            out.state.sensors = Some(sensors);
        }
        let batteries = batteries(&self.0);
        if !batteries.is_empty() {
            for b in &batteries {
                out.push_some("battery_percent", "battery", &b.name, b.percent);
                out.push_some(
                    "battery_health_percent",
                    "battery",
                    &b.name,
                    b.health_percent,
                );
            }
            out.state.batteries = Some(batteries);
        }
    }
}

/// History for what is worth a chart; `sensor_ok` is what alerts look at.
pub fn push(sensors: &[Sensor], out: &mut Batch) {
    for s in sensors {
        let name = match s.kind {
            SensorKind::Celsius => "sensor_celsius",
            SensorKind::Rpm => "fan_rpm",
            SensorKind::Watt => "sensor_watts",
            _ => continue,
        };
        out.push_labeled(name, "sensor", &s.name, s.value);
        let ok = f64::from(s.status < Status::Warn);
        out.push_labeled("sensor_ok", "sensor", &s.name, ok);
    }
}

fn read(root: &Root) -> Vec<Sensor> {
    let mut sensors = Vec::new();
    for hwmon in root.names("sys/class/hwmon") {
        let dir = format!("sys/class/hwmon/{hwmon}");
        let chip = root
            .text(&format!("{dir}/name"))
            .unwrap_or_else(|| hwmon.clone());
        // Two disks have two chips of the same name: tell them apart by device.
        let device = root
            .link_name(&format!("{dir}/device"))
            .filter(|d| *d != chip && chip != "coretemp" && chip != "k10temp");
        let chip = device.map_or(chip.clone(), |d| format!("{chip} {d}"));
        for file in root.names(&dir) {
            let Some(id) = file.strip_suffix("_input") else {
                continue;
            };
            // hwmon units: millidegree, rpm, millivolt, microwatt, milliampere.
            let (kind, scale) = match id.trim_end_matches(|c: char| c.is_ascii_digit()) {
                "temp" => (SensorKind::Celsius, 1e3),
                "fan" => (SensorKind::Rpm, 1.0),
                "in" => (SensorKind::Volt, 1e3),
                "power" => (SensorKind::Watt, 1e6),
                "curr" => (SensorKind::Ampere, 1e3),
                _ => continue,
            };
            let number = |suffix: &str| root.number::<f64>(&format!("{dir}/{id}_{suffix}"));
            let Some(value) = number("input").map(|v| v / scale) else {
                continue;
            };
            // Unconnected headers read absurd values.
            if kind == SensorKind::Celsius && !(-60.0..=200.0).contains(&value) {
                continue;
            }
            let limit = |s: &str| number(s).map(|v| v / scale).filter(|v| *v > 0.0);
            let crit = limit("crit").filter(|_| kind != SensorKind::Rpm);
            let high = limit("max").filter(|_| kind != SensorKind::Rpm);
            let alarm = ["alarm", "crit_alarm", "max_alarm", "min_alarm", "fault"]
                .iter()
                .any(|s| number(s) == Some(1.0));
            let stopped = kind == SensorKind::Rpm && value == 0.0 && limit("min").is_some();
            let status = if crit.is_some_and(|l| value >= l) || stopped {
                Status::Crit
            } else if alarm || high.is_some_and(|l| value >= l) {
                Status::Warn
            } else {
                Status::Ok
            };
            let label = root
                .text(&format!("{dir}/{id}_label"))
                .unwrap_or_else(|| id.into());
            sensors.push(Sensor {
                name: clip(&format!("{chip} {label}"), 120),
                kind,
                value,
                limit: crit.or(high),
                status,
            });
        }
    }
    // Single-board computers often have only thermal zones.
    if sensors.iter().all(|s| s.kind != SensorKind::Celsius) {
        for zone in root.names("sys/class/thermal") {
            let dir = format!("sys/class/thermal/{zone}");
            if let Some(milli) = root.number::<f64>(&format!("{dir}/temp")) {
                let value = milli / 1e3;
                let kind = root.text(&format!("{dir}/type")).unwrap_or(zone);
                sensors.push(Sensor {
                    name: clip(&kind, 120),
                    kind: SensorKind::Celsius,
                    value,
                    limit: None,
                    status: Status::Ok,
                });
            }
        }
    }
    sensors.truncate(MAX_SENSORS);
    sensors
}

fn batteries(root: &Root) -> Vec<Battery> {
    let mut found = Vec::new();
    for name in root.names("sys/class/power_supply") {
        let file = |f: &str| format!("sys/class/power_supply/{name}/{f}");
        let number = |f: &str| root.number::<f64>(&file(f));
        if root.text(&file("type")).as_deref() != Some("Battery") {
            continue;
        }
        let ratio = |now: &str, full: &str| {
            let (now, full) = (number(now)?, number(full)?);
            (full > 0.0).then(|| (now / full * 100.0).clamp(0.0, 200.0))
        };
        found.push(Battery {
            percent: number("capacity")
                .or_else(|| ratio("energy_now", "energy_full"))
                .or_else(|| ratio("charge_now", "charge_full")),
            charge: root
                .text(&file("status"))
                .map_or("Unknown".into(), |s| clip(&s, 40)),
            health_percent: ratio("energy_full", "energy_full_design")
                .or_else(|| ratio("charge_full", "charge_full_design")),
            cycles: root.number(&file("cycle_count")).filter(|c| *c > 0),
            model: root
                .text(&file("model_name"))
                .map_or(String::new(), |s| clip(&s, 80)),
            name: clip(&name, 80),
        });
    }
    found.truncate(32);
    found
}

#[cfg(test)]
mod tests {
    use super::{super::fs::Tree, *};

    #[test]
    fn hwmon_values_limits_and_alarms() {
        let tree = Tree::new(&[
            ("sys/class/hwmon/hwmon0/name", "coretemp\n"),
            ("sys/class/hwmon/hwmon0/temp1_input", "71000\n"),
            ("sys/class/hwmon/hwmon0/temp1_label", "Package id 0\n"),
            ("sys/class/hwmon/hwmon0/temp1_max", "70000\n"),
            ("sys/class/hwmon/hwmon0/temp1_crit", "100000\n"),
            ("sys/class/hwmon/hwmon1/name", "nct6798\n"),
            ("sys/class/hwmon/hwmon1/fan1_input", "0\n"),
            ("sys/class/hwmon/hwmon1/fan1_min", "300\n"),
            ("sys/class/hwmon/hwmon1/fan2_input", "0\n"),
            ("sys/class/hwmon/hwmon1/in0_input", "1032\n"),
            ("sys/class/hwmon/hwmon1/temp9_input", "-128000\n"),
            ("sys/class/hwmon/hwmon1/pwm1", "128\n"),
            ("sys/class/hwmon/hwmon2/name", "amdgpu\n"),
            ("sys/class/hwmon/hwmon2/power1_input", "45500000\n"),
            ("sys/class/hwmon/hwmon2/power1_alarm", "1\n"),
        ]);
        let got: Vec<_> = read(&tree.0)
            .into_iter()
            .map(|s| (s.name, s.kind, s.value, s.limit, s.status))
            .collect();
        use SensorKind::*;
        assert_eq!(
            got,
            [
                (
                    "coretemp Package id 0".into(),
                    Celsius,
                    71.0,
                    Some(100.0),
                    Status::Warn
                ),
                ("nct6798 fan1".into(), Rpm, 0.0, None, Status::Crit),
                ("nct6798 fan2".into(), Rpm, 0.0, None, Status::Ok),
                ("nct6798 in0".into(), Volt, 1.032, None, Status::Ok),
                ("amdgpu power1".into(), Watt, 45.5, None, Status::Warn),
            ]
        );
    }

    #[test]
    fn thermal_zones_when_there_is_nothing_better() {
        let tree = Tree::new(&[
            ("sys/class/thermal/thermal_zone0/type", "cpu-thermal\n"),
            ("sys/class/thermal/thermal_zone0/temp", "48500\n"),
            ("sys/class/thermal/cooling_device0/type", "Processor\n"),
        ]);
        let got = read(&tree.0);
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].name.as_str(), got[0].value), ("cpu-thermal", 48.5));
    }

    #[test]
    fn battery_health_from_either_unit() {
        let dir = "sys/class/power_supply";
        let tree = Tree::new(&[
            (&format!("{dir}/AC/type"), "Mains\n"),
            (&format!("{dir}/BAT0/type"), "Battery\n"),
            (&format!("{dir}/BAT0/capacity"), "87\n"),
            (&format!("{dir}/BAT0/status"), "Discharging\n"),
            (&format!("{dir}/BAT0/energy_full"), "45000000\n"),
            (&format!("{dir}/BAT0/energy_full_design"), "50000000\n"),
            (&format!("{dir}/BAT0/cycle_count"), "212\n"),
            (&format!("{dir}/hidpp_battery_0/type"), "Battery\n"),
        ]);
        let got = batteries(&tree.0);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].percent, Some(87.0));
        assert_eq!(got[0].health_percent, Some(90.0));
        assert_eq!(got[0].cycles, Some(212));
        assert_eq!(got[1].percent, None);
    }
}
