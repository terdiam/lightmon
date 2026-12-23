//! Which advisories apply to a package of a given version.

use std::cmp::Ordering;

use lightmon_protocol::version::Scheme;
use serde::{Deserialize, Serialize};

/// A release of a distribution that has advisories.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Release {
    /// `Debian:12`; OSV may add to it, as in `Red Hat:enterprise_linux:9::baseos`.
    pub name: String,
    /// The distribution, which is also the folder with the download. There are folders for
    /// single releases as well, but nobody has updated those since October 2024.
    pub feed: &'static str,
}

impl Release {
    /// From `ID` and `VERSION_ID` of `/etc/os-release`.
    pub fn of(os: &str, version: &str) -> Option<Self> {
        let numeric = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let mut parts = version.split('.');
        let major = parts.next().filter(|p| numeric(p))?;
        let minor = parts.next().filter(|p| numeric(p));
        let of = |feed, name| Self { name, feed };
        Some(match os {
            "debian" => of("Debian", format!("Debian:{major}")),
            "ubuntu" => {
                let minor = minor?;
                let even = major.parse::<u32>().ok()? % 2 == 0;
                let lts = if even && minor == "04" { ":LTS" } else { "" };
                of("Ubuntu", format!("Ubuntu:{major}.{minor}{lts}"))
            }
            // `3.21.0_alpha20240923` is edge, which has no advisories of its own.
            "alpine" if !version.contains('_') => {
                of("Alpine", format!("Alpine:v{major}.{}", minor?))
            }
            "rocky" => of("Rocky Linux", format!("Rocky Linux:{major}")),
            "almalinux" => of("AlmaLinux", format!("AlmaLinux:{major}")),
            "rhel" => of("Red Hat", format!("Red Hat:enterprise_linux:{major}")),
            _ => return None,
        })
    }

    pub fn scheme(&self) -> Scheme {
        match self.feed {
            "Debian" | "Ubuntu" => Scheme::Deb,
            "Alpine" => Scheme::Apk,
            _ => Scheme::Rpm,
        }
    }

    /// Whether an advisory for `ecosystem` is one for this release.
    pub fn covers(&self, ecosystem: &str) -> bool {
        let rest = ecosystem.strip_prefix(self.name.as_str());
        // `Ubuntu:22.04` is not `Ubuntu:22.04:LTS`; only Red Hat splits a release further.
        let split = self.feed == "Red Hat";
        rest.is_some_and(|r| r.is_empty() || (split && r.starts_with([':', '.'])))
    }
}

/// In the order OSV lists them; `Introduced("0")` is "since ever".
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    Introduced(String),
    Fixed(String),
    LastAffected(String),
}

/// An affected version has to be in one of these.
pub type Ranges = Vec<Vec<Event>>;

/// `Some` when the version is affected, with the first version that is not.
pub fn affected(scheme: Scheme, ranges: &[Vec<Event>], installed: &str) -> Option<Option<String>> {
    ranges.iter().find_map(|events| {
        let mut hit = false;
        let mut fix: Option<&String> = None;
        let mut events: Vec<&Event> = events.iter().collect();
        events.sort_by(|a, b| match (at(a), at(b)) {
            ("0", "0") => Ordering::Equal,
            ("0", _) => Ordering::Less,
            (_, "0") => Ordering::Greater,
            (a, b) => scheme.compare(a, b),
        });
        for event in events {
            let version = at(event);
            let reached = version == "0" || scheme.compare(version, installed).is_le();
            match event {
                Event::Introduced(_) if reached => hit = true,
                Event::Fixed(_) if reached => hit = false,
                Event::Fixed(version) => fix = fix.or(Some(version)),
                Event::LastAffected(_) if scheme.compare(version, installed).is_lt() => hit = false,
                _ => {}
            }
        }
        hit.then(|| fix.cloned())
    })
}

fn at(event: &Event) -> &str {
    let (Event::Introduced(v) | Event::Fixed(v) | Event::LastAffected(v)) = event;
    v
}

/// Packages of the Red Hat family come in streams: an update of nodejs 20 says nothing
/// about nodejs 18. `installed` finds the version of another package of the same system.
pub fn same_stream<'a>(
    stream: &str,
    ranges: &[Vec<Event>],
    version: &str,
    installed: impl Fn(&str) -> Option<&'a str>,
) -> bool {
    let modular = |v: &str| v.contains(".module");
    let fixes = ranges.iter().flatten().map(at).filter(|v| *v != "0");
    if fixes.clone().next().is_some() && !fixes.clone().any(|f| modular(f) == modular(version)) {
        return false;
    }
    // AlmaLinux also writes `python3.9:3.9.21` for a package that is not a module.
    let Some((module, number)) = stream.split_once(':').filter(|_| modular(version)) else {
        return true;
    };
    // `rhel8` and the like are not a version.
    if !number.starts_with(|c: char| c.is_ascii_digit()) {
        return true;
    }
    installed(module).is_none_or(|v| {
        let v = v.split_once(':').map_or(v, |v| v.1);
        let rest = v.strip_prefix(number);
        rest.is_some_and(|r| !r.starts_with(|c: char| c.is_ascii_digit()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn releases() {
        let name = |os, version| Release::of(os, version).map(|r| r.name);
        let some = |s: &str| Some(s.to_string());
        assert_eq!(name("debian", "12"), some("Debian:12"));
        assert_eq!(name("ubuntu", "24.04"), some("Ubuntu:24.04:LTS"));
        assert_eq!(name("ubuntu", "25.10"), some("Ubuntu:25.10"));
        assert_eq!(name("alpine", "3.20.3"), some("Alpine:v3.20"));
        assert_eq!(name("rocky", "9.4"), some("Rocky Linux:9"));
        assert_eq!(name("alpine", "3.21.0_alpha20240923"), None);
        assert_eq!(name("fedora", "41"), None);
        // It becomes part of an address.
        assert_eq!(name("debian", "../x"), None);
        assert_eq!(name("ubuntu", "24.04/.."), None);
        assert_eq!(name("debian", ""), None);

        let rhel = Release::of("rhel", "9.4").unwrap();
        assert!(rhel.covers("Red Hat:enterprise_linux:9::baseos"));
        assert!(!rhel.covers("Red Hat:rhel_eus:9.2::baseos"));
        assert!(!Release::of("debian", "1").unwrap().covers("Debian:12"));
        let ubuntu = Release::of("ubuntu", "25.04").unwrap();
        assert!(ubuntu.covers("Ubuntu:25.04") && !ubuntu.covers("Ubuntu:25.04:LTS"));
    }

    #[test]
    fn ranges() {
        let i = |v: &str| Event::Introduced(v.into());
        let f = |v: &str| Event::Fixed(v.into());
        let fixed = |v: &str| Some(Some(v.to_string()));
        let deb = |events: &[Event], v| affected(Scheme::Deb, &[events.to_vec()], v);
        let one = [i("0"), f("1.2-3")];
        assert_eq!(deb(&one, "1.2-2"), fixed("1.2-3"));
        assert_eq!(deb(&one, "1.2-3"), None);
        assert_eq!(deb(&[i("0")], "9"), Some(None), "no update yet");
        let two = [i("0"), f("1.5"), i("2.0"), f("2.4")];
        assert_eq!(deb(&two, "1.4"), fixed("1.5"));
        assert_eq!(deb(&two, "1.9"), None);
        assert_eq!(deb(&two, "2.1"), fixed("2.4"));
        assert_eq!(deb(&[i("0"), f("0")], "1"), None, "never affected");
        let last = [i("0"), Event::LastAffected("1.3".into())];
        assert_eq!(deb(&last, "1.3"), Some(None));
        assert_eq!(deb(&last, "1.4"), None);
        assert_eq!(affected(Scheme::Deb, &[], "1"), None);
    }

    #[test]
    fn streams() {
        let fix = |v: &str| vec![vec![Event::Introduced("0".into()), Event::Fixed(v.into())]];
        let modular = fix("1:20.16.0-1.module+el9.4.0");
        let node = |v: &'static str| move |name: &str| (name == "nodejs").then_some(v);
        let v18 = "1:18.20.2-1.module+el9.4.0";
        let v20 = "1:20.11.1-1.module+el9.4.0";
        assert!(!same_stream("nodejs:20", &modular, v18, node(v18)));
        assert!(same_stream("nodejs:20", &modular, v20, node(v20)));
        assert!(!same_stream("nodejs:2", &modular, v20, node(v20)));
        let plain = "1:16.20.2-8.el9";
        assert!(!same_stream("nodejs:20", &modular, plain, node(plain)));
        assert!(same_stream(
            "",
            &fix("0:3.0.7-25.el9"),
            "0:3.0.7-24.el9",
            |_| None
        ));
        assert!(same_stream("container-tools:rhel8", &modular, v20, |_| {
            None
        }));
        let python = |name: &str| (name == "python3.9").then_some("3.9.18-3.el9_4.5");
        let fixed = fix("3.9.21-1.el9_5");
        assert!(same_stream(
            "python3.9:3.9.21",
            &fixed,
            "3.9.18-3.el9_4.5",
            python
        ));
    }
}
