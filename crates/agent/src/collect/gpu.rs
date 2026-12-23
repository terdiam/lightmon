//! NVIDIA through `nvidia-smi` (a static binary cannot load NVML), AMD and Intel
//! through sysfs.

use std::time::Duration;

use lightmon_protocol::state::Gpu;

use super::{Batch, Root, Source, clip, run};

const MIB: f64 = 1_048_576.0;

pub struct Gpus(pub Root);

impl Source for Gpus {
    const EVERY: Duration = Duration::from_secs(10);

    async fn read(&mut self, out: &mut Batch) {
        let query = "--query-gpu=index,name,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw,power.limit,clocks.gr";
        let mut gpus = match run("nvidia-smi", &[query, "--format=csv,noheader,nounits"]).await {
            Some(text) => nvidia(&text),
            None => Vec::new(),
        };
        gpus.extend(sysfs(&self.0));
        gpus.truncate(64);
        if gpus.is_empty() {
            return;
        }
        for g in &gpus {
            out.push_some("gpu_percent", "gpu", &g.name, g.usage_percent);
            out.push_some("gpu_memory_used_bytes", "gpu", &g.name, g.memory_used_bytes);
            out.push_some(
                "gpu_memory_total_bytes",
                "gpu",
                &g.name,
                g.memory_total_bytes,
            );
            out.push_some("gpu_celsius", "gpu", &g.name, g.celsius);
            out.push_some("gpu_watts", "gpu", &g.name, g.watts);
        }
        out.state.gpus = Some(gpus);
    }
}

fn nvidia(csv: &str) -> Vec<Gpu> {
    csv.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split(", ").map(str::trim).collect();
            // `[N/A]` and `[Not Supported]` do not parse, which is what we want.
            let n = |i: usize| f.get(i)?.parse::<f64>().ok();
            (f.len() == 9).then(|| Gpu {
                name: clip(&format!("{} {}", f[0], f[1]), 120),
                usage_percent: n(2),
                memory_used_bytes: n(3).map(|m| m * MIB),
                memory_total_bytes: n(4).map(|m| m * MIB),
                celsius: n(5),
                watts: n(6),
                watts_limit: n(7),
                mhz: n(8),
            })
        })
        .collect()
}

fn sysfs(root: &Root) -> Vec<Gpu> {
    let mut gpus = Vec::new();
    for card in root.names("sys/class/drm") {
        // `card0`, not its connectors such as `card0-HDMI-A-1`.
        let Some(index) = card
            .strip_prefix("card")
            .filter(|i| i.parse::<u32>().is_ok())
        else {
            continue;
        };
        let dir = format!("sys/class/drm/{card}");
        let vendor = match root.text(&format!("{dir}/device/vendor")).as_deref() {
            Some("0x1002") => "AMD",
            Some("0x8086") => "Intel",
            _ => continue,
        };
        let number = |f: &str| root.number::<f64>(&format!("{dir}/{f}"));
        let hwmon = root
            .names(&format!("{dir}/device/hwmon"))
            .into_iter()
            .next();
        let sensor = |f: &str| number(&format!("device/hwmon/{}/{f}", hwmon.as_deref()?));
        let product = root.text(&format!("{dir}/device/product_name"));
        let id = root.text(&format!("{dir}/device/device"));
        let name = product.or(id).unwrap_or_default();
        gpus.push(Gpu {
            name: clip(&format!("{index} {vendor} {name}"), 120),
            usage_percent: number("device/gpu_busy_percent"),
            memory_used_bytes: number("device/mem_info_vram_used"),
            memory_total_bytes: number("device/mem_info_vram_total"),
            celsius: sensor("temp1_input").map(|m| m / 1e3),
            watts: sensor("power1_average")
                .or_else(|| sensor("power1_input"))
                .map(|w| w / 1e6),
            watts_limit: sensor("power1_cap").map(|w| w / 1e6),
            mhz: number("gt_act_freq_mhz").or_else(|| number("device/tile0/gt0/freq0/act_freq")),
        });
    }
    gpus
}

#[cfg(test)]
mod tests {
    use super::{super::fs::Tree, *};

    #[test]
    fn nvidia_rows_with_and_without_support() {
        let gpus = nvidia(
            "0, NVIDIA GeForce RTX 4090, 82, 19456, 24564, 76, 318.21, 450.00, 2520\n1, Tesla K80, [N/A], 0, 11441, 35, [Not Supported], [N/A], 324\nNVIDIA-SMI has failed\n",
        );
        assert_eq!(gpus.len(), 2);
        assert_eq!(gpus[0].name, "0 NVIDIA GeForce RTX 4090");
        assert_eq!(gpus[0].usage_percent, Some(82.0));
        assert_eq!(gpus[0].memory_used_bytes, Some(19456.0 * MIB));
        assert_eq!(gpus[1].usage_percent, None);
        assert_eq!(gpus[1].watts, None);
    }

    #[test]
    fn amd_and_intel_cards() {
        let d = "sys/class/drm";
        let tree = Tree::new(&[
            (&format!("{d}/card0/device/vendor"), "0x1002\n"),
            (&format!("{d}/card0/device/device"), "0x744c\n"),
            (&format!("{d}/card0/device/gpu_busy_percent"), "37\n"),
            (
                &format!("{d}/card0/device/mem_info_vram_used"),
                "1073741824\n",
            ),
            (
                &format!("{d}/card0/device/hwmon/hwmon3/temp1_input"),
                "54000\n",
            ),
            (
                &format!("{d}/card0/device/hwmon/hwmon3/power1_average"),
                "123000000\n",
            ),
            (&format!("{d}/card0-DP-1/status"), "connected\n"),
            (&format!("{d}/card1/device/vendor"), "0x8086\n"),
            (&format!("{d}/card1/gt_act_freq_mhz"), "1100\n"),
            (&format!("{d}/card2/device/vendor"), "0x1af4\n"),
        ]);
        let gpus = sysfs(&tree.0);
        assert_eq!(gpus.len(), 2);
        assert_eq!(gpus[0].name, "0 AMD 0x744c");
        assert_eq!((gpus[0].celsius, gpus[0].watts), (Some(54.0), Some(123.0)));
        assert_eq!(gpus[1].mhz, Some(1100.0));
        assert_eq!(gpus[1].usage_percent, None);
    }
}
