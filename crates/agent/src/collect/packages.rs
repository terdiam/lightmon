//! What is installed on the host and in the images of running containers, for the
//! server to look up known vulnerabilities. Only names and versions are read.

use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use lightmon_protocol::{
    state::{Package, PackageSet},
    version::Scheme,
};

use super::{Batch, Root, Source, clip, containers::Engine, run};

/// Sent again even without a change, in case the server lost it.
const AGAIN: Duration = Duration::from_secs(24 * 3_600);
const MAX_IMAGES: usize = 100;
/// The server takes a section of 1 MB; a package is about 50 bytes.
const MAX_PACKAGES: usize = 15_000;
const MAX_DATABASE: usize = 128 * 1024 * 1024;

const DPKG: &str = "var/lib/dpkg/status";
/// One file per package, in images without a package manager.
const DPKG_PARTS: &str = "var/lib/dpkg/status.d";
const APK: [&str; 2] = ["lib/apk/db/installed", "usr/lib/apk/db/installed"];
const RPM: [&str; 3] = [
    "var/lib/rpm/rpmdb.sqlite",
    "usr/lib/sysimage/rpm/rpmdb.sqlite",
    "var/lib/rpm/Packages",
];
const RPM_FORMAT: &str =
    "%{NAME}\t%{EPOCHNUM}:%{VERSION}-%{RELEASE}\t%{SOURCERPM}\t%{ARCH}\t%{INSTALLTIME}\n";

pub struct Packages {
    root: Root,
    engines: Vec<Engine>,
    /// Where an image's RPM database is put to read it.
    scratch: PathBuf,
    /// By image id: an image never changes.
    images: HashMap<String, PackageSet>,
    sent: Option<(Instant, PackageSet, Vec<PackageSet>)>,
}

impl Packages {
    pub fn new(root: Root, engines: Vec<Engine>, keep: &Path) -> Self {
        Self {
            root,
            engines,
            scratch: keep.join("image-packages"),
            images: HashMap::new(),
            sent: None,
        }
    }
}

impl Source for Packages {
    const EVERY: Duration = Duration::from_secs(600);

    async fn read(&mut self, out: &mut Batch) {
        let host = host(&self.root).await;
        let images = self.images().await;
        let new = |(at, h, i): &(Instant, PackageSet, Vec<PackageSet>)| {
            at.elapsed() > AGAIN || *h != host || *i != images
        };
        if self.sent.as_ref().is_none_or(new) {
            out.state.packages = Some(host.clone());
            out.state.images = Some(images.clone());
            self.sent = Some((Instant::now(), host, images));
        }
    }
}

async fn host(root: &Root) -> PackageSet {
    let release = os_release(&root.text("etc/os-release").unwrap_or_default());
    let mut set = PackageSet {
        os: release.0,
        version: release.1,
        ..PackageSet::default()
    };
    let kernel = root.text("proc/sys/kernel/osrelease");
    let apk = APK.iter().find_map(|p| root.text(p));
    set.packages = if let Some(status) = root.text(DPKG) {
        dpkg(&status, kernel.as_deref())
    } else if let Some(installed) = apk {
        self::apk(&installed)
    } else if RPM.iter().any(|p| root.exists(p)) {
        let root = root.0.to_string_lossy();
        let list = run("rpm", &["--root", &root, "-qa", "--qf", RPM_FORMAT]).await;
        rpm(&list.unwrap_or_default(), kernel.as_deref())
    } else {
        Vec::new()
    };
    finish(set)
}

/// Whether a newer kernel is installed than the one that runs. `None` when that one is
/// not from a package, so nothing can be said.
pub async fn newer_kernel(root: &Root) -> Option<bool> {
    let running = root.text("proc/sys/kernel/osrelease")?;
    if let Some(status) = root.text(DPKG) {
        let kernels: Vec<Deb> = status.split("\n\n").filter_map(Deb::read).collect();
        let now = kernels.iter().find(|k| k.is_kernel(&running))?;
        return Some(kernels.iter().any(|k| {
            k.name.starts_with("linux-image-")
                && k.source() == now.source()
                && Scheme::Deb.compare(k.version, now.version).is_gt()
        }));
    }
    let list = run("rpm", &["-q", "kernel-core", "--qf", RPM_FORMAT]).await;
    let kernels: Vec<Rpm> = list.as_deref()?.lines().filter_map(Rpm::read).collect();
    kernels.iter().find(|k| k.kernel_release() == running)?;
    let last = kernels.iter().max_by_key(|k| k.installed)?;
    Some(last.kernel_release() != running)
}

impl Packages {
    async fn images(&mut self) -> Vec<PackageSet> {
        let mut found = Vec::new();
        let mut seen = BTreeSet::new();
        let mut total = 0;
        for engine in &self.engines {
            let Some(serde_json::Value::Array(list)) = engine.get("/containers/json").await else {
                continue;
            };
            for entry in &list {
                let (Some(container), Some(image)) =
                    (entry["Id"].as_str(), entry["ImageID"].as_str())
                else {
                    continue;
                };
                // The id goes into a path: nothing but hex.
                let hex = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit());
                if !hex(container) || seen.len() >= MAX_IMAGES || !seen.insert(image.to_string()) {
                    continue;
                }
                let mut set = match self.images.get(image) {
                    Some(known) => known.clone(),
                    // Stopped or busy: tried again next time.
                    None => match inside(engine, container, &self.scratch).await {
                        Some(set) => {
                            self.images.insert(image.into(), set.clone());
                            set
                        }
                        None => continue,
                    },
                };
                set.image = clip(entry["Image"].as_str().unwrap_or(image), 200);
                total += set.packages.len();
                if total > MAX_PACKAGES {
                    set.packages.clear();
                    set.problem = "too many packages on one host".into();
                }
                found.push(set);
            }
        }
        self.images.retain(|id, _| seen.contains(id));
        found.sort_by(|a, b| a.image.cmp(&b.image));
        found
    }
}

/// `None` when the engine does not answer at all.
async fn inside(engine: &Engine, container: &str, scratch: &Path) -> Option<PackageSet> {
    let file = async |path: &str| -> Option<Vec<(String, Vec<u8>)>> {
        let url = format!("/containers/{container}/archive?path=/{path}");
        Some(untar(&engine.bytes_up_to(&url, MAX_DATABASE).await?))
    };
    let text = |files: Vec<(String, Vec<u8>)>| {
        let parts = files
            .iter()
            .map(|(_, content)| String::from_utf8_lossy(content).trim().to_string());
        parts.collect::<Vec<_>>().join("\n\n")
    };
    // `/etc/os-release` is mostly a link, which comes as a link.
    let mut release = None;
    for path in ["usr/lib/os-release", "etc/os-release"] {
        let files = file(path).await.unwrap_or_default();
        if release.is_none() && !files.is_empty() {
            release = Some(text(files));
        }
    }
    let mut set = PackageSet::default();
    let Some(release) = release else {
        engine.get("/version").await?;
        set.problem = "no Linux distribution inside".into();
        return Some(set);
    };
    (set.os, set.version) = os_release(&release);
    for path in [DPKG, DPKG_PARTS] {
        if set.packages.is_empty()
            && let Some(files) = file(path).await
        {
            // The checksums of a package lie beside it.
            let files = files.into_iter().filter(|(n, _)| !n.ends_with(".md5sums"));
            set.packages = dpkg(&text(files.collect()), None);
        }
    }
    for path in APK {
        if set.packages.is_empty()
            && let Some(files) = file(path).await
        {
            set.packages = apk(&text(files));
        }
    }
    for path in RPM {
        if set.packages.is_empty()
            && let Some(files) = file(path).await
            && let Some((_, database)) = files.into_iter().next()
        {
            let name = path.rsplit('/').next().unwrap_or(path);
            match rpm_database(scratch, name, &database).await {
                Some(list) => set.packages = rpm(&list, None),
                None => {
                    set.problem = "needs the rpm program on this host to be read".into();
                    return Some(set);
                }
            }
        }
    }
    Some(finish(set))
}

async fn rpm_database(scratch: &Path, name: &str, database: &[u8]) -> Option<String> {
    let _ = fs::remove_dir_all(scratch);
    fs::create_dir_all(scratch).ok()?;
    fs::write(scratch.join(name), database).ok()?;
    let args = ["--dbpath", scratch.to_str()?, "-qa", "--qf", RPM_FORMAT];
    let list = run("rpm", &args).await.filter(|l| !l.is_empty());
    let _ = fs::remove_dir_all(scratch);
    list
}

fn finish(mut set: PackageSet) -> PackageSet {
    set.packages.sort();
    set.packages.dedup();
    if set.packages.len() > MAX_PACKAGES {
        set.packages.clear();
        set.problem = "too many packages".into();
    } else if set.packages.is_empty() {
        set.problem = "no package list that lightmon can read".into();
    }
    set
}

/// `ID` and `VERSION_ID`
fn os_release(text: &str) -> (String, String) {
    let get = |key: &str| {
        let line = text.lines().find_map(|l| l.strip_prefix(key));
        clip(line.unwrap_or_default().trim_matches(['"', '\'']), 40)
    };
    (get("ID="), get("VERSION_ID="))
}

/// A name or version that fits into the payload and has no surprises.
fn plain(s: &str) -> bool {
    !s.is_empty() && s.len() <= 200 && s.bytes().all(|b| b.is_ascii_graphic())
}

struct Deb<'a> {
    name: &'a str,
    version: &'a str,
    source: Option<&'a str>,
}

impl<'a> Deb<'a> {
    fn read(block: &'a str) -> Option<Self> {
        let get = |key: &str| {
            let line = block.lines().find_map(|l| l.strip_prefix(key))?;
            Some(line.trim())
        };
        // Removed packages leave their settings, and an entry.
        if get("Status:").is_some_and(|s| !s.ends_with(" installed")) {
            return None;
        }
        Some(Self {
            name: get("Package:")?,
            version: get("Version:")?,
            source: get("Source:"),
        })
    }

    fn is_kernel(&self, running: &str) -> bool {
        self.name.strip_prefix("linux-image-") == Some(running)
    }

    fn source(&self) -> &'a str {
        let source = self.source.unwrap_or(self.name);
        source.split(' ').next().unwrap_or(source)
    }
}

/// By source package, which is what Debian and Ubuntu name in their advisories.
fn dpkg(status: &str, kernel: Option<&str>) -> Vec<Package> {
    let packages = status.split("\n\n").filter_map(Deb::read).filter_map(|p| {
        let mut name = p.source().to_string();
        let mut version = p.version;
        let other = name.starts_with("linux-firmware") || name == "linux-base";
        if name == "linux" || name.starts_with("linux-") && p.name.starts_with("linux-") && !other {
            // Headers and older kernels on the disk are not what runs.
            if !kernel.is_some_and(|k| p.is_kernel(k)) {
                return None;
            }
            // Signed kernels come from `linux-signed-amd64` (Debian), `linux-signed-aws` (Ubuntu).
            name = name.replacen("-signed", "", 1);
            for arch in ["-amd64", "-arm64", "-i386"] {
                name = name.strip_suffix(arch).unwrap_or(&name).to_string();
            }
        } else if let Some((_, own)) = p.source.and_then(|s| s.split_once(" (")) {
            // The source has a version of its own.
            version = own.trim_end_matches(')');
        }
        (plain(&name) && plain(version)).then(|| Package {
            name,
            version: version.into(),
            source: String::new(),
        })
    });
    packages.collect()
}

fn apk(installed: &str) -> Vec<Package> {
    let packages = installed.split("\n\n").filter_map(|block| {
        let get = |key: &str| block.lines().find_map(|l| l.strip_prefix(key));
        let name = get("o:").or(get("P:"))?;
        let version = get("V:")?;
        (plain(name) && plain(version)).then(|| Package {
            name: name.into(),
            version: version.into(),
            source: String::new(),
        })
    });
    packages.collect()
}

struct Rpm<'a> {
    name: &'a str,
    version: &'a str,
    source: Option<(&'a str, &'a str)>,
    arch: &'a str,
    installed: u64,
}

impl<'a> Rpm<'a> {
    fn read(line: &'a str) -> Option<Self> {
        let f: Vec<&str> = line.split('\t').collect();
        let [name, version, source, arch, installed] = f[..] else {
            return None;
        };
        // name-version-release.src.rpm
        let source = source.strip_suffix(".src.rpm").and_then(|s| {
            let release = s.rfind('-')?;
            let version = s[..release].rfind('-')?;
            Some((&s[..version], &s[version + 1..]))
        });
        // Imported keys look like packages.
        (name != "gpg-pubkey" && plain(name) && plain(version)).then_some(Self {
            name,
            version,
            source,
            arch,
            installed: installed.parse().unwrap_or(0),
        })
    }

    /// As `uname -r` says it.
    fn kernel_release(&self) -> String {
        let version = self.version.split_once(':').map_or(self.version, |v| v.1);
        format!("{version}.{}", self.arch)
    }
}

/// Rocky Linux names source or binary packages, AlmaLinux and Red Hat binary ones,
/// so both are listed. A source package has no epoch in its file name.
fn rpm(list: &str, kernel: Option<&str>) -> Vec<Package> {
    let rows: Vec<Rpm> = list.lines().filter_map(Rpm::read).collect();
    let names: BTreeSet<&str> = rows.iter().map(|r| r.name).collect();
    let mut packages = Vec::new();
    for row in &rows {
        // Several kernels are installed side by side; one runs.
        let of_kernel = row.source.is_some_and(|s| s.0 == "kernel");
        if of_kernel && kernel != Some(&row.kernel_release()) {
            continue;
        }
        let source = row.source.filter(|s| s.0 != row.name);
        packages.push(Package {
            name: row.name.into(),
            version: row.version.into(),
            source: source.map_or(String::new(), |s| s.0.into()),
        });
        if let Some((name, version)) = source.filter(|s| !names.contains(s.0))
            && plain(name)
            && plain(version)
        {
            packages.push(Package {
                name: name.into(),
                version: version.into(),
                source: String::new(),
            });
        }
    }
    packages
}

/// The plain files of a tar archive.
fn untar(mut data: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    while let Some((header, rest)) = data.split_at_checked(512) {
        let text = |range: std::ops::Range<usize>| {
            let field = &header[range];
            let end = field.iter().position(|b| *b == 0).unwrap_or(field.len());
            String::from_utf8_lossy(&field[..end]).trim().to_string()
        };
        // A block of zeros ends it.
        let Ok(size) = usize::from_str_radix(&text(124..136), 8) else {
            break;
        };
        let Some(content) = rest.get(..size) else {
            break;
        };
        if matches!(header[156], b'0' | 0) {
            files.push((text(0..100), content.to_vec()));
        }
        data = rest.get(size.next_multiple_of(512)..).unwrap_or_default();
    }
    files
}

#[cfg(test)]
mod tests {
    use super::{super::fs::Tree, *};

    fn package(name: &str, version: &str, source: &str) -> Package {
        Package {
            name: name.into(),
            version: version.into(),
            source: source.into(),
        }
    }

    const STATUS: &str = "Package: libssl3\nStatus: install ok installed\nSource: openssl\nVersion: 3.0.11-1~deb12u2\n
Package: libc-bin\nStatus: install ok installed\nSource: glibc (2.36-9)\nVersion: 2.36-9+b1\n
Package: old\nStatus: deinstall ok config-files\nVersion: 1\n
Package: linux-image-6.1.0-25-amd64\nStatus: install ok installed\nSource: linux-signed-amd64 (6.1.106+3)\nVersion: 6.1.106-3\n
Package: linux-image-6.1.0-26-amd64\nStatus: install ok installed\nSource: linux-signed-amd64 (6.1.112+1)\nVersion: 6.1.112-1\n
Package: linux-libc-dev\nStatus: install ok installed\nSource: linux\nVersion: 6.1.112-1\n
Package: bash\nStatus: install ok installed\nVersion: 5.2.15-2+b7\n";

    #[test]
    fn debian_by_source_with_the_running_kernel() {
        let list = dpkg(STATUS, Some("6.1.0-25-amd64"));
        assert_eq!(
            list,
            [
                package("openssl", "3.0.11-1~deb12u2", ""),
                package("glibc", "2.36-9", ""),
                package("linux", "6.1.106-3", ""),
                package("bash", "5.2.15-2+b7", ""),
            ]
        );
        assert_eq!(dpkg(STATUS, None).len(), 3, "a container runs no kernel");
        let firmware = "Package: linux-firmware-realtek\nStatus: install ok installed\nVersion: 1.2\n\n\
Package: linux-base\nStatus: install ok installed\nVersion: 4.5\n\n\
Package: linux-generic\nStatus: install ok installed\nSource: linux-meta\nVersion: 6.8\n";
        assert_eq!(
            dpkg(firmware, Some("6.8.0-1015-aws")),
            [
                package("linux-firmware-realtek", "1.2", ""),
                package("linux-base", "4.5", "")
            ]
        );
        let ubuntu = "Package: linux-image-6.8.0-1015-aws\nStatus: install ok installed\nSource: linux-signed-aws\nVersion: 6.8.0-1015.16";
        assert_eq!(
            dpkg(ubuntu, Some("6.8.0-1015-aws")),
            [package("linux-aws", "6.8.0-1015.16", "")]
        );
    }

    #[tokio::test]
    async fn a_newer_kernel_waits() {
        let tree = Tree::new(&[
            ("var/lib/dpkg/status", STATUS),
            ("proc/sys/kernel/osrelease", "6.1.0-25-amd64\n"),
        ]);
        assert_eq!(newer_kernel(&tree.0).await, Some(true));
        tree.write("proc/sys/kernel/osrelease", "6.1.0-26-amd64\n");
        assert_eq!(newer_kernel(&tree.0).await, Some(false));
        tree.write("proc/sys/kernel/osrelease", "6.17.0-own\n");
        assert_eq!(newer_kernel(&tree.0).await, None, "not from a package");
    }

    #[test]
    fn alpine_by_origin() {
        let db = "C:Q1x=\nP:libcrypto3\nV:3.3.1-r0\no:openssl\n\nC:Q1y=\nP:busybox\nV:1.36.1-r29\n";
        assert_eq!(
            apk(db),
            [
                package("openssl", "3.3.1-r0", ""),
                package("busybox", "1.36.1-r29", "")
            ]
        );
    }

    #[test]
    fn red_hat_by_both_names() {
        let list = "openssl-libs\t1:3.0.7-24.el9\topenssl-3.0.7-24.el9.src.rpm\tx86_64\t10\n\
            gpg-pubkey\t0:8d-5a\t(none)\t(none)\t1\n\
            kernel-core\t0:5.14.0-427.el9\tkernel-5.14.0-427.el9.src.rpm\tx86_64\t10\n\
            kernel-core\t0:5.14.0-503.el9\tkernel-5.14.0-503.el9.src.rpm\tx86_64\t20\n\
            bad line\n";
        assert_eq!(
            rpm(list, Some("5.14.0-427.el9.x86_64")),
            [
                package("openssl-libs", "1:3.0.7-24.el9", "openssl"),
                package("openssl", "3.0.7-24.el9", ""),
                package("kernel-core", "0:5.14.0-427.el9", "kernel"),
                package("kernel", "5.14.0-427.el9", ""),
            ]
        );
    }

    #[test]
    fn archives() {
        let mut tar = Vec::new();
        for (name, kind, content) in [("a", b'0', "hello"), ("link", b'2', ""), ("b", b'0', "x")] {
            let mut header = [0u8; 512];
            header[..name.len()].copy_from_slice(name.as_bytes());
            header[124..135].copy_from_slice(format!("{:011o}", content.len()).as_bytes());
            header[156] = kind;
            tar.extend(header);
            tar.extend(content.as_bytes());
            tar.resize(tar.len().next_multiple_of(512), 0);
        }
        let files = untar(&tar);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0], ("a".into(), b"hello".to_vec()));
        assert_eq!(untar(&tar[..514]).len(), 0, "cut short");
        assert!(untar(b"nonsense").is_empty());
    }

    #[test]
    fn releases() {
        let text = "NAME=\"Rocky Linux\"\nID=\"rocky\"\nID_LIKE=\"rhel\"\nVERSION_ID=\"9.4\"";
        assert_eq!(os_release(text), ("rocky".into(), "9.4".into()));
    }
}
