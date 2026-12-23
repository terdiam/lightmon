//! Gets advisories from OSV.dev and the list of exploited vulnerabilities from CISA.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::File,
    io::{Read, Write},
    time::Duration,
};

use anyhow::{Context, bail};
use lightmon_protocol::version::Scheme;
use openidconnect::reqwest::{self, StatusCode, Url};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::json;
use tokio::task::JoinSet;

use super::matching::{Event, Ranges, Release};

const MAX_DOWNLOAD: u64 = 2 * 1024 * 1024 * 1024;
const MAX_RECORD: u64 = 32 * 1024 * 1024;
const MAX_ANSWER: usize = 64 * 1024 * 1024;
const AT_ONCE: usize = 16;

/// Where the data comes from; tests put their own here.
#[derive(Clone)]
pub struct Sources {
    /// Addresses of the same files, tried in this order; `{}` is the distribution.
    pub downloads: Vec<String>,
    pub api: String,
    pub exploited: String,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            // Some networks have a Google cache that never delivers whole large files, so the
            // second one takes another way to the same bucket.
            downloads: vec![
                "https://osv-vulnerabilities.storage.googleapis.com/{}/all.zip".into(),
                "https://www.googleapis.com/storage/v1/b/osv-vulnerabilities/o/{}%2Fall.zip?alt=media".into(),
            ],
            api: "https://api.osv.dev".into(),
            exploited:
                "https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json"
                    .into(),
        }
    }
}

/// One advisory, as far as it is about one release.
#[derive(Debug, PartialEq)]
pub struct Advisory {
    pub id: String,
    pub modified: String,
    pub published: Option<String>,
    pub cves: Vec<String>,
    pub summary: String,
    pub severity: i16,
    pub score: Option<f64>,
    pub stream: String,
    pub packages: BTreeMap<String, Ranges>,
}

#[derive(Deserialize)]
struct Record {
    id: String,
    modified: String,
    published: Option<String>,
    withdrawn: Option<String>,
    #[serde(default)]
    upstream: Vec<String>,
    #[serde(default)]
    related: Vec<String>,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    details: String,
    #[serde(default)]
    affected: Vec<Affected>,
    #[serde(default)]
    severity: Vec<Severity>,
}

#[derive(Deserialize)]
struct Affected {
    package: Option<PackageName>,
    #[serde(default)]
    ranges: Vec<Range>,
    #[serde(default)]
    ecosystem_specific: Option<Specific>,
}

#[derive(Deserialize)]
struct PackageName {
    name: String,
    ecosystem: String,
}

#[derive(Deserialize, Default)]
struct Specific {
    #[serde(default)]
    urgency: Option<String>,
    #[serde(default)]
    ubuntu_priority: Option<String>,
}

#[derive(Deserialize)]
struct Range {
    #[serde(rename = "type")]
    kind: String,
    events: Vec<HashMap<String, String>>,
}

#[derive(Deserialize)]
struct Severity {
    score: String,
}

/// Debian and Ubuntu also publish notices that repeat what the entry of each
/// vulnerability says; AlmaLinux lists updates that have nothing to do with security.
fn wanted(id: &str) -> bool {
    let kinds = ["DEBIAN-", "UBUNTU-", "ALPINE-", "RLSA-", "ALSA-", "RHSA-"];
    id.len() <= 80 && kinds.iter().any(|k| id.starts_with(k))
}

fn short(text: &str, max: usize) -> String {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean = words.chars().filter(|c| !c.is_control());
    let mut cut: String = clean.clone().take(max).collect();
    if clean.count() > max {
        cut.push('…');
    }
    cut
}

fn rank(word: &str) -> i16 {
    match word.trim_end_matches(':').to_ascii_lowercase().as_str() {
        "critical" => 4,
        "high" | "important" => 3,
        "medium" | "moderate" => 2,
        "low" | "negligible" => 1,
        _ => 0,
    }
}

/// `None` when it says nothing about packages of this release.
fn advisory(record: &Record, release: &Release) -> Option<Advisory> {
    if !wanted(&record.id) || record.withdrawn.is_some() {
        return None;
    }
    let mut packages: BTreeMap<String, Ranges> = BTreeMap::new();
    let mut severity = 0;
    for affected in &record.affected {
        let Some(package) = affected
            .package
            .as_ref()
            .filter(|p| release.covers(&p.ecosystem))
        else {
            continue;
        };
        let none = Specific::default();
        let specific = affected.ecosystem_specific.as_ref().unwrap_or(&none);
        // Debian's word for a bug that is no risk in practice.
        if specific.urgency.as_deref() == Some("unimportant") || package.name.contains('\0') {
            continue;
        }
        severity = severity.max(rank(
            specific.ubuntu_priority.as_deref().unwrap_or_default(),
        ));
        let ranges = packages.entry(package.name.clone()).or_default();
        for range in affected.ranges.iter().filter(|r| r.kind == "ECOSYSTEM") {
            let events: Vec<Event> = range
                .events
                .iter()
                .flatten()
                .filter(|(_, version)| !version.contains('\0'))
                .filter_map(|(kind, version)| match kind.as_str() {
                    "introduced" => Some(Event::Introduced(version.clone())),
                    "fixed" => Some(Event::Fixed(version.clone())),
                    "last_affected" => Some(Event::LastAffected(version.clone())),
                    _ => None,
                })
                .collect();
            if !ranges.contains(&events) {
                ranges.push(events);
            }
        }
    }
    packages.retain(|_, ranges| !ranges.is_empty());
    if packages.is_empty() {
        return None;
    }

    let scores = record.severity.iter();
    let scores = scores.filter_map(|s| Some(s.score.parse::<cvss::Cvss>().ok()?.score()));
    let score = scores.reduce(f64::max).filter(|s| *s > 0.0);
    let mut stream = String::new();
    if release.scheme() == Scheme::Rpm {
        severity = severity.max(rank(record.summary.split(' ').next().unwrap_or_default()));
        let module = record.summary.split(' ').find(|w| {
            let parts = w.split_once(':');
            parts.is_some_and(|(name, stream)| !name.is_empty() && !stream.is_empty())
        });
        stream = short(module.unwrap_or_default(), 100);
    }
    if severity == 0 {
        severity = score.map_or(0, |s| match s {
            9.0.. => 4,
            7.0.. => 3,
            4.0.. => 2,
            _ => 1,
        });
    }
    let own = record.id.find("CVE-").map(|at| record.id[at..].to_string());
    let others = [&record.upstream, &record.related, &record.aliases];
    let cves: BTreeSet<String> = others
        .into_iter()
        .flatten()
        .cloned()
        .chain(own)
        .filter(|c| {
            let fine = |b: u8| b.is_ascii_digit() || b == b'-';
            let number = c.strip_prefix("CVE-");
            number.is_some_and(|n| n.len() <= 20 && n.bytes().all(fine))
        })
        .collect();
    let text = if record.summary.is_empty() {
        &record.details
    } else {
        &record.summary
    };
    let time = |t: &String| (t.len() <= 40).then(|| t.clone());
    Some(Advisory {
        summary: short(text, 400),
        id: record.id.clone(),
        modified: time(&record.modified).unwrap_or_default(),
        published: record.published.as_ref().and_then(time),
        cves: cves.into_iter().collect(),
        severity,
        score,
        stream,
        packages,
    })
}

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    sources: Sources,
}

pub enum Download {
    Unchanged,
    New {
        etag: Option<String>,
        /// In the order of the releases asked for.
        advisories: Vec<Vec<Advisory>>,
    },
}

#[derive(Deserialize)]
pub struct Exploited {
    pub vulnerabilities: Vec<ExploitedOne>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExploitedOne {
    #[serde(rename = "cveID")]
    pub cve: String,
    pub date_added: String,
    #[serde(default)]
    pub known_ransomware_campaign_use: String,
}

#[derive(Deserialize)]
struct Answers {
    results: Vec<Answer>,
}

#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    vulns: Vec<Known>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct Known {
    id: String,
    modified: String,
}

impl Client {
    pub fn new(sources: Sources) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            // Between two pieces: a large download may take long as a whole.
            .read_timeout(Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("lightmon")
            .build()
            .expect("fixed client settings");
        Self { http, sources }
    }

    /// All advisories of a distribution, sorted by release. Refused when nothing in it
    /// changed since `oldest`, a time as in `2026-01-31`.
    pub async fn download(
        &self,
        feed: &str,
        releases: Vec<Release>,
        etag: Option<&str>,
        oldest: String,
    ) -> anyhow::Result<Download> {
        let mut result = Err(anyhow::anyhow!("no address to load from"));
        for address in &self.sources.downloads {
            let url = address.replace("{}", &feed.replace(' ', "%20"));
            result = self.fetch(&url, etag).await;
            match &result {
                Ok(_) => break,
                Err(e) => tracing::info!("{url}: {e:#}"),
            }
        }
        let Some((etag, file)) = result? else {
            return Ok(Download::Unchanged);
        };
        let advisories =
            tokio::task::spawn_blocking(move || unpack(file, &releases, &oldest)).await??;
        Ok(Download::New { etag, advisories })
    }

    /// `None` when the file is still the one with this `etag`.
    async fn fetch(
        &self,
        url: &str,
        etag: Option<&str>,
    ) -> anyhow::Result<Option<(Option<String>, File)>> {
        let mut request = self.http.get(url);
        if let Some(etag) = etag {
            request = request.header("if-none-match", etag);
        }
        let mut response = request.send().await?;
        if response.status() == StatusCode::NOT_MODIFIED {
            return Ok(None);
        }
        if !response.status().is_success() {
            bail!("answered {}", response.status());
        }
        let etag = response.headers().get("etag");
        let etag = etag.and_then(|e| Some(e.to_str().ok()?.to_string()));
        let mut file = tempfile::tempfile().context("no room for a temporary file")?;
        let mut size = 0;
        while let Some(part) = response.chunk().await? {
            size += part.len() as u64;
            if size > MAX_DOWNLOAD {
                bail!("larger than expected");
            }
            file.write_all(&part).context("no room for the download")?;
        }
        Ok(Some((etag, file)))
    }

    /// Asks about each package. Returns the ids that apply and the advisories that are
    /// new, or changed since `known` (id to time of change).
    pub async fn ask(
        &self,
        release: &Release,
        packages: &BTreeSet<(String, String)>,
        known: &HashMap<String, String>,
    ) -> anyhow::Result<(BTreeSet<String>, Vec<Advisory>)> {
        // The API knows Red Hat's releases only by repository.
        let ecosystem = if release.feed == "Red Hat" {
            release.feed
        } else {
            release.name.as_str()
        };
        let mut queries: Vec<serde_json::Value> = packages
            .iter()
            .map(|(name, version)| {
                json!({ "package": { "name": name, "ecosystem": ecosystem }, "version": version })
            })
            .collect();
        let mut found: BTreeMap<String, String> = BTreeMap::new();
        // The second round and later are for answers that came in pages.
        for _ in 0..50 {
            let mut more = Vec::new();
            for some in queries.chunks(500) {
                let url = format!("{}/v1/querybatch", self.sources.api);
                let body = json!({ "queries": some }).to_string();
                let request = self
                    .http
                    .post(url)
                    .header("content-type", "application/json");
                let answers: Answers = self.json(request.body(body)).await?;
                for (query, answer) in some.iter().zip(answers.results) {
                    let vulns = answer.vulns.into_iter().filter(|v| wanted(&v.id));
                    found.extend(vulns.map(|v| (v.id, v.modified)));
                    if let Some(token) = answer.next_page_token {
                        let mut query = query.clone();
                        query["page_token"] = token.into();
                        more.push(query);
                    }
                }
            }
            queries = more;
            if queries.is_empty() {
                break;
            }
        }

        let ids: BTreeSet<String> = found.keys().cloned().collect();
        let mut due = found
            .into_iter()
            .filter(|(id, modified)| known.get(id) != Some(modified));
        let mut running = JoinSet::new();
        let mut advisories = Vec::new();
        loop {
            while running.len() < AT_ONCE
                && let Some((id, _)) = due.next()
            {
                let client = self.clone();
                running.spawn(async move {
                    let mut url = Url::parse(&client.sources.api)?;
                    let mut path = url.path_segments_mut().ok().context("not a web address")?;
                    path.pop_if_empty().extend(["v1", "vulns", &id]);
                    drop(path);
                    client.json::<Record>(client.http.get(url)).await
                });
            }
            let Some(done) = running.join_next().await else {
                break;
            };
            advisories.extend(advisory(&done??, release));
        }
        Ok((ids, advisories))
    }

    pub async fn exploited(&self) -> anyhow::Result<Exploited> {
        self.json(self.http.get(&self.sources.exploited)).await
    }

    async fn json<T: DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
    ) -> anyhow::Result<T> {
        let mut response = request.send().await?;
        if !response.status().is_success() {
            bail!("answered {}", response.status());
        }
        let mut body = Vec::new();
        while let Some(part) = response.chunk().await? {
            body.extend_from_slice(&part);
            if body.len() > MAX_ANSWER {
                bail!("larger than expected");
            }
        }
        serde_json::from_slice(&body).context("an answer that is not understood")
    }
}

fn unpack(file: File, releases: &[Release], oldest: &str) -> anyhow::Result<Vec<Vec<Advisory>>> {
    let mut zip = zip::ZipArchive::new(file).context("not a zip file")?;
    let mut advisories: Vec<Vec<Advisory>> = releases.iter().map(|_| Vec::new()).collect();
    let mut newest = String::new();
    let mut text = Vec::new();
    for i in 0..zip.len() {
        let entry = zip.by_index(i)?;
        if !entry.name().is_ok_and(|n| wanted(&n)) {
            continue;
        }
        text.clear();
        // Read no further than allowed, whatever the archive says about sizes.
        entry.take(MAX_RECORD).read_to_end(&mut text)?;
        // One odd record is no reason to go without the others.
        if let Ok(record) = serde_json::from_slice::<Record>(&text) {
            for (release, list) in releases.iter().zip(&mut advisories) {
                list.extend(advisory(&record, release));
            }
            newest = newest.max(record.modified);
        }
    }
    // Old data would make everything look safe.
    if newest.as_str() < oldest {
        bail!("the download is out of date");
    }

    Ok(advisories)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(json: serde_json::Value, os: &str, version: &str) -> Option<Advisory> {
        let release = Release::of(os, version).unwrap();
        advisory(&serde_json::from_value(json).unwrap(), &release)
    }

    #[test]
    fn a_debian_record() {
        let record = |urgency: &str| {
            json!({
                "id": "DEBIAN-CVE-2024-1", "modified": "2026-01-01T00:00:00Z", "upstream": ["CVE-2024-1", "GHSA-x"],
                "details": "A   bug\nin it.",
                "severity": [{"type": "CVSS_V3", "score": "CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H"}],
                "affected": [
                    {"package": {"name": "openssl", "ecosystem": "Debian:12"}, "ecosystem_specific": {"urgency": urgency},
                     "ranges": [{"type": "ECOSYSTEM", "events": [{"introduced": "0"}, {"fixed": "3.0.1-1"}]}]},
                    {"package": {"name": "openssl", "ecosystem": "Debian:11"},
                     "ranges": [{"type": "ECOSYSTEM", "events": [{"introduced": "0"}]}]},
                    {"ranges": []}
                ]
            })
        };
        let found = read(record("not yet assigned"), "debian", "12").unwrap();
        assert_eq!((found.severity, found.score), (4, Some(9.8)));
        assert_eq!(found.cves, ["CVE-2024-1"]);
        assert_eq!(found.summary, "A bug in it.");
        let range = vec![
            Event::Introduced("0".into()),
            Event::Fixed("3.0.1-1".into()),
        ];
        assert_eq!(found.packages["openssl"], [range]);
        assert_eq!(read(record("unimportant"), "debian", "12"), None);
        assert_eq!(read(record(""), "debian", "13"), None);
        let mut gone = record("");
        gone["withdrawn"] = json!("2026-01-02T00:00:00Z");
        assert_eq!(read(gone, "debian", "12"), None);
        let mut notice = record("");
        notice["id"] = json!("DSA-1-1");
        assert_eq!(read(notice, "debian", "12"), None);
    }

    #[test]
    fn the_word_of_the_distribution_counts_first() {
        let affected = |ecosystem: &str, more: serde_json::Value| {
            json!([{"package": {"name": "nodejs", "ecosystem": ecosystem}, "ecosystem_specific": more,
                "ranges": [{"type": "ECOSYSTEM", "events": [{"introduced": "0"}]}]}])
        };
        let high =
            json!([{"type": "CVSS_V3", "score": "CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H"}]);
        let ubuntu = json!({"id": "UBUNTU-CVE-2024-2", "modified": "", "severity": high,
            "affected": affected("Ubuntu:24.04:LTS", json!({"ubuntu_priority": "low"}))});
        let found = read(ubuntu, "ubuntu", "24.04").unwrap();
        assert_eq!((found.severity, found.cves[0].as_str()), (1, "CVE-2024-2"));
        let rocky = json!({"id": "RLSA-2024:1", "modified": "", "related": ["CVE-2024-3"],
            "summary": "Important: nodejs:20 security update", "affected": affected("Rocky Linux:9", json!(null))});
        let found = read(rocky, "rocky", "9.4").unwrap();
        assert_eq!((found.severity, found.stream.as_str()), (3, "nodejs:20"));
    }

    #[test]
    fn a_download_that_is_none() {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(b"<html>").unwrap();
        let releases = [Release::of("debian", "12").unwrap()];
        assert!(unpack(file, &releases, "2026").is_err());

        let mut zip = zip::ZipWriter::new(tempfile::tempfile().unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("DEBIAN-CVE-2024-1.json", options).unwrap();
        let record = json!({"id": "DEBIAN-CVE-2024-1", "modified": "2024-10-04T00:00:00Z"});
        zip.write_all(record.to_string().as_bytes()).unwrap();
        let file = zip.finish().unwrap();
        let old = unpack(file.try_clone().unwrap(), &releases, "2024-08-05");
        assert!(old.is_ok());
        assert!(unpack(file, &releases, "2026-10-24").is_err(), "abandoned");
    }
}
