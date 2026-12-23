//! Settings that make a server easy to break into, and what fail2ban does.

use std::time::Duration;

use lightmon_protocol::state::{Fail2ban, Security, SecurityCheck, Status};

use super::{Batch, Root, Source, packages::newer_kernel, probe, run};

pub struct SecuritySource(pub Root);

impl Source for SecuritySource {
    // Often enough for alerts, which look at the last five minutes.
    const EVERY: Duration = Duration::from_secs(120);

    async fn read(&mut self, out: &mut Batch) {
        let probe = probe::load();
        let mut security = Security::default();
        if let Some(probe) = &probe {
            security.checks = ssh(&|key| probe.sshd.get(key).map(String::as_str));
            security.fail2ban = probe.fail2ban.clone();
        }
        // The programs below look at this system, not at one mounted elsewhere.
        if self.0.0.as_os_str() == "/" {
            security.checks.extend(self.system().await);
        }
        for check in &security.checks {
            let ok = f64::from(check.status == Status::Ok);
            out.push_labeled("security_check_ok", "check", &check.id, ok);
        }
        if let Some(Fail2ban { running, jails }) = &security.fail2ban {
            out.push("fail2ban_ok", f64::from(*running));
            for jail in jails {
                out.push_labeled("fail2ban_banned", "jail", &jail.name, jail.banned as f64);
            }
        }
        if !security.checks.is_empty() || security.fail2ban.is_some() {
            out.state.security = Some(security);
        }
    }
}

fn check(id: &str, status: Status, detail: &str) -> SecurityCheck {
    SecurityCheck {
        id: id.into(),
        status,
        detail: detail.into(),
    }
}

/// From `sshd -T`, which prints the settings that are in force.
fn ssh<'a>(get: &dyn Fn(&str) -> Option<&'a str>) -> Vec<SecurityCheck> {
    let mut checks = Vec::new();
    let password = get("passwordauthentication") == Some("yes");
    if let Some(root) = get("permitrootlogin") {
        checks.push(match root {
            "yes" if password => check(
                "ssh_root",
                Status::Crit,
                "root can sign in with a password.",
            ),
            "yes" => check("ssh_root", Status::Warn, "root can sign in, with a key."),
            "no" => check("ssh_root", Status::Ok, "root cannot sign in."),
            _ => check(
                "ssh_root",
                Status::Ok,
                "root cannot sign in with a password.",
            ),
        });
    }
    if get("passwordauthentication").is_some() {
        checks.push(if password {
            check(
                "ssh_password",
                Status::Warn,
                "Passwords are accepted, so they can be guessed.",
            )
        } else {
            check("ssh_password", Status::Ok, "Only keys are accepted.")
        });
    }
    if get("permitemptypasswords") == Some("yes") && password {
        checks.push(check(
            "ssh_empty",
            Status::Crit,
            "Accounts without a password can sign in.",
        ));
    }
    checks
}

impl SecuritySource {
    async fn system(&self) -> Vec<SecurityCheck> {
        let root = &self.0;
        let mut checks = Vec::new();
        let units = [
            "ufw",
            "firewalld",
            "nftables",
            "iptables",
            "netfilter-persistent",
        ];
        let args: Vec<&str> = ["is-active"].into_iter().chain(units).collect();
        // One line per unit, in the same order.
        if let Some(text) = run("systemctl", &args).await.filter(|t| !t.is_empty()) {
            let ufw = root.text("etc/ufw/ufw.conf").unwrap_or_default();
            checks.push(firewall(&units, &text, &ufw));
        }
        if root.exists("usr/bin/apt-config") {
            let dump = run("apt-config", &["dump", "APT::Periodic::Unattended-Upgrade"]).await;
            let on = apt_upgrades(&dump.unwrap_or_default())
                && root.exists("usr/bin/unattended-upgrade");
            checks.push(updates(on));
        } else if root.exists("etc/dnf") {
            let timers = [
                "is-enabled",
                "dnf-automatic.timer",
                "dnf-automatic-install.timer",
                "dnf5-automatic.timer",
            ];
            let text = run("systemctl", &timers).await.unwrap_or_default();
            checks.push(updates(text.lines().any(|l| l == "enabled")));
        }
        let waits = if root.exists("run/reboot-required") {
            Some(true)
        } else {
            newer_kernel(root).await
        };
        checks.extend(waits.map(|waits| {
            if waits {
                check(
                    "reboot",
                    Status::Warn,
                    "An installed update only takes effect after a reboot.",
                )
            } else {
                check("reboot", Status::Ok, "No update waits for a reboot.")
            }
        }));
        checks
    }
}

fn firewall(units: &[&str], active: &str, ufw: &str) -> SecurityCheck {
    // The ufw service counts as active even while ufw itself is off.
    let ufw_on = ufw
        .lines()
        .any(|l| l.trim().eq_ignore_ascii_case("enabled=yes"));
    let on = units
        .iter()
        .zip(active.lines())
        .find(|(unit, state)| *state == "active" && (**unit != "ufw" || ufw_on));
    match on {
        Some((unit, _)) => check("firewall", Status::Ok, &format!("{unit} is on.")),
        None => check(
            "firewall",
            Status::Warn,
            "No firewall service is on. A firewall outside this server is not seen here.",
        ),
    }
}

/// `APT::Periodic::Unattended-Upgrade "1";`: every how many days, 0 is never.
fn apt_upgrades(dump: &str) -> bool {
    let value = dump.split('"').nth(1).unwrap_or_default();
    value != "0" && !value.is_empty()
}

fn updates(on: bool) -> SecurityCheck {
    if on {
        check(
            "updates",
            Status::Ok,
            "Security updates install themselves.",
        )
    } else {
        check(
            "updates",
            Status::Warn,
            "Security updates have to be installed by hand.",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_settings() {
        let found = |root: &'static str, password: &'static str, empty: &'static str| {
            let get = move |key: &str| match key {
                "permitrootlogin" => Some(root),
                "passwordauthentication" => Some(password),
                "permitemptypasswords" => Some(empty),
                _ => None,
            };
            let checks = ssh(&get).into_iter();
            checks.map(|c| c.status).collect::<Vec<_>>()
        };
        use Status::*;
        assert_eq!(found("yes", "yes", "no"), [Crit, Warn]);
        assert_eq!(found("yes", "no", "yes"), [Warn, Ok]);
        assert_eq!(found("without-password", "yes", "yes"), [Ok, Warn, Crit]);
        assert_eq!(found("no", "no", "no"), [Ok, Ok]);
        assert!(ssh(&|_| None).is_empty(), "no ssh server");
    }

    #[test]
    fn firewalls() {
        let units = ["ufw", "firewalld"];
        let status = |active, ufw| firewall(&units, active, ufw).status;
        assert_eq!(status("active\ninactive\n", "ENABLED=yes"), Status::Ok);
        assert_eq!(status("active\ninactive\n", "ENABLED=no"), Status::Warn);
        assert_eq!(status("inactive\nactive\n", ""), Status::Ok);
        assert_eq!(status("inactive\ninactive\n", ""), Status::Warn);
    }

    #[test]
    fn automatic_updates() {
        assert!(apt_upgrades("APT::Periodic::Unattended-Upgrade \"1\";\n"));
        assert!(!apt_upgrades("APT::Periodic::Unattended-Upgrade \"0\";\n"));
        assert!(!apt_upgrades(""));
    }
}
