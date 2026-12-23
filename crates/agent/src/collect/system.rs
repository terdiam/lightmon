//! CPU, load, pressure, memory, swap and uptime.

use sysinfo::System;

use super::{Batch, Collector, Rates, Root};

pub struct SystemCollector {
    system: System,
    root: Root,
    rates: Rates,
}

impl SystemCollector {
    pub fn new(root: Root) -> Result<Self, sysinfo::Error> {
        let mut system = System::new()?;
        // CPU usage is the difference between two readings.
        system.refresh_cpu_usage();
        Ok(Self {
            system,
            root,
            rates: Rates::default(),
        })
    }
}

impl Collector for SystemCollector {
    fn collect(&mut self, out: &mut Batch) {
        let system = &mut self.system;
        system.refresh_cpu_usage();
        system.refresh_memory();

        out.push("cpu_percent", system.global_cpu_usage().into());
        for (i, cpu) in system.cpus().iter().enumerate() {
            out.push_labeled(
                "cpu_core_percent",
                "core",
                &i.to_string(),
                cpu.usage().into(),
            );
        }
        if let Ok(load) = System::load_average() {
            out.push("load_1", load.one);
            out.push("load_5", load.five);
            out.push("load_15", load.fifteen);
        }
        out.push("memory_total_bytes", system.total_memory() as f64);
        out.push("memory_used_bytes", system.used_memory() as f64);
        if system.total_memory() > 0 {
            let share = system.used_memory() as f64 / system.total_memory() as f64;
            out.push("memory_percent", share * 100.0);
        }
        out.push("swap_total_bytes", system.total_swap() as f64);
        out.push("swap_used_bytes", system.used_swap() as f64);
        if let Ok(uptime) = System::uptime() {
            out.push("uptime_seconds", uptime as f64);
        }
        self.kernel(out);
    }
}

impl SystemCollector {
    fn kernel(&mut self, out: &mut Batch) {
        let root = &self.root;
        let cpus = root.names("sys/devices/system/cpu");
        let cpus = || {
            cpus.iter().filter(|n| {
                n.strip_prefix("cpu")
                    .is_some_and(|i| i.parse::<u32>().is_ok())
            })
        };
        let mhz: Vec<f64> = cpus()
            .filter_map(|c| {
                root.number::<f64>(&format!(
                    "sys/devices/system/cpu/{c}/cpufreq/scaling_cur_freq"
                ))
            })
            .map(|khz| khz / 1_000.0)
            .collect();
        if !mhz.is_empty() {
            out.push(
                "cpu_frequency_mhz",
                mhz.iter().sum::<f64>() / mhz.len() as f64,
            );
        }
        let throttled: Vec<f64> = cpus()
            .filter_map(|c| {
                root.number(&format!(
                    "sys/devices/system/cpu/{c}/thermal_throttle/core_throttle_count"
                ))
            })
            .collect();
        if !throttled.is_empty()
            && let Some(rate) =
                self.rates
                    .per_second("throttle".into(), throttled.iter().sum(), out.seconds)
        {
            out.push("cpu_throttles_per_second", rate);
        }

        for resource in ["cpu", "memory", "io"] {
            if let Some(percent) = root
                .text(&format!("proc/pressure/{resource}"))
                .and_then(|t| pressure(&t))
            {
                out.push(&format!("pressure_{resource}_percent"), percent);
            }
        }
        if let Some(arc) = root
            .text("proc/spl/kstat/zfs/arcstats")
            .and_then(|t| kstat(&t, "size"))
        {
            out.push("zfs_arc_bytes", arc);
        }
        let (mut corrected, mut lost, mut found) = (0.0, 0.0, false);
        for mc in root.names("sys/devices/system/edac/mc") {
            let count = |f| root.number::<f64>(&format!("sys/devices/system/edac/mc/{mc}/{f}"));
            if let (Some(ce), Some(ue)) = (count("ce_count"), count("ue_count")) {
                (corrected, lost, found) = (corrected + ce, lost + ue, true);
            }
        }
        if found {
            out.push("memory_ecc_corrected", corrected);
            out.push("memory_ecc_uncorrected", lost);
        }
    }
}

/// Share of the last 10 seconds in which some task had to wait.
fn pressure(text: &str) -> Option<f64> {
    let line = text.lines().find(|l| l.starts_with("some "))?;
    let avg = line.split(' ').find_map(|f| f.strip_prefix("avg10="))?;
    avg.parse().ok()
}

/// One value of a ZFS `name type data` table.
pub fn kstat(text: &str, name: &str) -> Option<f64> {
    text.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        (fields.next()? == name).then(|| fields.nth(1)?.parse().ok())?
    })
}

#[cfg(test)]
mod tests {
    use super::{super::fs::Tree, *};

    #[test]
    fn kernel_files() {
        let cpu = "sys/devices/system/cpu";
        let tree = Tree::new(&[
            (&format!("{cpu}/cpu0/cpufreq/scaling_cur_freq"), "3000000\n"),
            (&format!("{cpu}/cpu1/cpufreq/scaling_cur_freq"), "2000000\n"),
            (
                &format!("{cpu}/cpu0/thermal_throttle/core_throttle_count"),
                "10\n",
            ),
            (&format!("{cpu}/cpufreq/ignored"), ""),
            (
                "proc/pressure/io",
                "some avg10=12.50 avg60=3.00 avg300=1.00 total=123\nfull avg10=1.00 avg60=0.00 avg300=0.00 total=1\n",
            ),
            (
                "proc/spl/kstat/zfs/arcstats",
                "13 1 0x01 147 39984 2571 90\nname                            type data\nhits                            4    777\nsize                            4    1048576\n",
            ),
            ("sys/devices/system/edac/mc/mc0/ce_count", "2\n"),
            ("sys/devices/system/edac/mc/mc0/ue_count", "1\n"),
        ]);
        let mut collector = SystemCollector::new(tree.0.clone()).unwrap();
        let mut first = Batch::new(10.0);
        collector.kernel(&mut first);
        tree.write(
            &format!("{cpu}/cpu0/thermal_throttle/core_throttle_count"),
            "30",
        );
        let mut second = Batch::new(10.0);
        collector.kernel(&mut second);
        let got = |name: &str| {
            let sample = second.samples.iter().find(|s| s.name == name);
            sample.map(|s| s.value)
        };
        assert_eq!(got("cpu_frequency_mhz"), Some(2500.0));
        assert_eq!(got("cpu_throttles_per_second"), Some(2.0));
        assert_eq!(got("pressure_io_percent"), Some(12.5));
        assert_eq!(got("pressure_cpu_percent"), None);
        assert_eq!(got("zfs_arc_bytes"), Some(1048576.0));
        assert_eq!(got("memory_ecc_corrected"), Some(2.0));
        assert_eq!(got("memory_ecc_uncorrected"), Some(1.0));
    }
}
