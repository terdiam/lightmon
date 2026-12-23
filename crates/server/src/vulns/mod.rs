//! Known vulnerabilities in what the hosts have installed. Agents send lists of
//! packages; the server gets the advisories and compares. With the source `download`
//! nothing about the hosts leaves the server; with `api` OSV.dev learns the names
//! and versions of the packages, but not whose they are.

mod feeds;
mod matching;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    time::Duration,
};

use lightmon_protocol::state::PackageSet;
use sqlx::{PgPool, Postgres, Transaction, types::Json};
use tokio::time;

pub use feeds::Sources;
use feeds::{Advisory, Client, Download};
use matching::{Ranges, Release, affected, same_stream};

const EVERY: Duration = Duration::from_secs(60);
/// Any numbers, the same on every server.
const LOCK_FETCH: i64 = 0x6c69_6768_7404;
const LOCK_SCAN: i64 = 0x6c69_6768_7405;
const EXPLOITED: &str = "kev";
/// Rows sent to the database at once.
const ROWS: usize = 2_000;

#[derive(Clone)]
pub struct Engine {
    db: PgPool,
    client: Client,
}

/// Runs until the process ends. A large download must not hold up the scans, whose
/// numbers the alert rules look at.
pub async fn run(db: PgPool) {
    let engine = Engine::new(db, Sources::default());
    let every = || {
        let mut timer = time::interval(EVERY);
        timer.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
        timer
    };
    let fetch = async {
        let mut timer = every();
        loop {
            timer.tick().await;
            if let Err(e) = engine.fetch().await {
                tracing::error!("getting vulnerability data: {e}");
            }
        }
    };
    let scan = async {
        let mut timer = every();
        loop {
            timer.tick().await;
            if let Err(e) = engine.scan().await {
                tracing::error!("looking for vulnerabilities: {e}");
            }
        }
    };
    tokio::join!(fetch, scan);
}

type Sets = Vec<(i64, PackageSet)>;

/// What the hosts have; `None` for all of them.
async fn package_sets(db: &PgPool, host: Option<i64>) -> sqlx::Result<Sets> {
    let rows: Vec<(i64, Json<PackageSet>)> = sqlx::query_as(
        "SELECT host_id, data FROM host_state WHERE kind = 'packages' AND ($1 IS NULL OR host_id = $1)
         UNION ALL
         SELECT host_id, jsonb_array_elements(data) FROM host_state
         WHERE kind = 'images' AND ($1 IS NULL OR host_id = $1)",
    )
    .bind(host)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|(id, set)| (id, set.0)).collect())
}

#[derive(sqlx::FromRow)]
struct Feed {
    release: String,
    etag: Option<String>,
    due: bool,
    /// Hosts sent packages since. Not more often than every 10 minutes, as many hosts
    /// send theirs at different times.
    behind: bool,
}

impl Engine {
    pub fn new(db: PgPool, sources: Sources) -> Self {
        Self {
            db,
            client: Client::new(sources),
        }
    }

    /// Brings the advisories of all releases in use up to date, once a day.
    pub async fn fetch(&self) -> sqlx::Result<()> {
        // For as long as it runs; released even if this server stops halfway.
        let mut lock = self.db.begin().await?;
        if !try_lock(&mut lock, LOCK_FETCH).await? {
            return Ok(());
        }
        let (source,): (String,) = sqlx::query_as("SELECT source FROM vuln_settings")
            .fetch_one(&self.db)
            .await?;
        if source == "off" {
            return Ok(());
        }
        let mut wanted: BTreeMap<Release, BTreeSet<(String, String)>> = BTreeMap::new();
        for (_, set) in package_sets(&self.db, None).await? {
            if let Some(release) = Release::of(&set.os, &set.version) {
                let packages = set.packages.into_iter().map(|p| (p.name, p.version));
                wanted.entry(release).or_default().extend(packages);
            }
        }
        let mut names: Vec<String> = wanted.keys().map(|r| r.name.clone()).collect();
        names.push(EXPLOITED.into());
        sqlx::query("DELETE FROM vuln_feeds WHERE release <> ALL($1)")
            .bind(&names)
            .execute(&self.db)
            .await?;
        sqlx::query(
            "INSERT INTO vuln_feeds (release) SELECT unnest($1::text[]) ON CONFLICT DO NOTHING",
        )
        .bind(&names)
        .execute(&self.db)
        .await?;
        // After a failure once an hour, or at once when somebody asks.
        let feeds: Vec<Feed> = sqlx::query_as(
            "SELECT release, etag,
                    tried_at IS NULL OR coalesce(requested_at > tried_at, false)
                    OR (coalesce(fetched_at, '-infinity') < now() - interval '1 day'
                        AND tried_at < now() - interval '1 hour') AS due,
                    coalesce(tried_at < now() - interval '10 minutes', false)
                    AND coalesce(tried_at < (SELECT max(updated_at) FROM host_state
                              WHERE kind IN ('packages', 'images')), false) AS behind
             FROM vuln_feeds, vuln_settings",
        )
        .fetch_all(&self.db)
        .await?;
        let due = |release: &Release| {
            let feed = feeds.iter().find(|f| f.release == release.name);
            feed.is_some_and(|f| f.due || (source == "api" && f.behind))
        };
        if feeds.iter().any(|f| f.release == EXPLOITED && f.due) {
            self.tried(&[EXPLOITED]).await?;
            self.outcome(&[EXPLOITED], self.fetch_exploited().await)
                .await?;
        }
        if source == "api" {
            for (release, packages) in wanted.iter().filter(|(r, _)| due(r)) {
                self.tried(&[&release.name]).await?;
                let done = self.ask(release, packages).await;
                self.outcome(&[&release.name], done).await?;
            }
            return lock.commit().await;
        }
        // One download has all releases of a distribution.
        let distributions: BTreeSet<&str> =
            wanted.keys().filter(|r| due(r)).map(|r| r.feed).collect();
        for distribution in distributions {
            let releases = wanted.keys().filter(|r| r.feed == distribution);
            let releases: Vec<Release> = releases.cloned().collect();
            let names: Vec<&str> = releases.iter().map(|r| r.name.as_str()).collect();
            let mut tags = feeds
                .iter()
                .filter(|f| names.contains(&f.release.as_str()))
                .map(|f| f.etag.as_deref());
            let first = tags.next().flatten();
            let etag = first.filter(|_| tags.all(|t| t == first));
            self.tried(&names).await?;
            let done = self.download(distribution, &releases, etag).await;
            self.outcome(&names, done).await?;
        }
        lock.commit().await
    }

    async fn tried(&self, releases: &[&str]) -> sqlx::Result<()> {
        sqlx::query("UPDATE vuln_feeds SET tried_at = now(), error = '' WHERE release = ANY($1)")
            .bind(releases)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    async fn outcome(&self, releases: &[&str], done: anyhow::Result<()>) -> sqlx::Result<()> {
        let error = done.err().map_or(String::new(), |e| {
            tracing::warn!(?releases, "vulnerability data: {e:#}");
            // The outermost reason, without addresses.
            let network = e.downcast_ref::<openidconnect::reqwest::Error>().is_some();
            if network {
                "cannot be reached".into()
            } else {
                e.to_string()
            }
        });
        sqlx::query(
            "UPDATE vuln_feeds SET error = $2,
                 fetched_at = CASE WHEN $2 = '' THEN now() ELSE fetched_at END
             WHERE release = ANY($1)",
        )
        .bind(releases)
        .bind(&error)
        .execute(&self.db)
        .await?;
        Ok(())
    }

    async fn download(
        &self,
        distribution: &str,
        releases: &[Release],
        etag: Option<&str>,
    ) -> anyhow::Result<()> {
        // Every distribution publishes something in two months.
        let (oldest,): (String,) =
            sqlx::query_as("SELECT to_char(now() - interval '60 days', 'YYYY-MM-DD')")
                .fetch_one(&self.db)
                .await?;
        let done = self
            .client
            .download(distribution, releases.to_vec(), etag, oldest)
            .await?;
        let Download::New { etag, advisories } = done else {
            return Ok(());
        };
        let mut tx = self.db.begin().await?;
        for (release, advisories) in releases.iter().zip(&advisories) {
            sqlx::query("DELETE FROM advisories WHERE release = $1")
                .bind(&release.name)
                .execute(&mut *tx)
                .await?;
            store(&mut tx, release, advisories).await?;
            count(&mut tx, release, etag.as_deref()).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn ask(
        &self,
        release: &Release,
        packages: &BTreeSet<(String, String)>,
    ) -> anyhow::Result<()> {
        let known: Vec<(String, String)> =
            sqlx::query_as("SELECT id, modified FROM advisories WHERE release = $1")
                .bind(&release.name)
                .fetch_all(&self.db)
                .await?;
        let known: HashMap<String, String> = known.into_iter().collect();
        let (ids, changed) = self.client.ask(release, packages, &known).await?;
        let ids: Vec<String> = ids.into_iter().collect();
        let again: Vec<&str> = changed.iter().map(|a| a.id.as_str()).collect();
        let mut tx = self.db.begin().await?;
        sqlx::query(
            "DELETE FROM advisories WHERE release = $1 AND (id <> ALL($2) OR id = ANY($3))",
        )
        .bind(&release.name)
        .bind(&ids)
        .bind(&again)
        .execute(&mut *tx)
        .await?;
        store(&mut tx, release, &changed).await?;
        count(&mut tx, release, None).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn fetch_exploited(&self) -> anyhow::Result<()> {
        let list = self.client.exploited().await?.vulnerabilities;
        anyhow::ensure!(!list.is_empty(), "an empty list");
        let cves: Vec<&str> = list.iter().map(|v| v.cve.as_str()).collect();
        let added: Vec<&str> = list.iter().map(|v| v.date_added.as_str()).collect();
        let ransomware: Vec<bool> = list
            .iter()
            .map(|v| v.known_ransomware_campaign_use == "Known")
            .collect();
        let mut tx = self.db.begin().await?;
        sqlx::query("DELETE FROM exploited")
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO exploited (cve, added, ransomware)
             SELECT * FROM UNNEST($1::text[], $2::text[]::date[], $3::bool[]) ON CONFLICT DO NOTHING",
        )
        .bind(&cves)
        .bind(&added)
        .bind(&ransomware)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE vuln_feeds SET advisories = $1 WHERE release = $2")
            .bind(list.len() as i32)
            .bind(EXPLOITED)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Compares every host whose packages or advisories changed, then writes the
    /// numbers of all hosts for charts and alert rules.
    pub async fn scan(&self) -> sqlx::Result<()> {
        let mut lock = self.db.begin().await?;
        if !try_lock(&mut lock, LOCK_SCAN).await? {
            return Ok(());
        }
        let (source,): (String,) = sqlx::query_as("SELECT source FROM vuln_settings")
            .fetch_one(&self.db)
            .await?;
        if source == "off" {
            sqlx::query("DELETE FROM findings")
                .execute(&self.db)
                .await?;
            sqlx::query("DELETE FROM host_scans")
                .execute(&self.db)
                .await?;
            return Ok(());
        }
        let due: Vec<(i64,)> = sqlx::query_as(
            "SELECT h.host_id FROM host_state h LEFT JOIN host_scans s ON s.host_id = h.host_id
             WHERE h.kind IN ('packages', 'images')
             GROUP BY h.host_id, s.scanned_at
             HAVING s.scanned_at IS NULL OR max(h.updated_at) > s.scanned_at
                 OR (SELECT max(fetched_at) FROM vuln_feeds) > s.scanned_at",
        )
        .fetch_all(&self.db)
        .await?;
        let feeds: Vec<(String,)> =
            sqlx::query_as("SELECT release FROM vuln_feeds WHERE fetched_at IS NOT NULL")
                .fetch_all(&self.db)
                .await?;
        let ready: BTreeSet<String> = feeds.into_iter().map(|f| f.0).collect();
        for (host,) in due {
            self.scan_host(host, &ready).await?;
        }
        for sql in NUMBERS {
            sqlx::query(sql).execute(&self.db).await?;
        }
        lock.commit().await
    }

    async fn scan_host(&self, host: i64, ready: &BTreeSet<String>) -> sqlx::Result<()> {
        // Before reading: what arrives meanwhile counts as new.
        let mut tx = self.db.begin().await?;
        let mut found = Vec::new();
        let mut problem = String::new();
        for (_, set) in package_sets(&self.db, Some(host)).await? {
            let Some(release) = Release::of(&set.os, &set.version) else {
                if set.image.is_empty() {
                    problem = format!("There is no CVE data for {} {}.", set.os, set.version);
                }
                continue;
            };
            if set.image.is_empty() && set.packages.is_empty() {
                problem = "The agent cannot read the list of packages.".into();
            }
            if !ready.contains(&release.name) {
                // Better no result than one that looks clean.
                if set.image.is_empty() {
                    return Ok(());
                }
                continue;
            }
            found.extend(self.compare(&release, &set).await?);
        }
        let column = |get: fn(&Finding) -> &str| found.iter().map(get).collect::<Vec<_>>();
        sqlx::query(
            "INSERT INTO findings (host_id, image, release, advisory, package, installed, fixed, severity, exploited)
             SELECT $1, f.image, f.release, f.id, f.package, f.installed, nullif(f.fixed, ''), a.severity,
                    EXISTS (SELECT 1 FROM exploited e WHERE e.cve = ANY(a.cves))
             FROM UNNEST($2::text[], $3::text[], $4::text[], $5::text[], $6::text[], $7::text[])
                  AS f(image, release, id, package, installed, fixed)
             JOIN advisories a ON a.release = f.release AND a.id = f.id
             ON CONFLICT (host_id, image, advisory, package) DO UPDATE
             SET release = excluded.release, installed = excluded.installed, fixed = excluded.fixed,
                 severity = excluded.severity, exploited = excluded.exploited, seen_at = now()",
        )
        .bind(host)
        .bind(column(|f| &f.image))
        .bind(column(|f| &f.release))
        .bind(column(|f| &f.id))
        .bind(column(|f| &f.package))
        .bind(column(|f| &f.installed))
        .bind(column(|f| &f.fixed))
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM findings WHERE host_id = $1 AND seen_at < now()")
            .bind(host)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO host_scans (host_id, problem) VALUES ($1, $2)
             ON CONFLICT (host_id) DO UPDATE SET scanned_at = now(), problem = excluded.problem",
        )
        .bind(host)
        .bind(&problem)
        .execute(&mut *tx)
        .await?;
        tx.commit().await
    }

    async fn compare(&self, release: &Release, set: &PackageSet) -> sqlx::Result<Vec<Finding>> {
        let mut versions: HashMap<&str, Vec<&lightmon_protocol::state::Package>> = HashMap::new();
        for package in &set.packages {
            versions.entry(&package.name).or_default().push(package);
        }
        let names: Vec<&str> = versions.keys().copied().collect();
        let rows: Vec<(String, String, String, Json<Ranges>)> = sqlx::query_as(
            "SELECT id, package, stream, ranges FROM advisory_packages
             WHERE release = $1 AND package = ANY($2) ORDER BY id, package",
        )
        .bind(&release.name)
        .bind(&names)
        .fetch_all(&self.db)
        .await?;
        let scheme = release.scheme();
        let installed = |name: &str| Some(versions.get(name)?.first()?.version.as_str());
        // One line per advisory and source package, however many parts it was split into.
        let mut found: BTreeMap<(String, String), Finding> = BTreeMap::new();
        for (id, name, stream, Json(ranges)) in rows {
            for package in versions.get(name.as_str()).into_iter().flatten() {
                let Some(fixed) = affected(scheme, &ranges, &package.version) else {
                    continue;
                };
                if !same_stream(&stream, &ranges, &package.version, installed) {
                    continue;
                }
                let source = if package.source.is_empty() {
                    &package.name
                } else {
                    &package.source
                };
                found
                    .entry((id.clone(), source.clone()))
                    .or_insert_with(|| Finding {
                        image: set.image.clone(),
                        release: release.name.clone(),
                        id: id.clone(),
                        package: source.clone(),
                        installed: package.version.clone(),
                        fixed: fixed.unwrap_or_default(),
                    });
            }
        }
        Ok(found.into_values().collect())
    }
}

struct Finding {
    image: String,
    release: String,
    id: String,
    package: String,
    installed: String,
    fixed: String,
}

/// Only of hosts that were compared: no number is better than a wrong zero. Without an
/// update there is nothing to do yet, unless it is used in attacks.
const NUMBERS: [&str; 2] = [
    "INSERT INTO series (host_id, name, labels)
     SELECT host_id, name, '{}' FROM host_scans, UNNEST(ARRAY['vulnerabilities_exploited',
         'vulnerabilities_critical', 'vulnerabilities_high']) AS name
     WHERE problem = '' ON CONFLICT DO NOTHING",
    "INSERT INTO samples (time, series_id, value)
     SELECT now(), s.id, count(f.host_id) FILTER (WHERE CASE s.name
                WHEN 'vulnerabilities_exploited' THEN f.exploited
                WHEN 'vulnerabilities_critical' THEN f.severity = 4 AND f.fixed IS NOT NULL
                ELSE f.severity = 3 AND f.fixed IS NOT NULL END)
     FROM host_scans h
     JOIN series s ON s.host_id = h.host_id AND s.labels = '{}' AND s.name IN
         ('vulnerabilities_exploited', 'vulnerabilities_critical', 'vulnerabilities_high')
     LEFT JOIN findings f ON f.host_id = h.host_id
     WHERE h.problem = '' GROUP BY s.id ON CONFLICT DO NOTHING",
];

async fn try_lock(tx: &mut Transaction<'_, Postgres>, lock: i64) -> sqlx::Result<bool> {
    let (mine,): (bool,) = sqlx::query_as("SELECT pg_try_advisory_xact_lock($1)")
        .bind(lock)
        .fetch_one(&mut **tx)
        .await?;
    Ok(mine)
}

async fn store(
    tx: &mut Transaction<'_, Postgres>,
    release: &Release,
    advisories: &[Advisory],
) -> anyhow::Result<()> {
    for some in advisories.chunks(ROWS) {
        let cves: Vec<String> = some.iter().map(|a| a.cves.join(" ")).collect();
        sqlx::query(
            "INSERT INTO advisories (release, id, cves, summary, severity, score, published, modified)
             SELECT $1, id, array_remove(string_to_array(cves, ' '), ''), summary, severity, score,
                    published::timestamptz, modified
             FROM UNNEST($2::text[], $3::text[], $4::text[], $5::int2[], $6::float8[], $7::text[], $8::text[])
                  AS a(id, cves, summary, severity, score, published, modified)
             ON CONFLICT DO NOTHING",
        )
        .bind(&release.name)
        .bind(some.iter().map(|a| a.id.as_str()).collect::<Vec<_>>())
        .bind(&cves)
        .bind(some.iter().map(|a| a.summary.as_str()).collect::<Vec<_>>())
        .bind(some.iter().map(|a| a.severity).collect::<Vec<_>>())
        .bind(some.iter().map(|a| a.score).collect::<Vec<_>>())
        .bind(some.iter().map(|a| a.published.as_deref()).collect::<Vec<_>>())
        .bind(some.iter().map(|a| a.modified.as_str()).collect::<Vec<_>>())
        .execute(&mut **tx)
        .await?;
        let parts: Vec<(&Advisory, &String, String)> = some
            .iter()
            .flat_map(|a| {
                a.packages
                    .iter()
                    .map(move |(name, ranges)| (a, name, ranges))
            })
            .map(|(a, name, ranges)| Ok((a, name, serde_json::to_string(ranges)?)))
            .collect::<serde_json::Result<_>>()?;
        sqlx::query(
            "INSERT INTO advisory_packages (release, id, package, stream, ranges)
             SELECT $1, id, package, stream, ranges::jsonb
             FROM UNNEST($2::text[], $3::text[], $4::text[], $5::text[]) AS p(id, package, stream, ranges)
             ON CONFLICT DO NOTHING",
        )
        .bind(&release.name)
        .bind(parts.iter().map(|p| p.0.id.as_str()).collect::<Vec<_>>())
        .bind(parts.iter().map(|p| p.1.as_str()).collect::<Vec<_>>())
        .bind(parts.iter().map(|p| p.0.stream.as_str()).collect::<Vec<_>>())
        .bind(parts.iter().map(|p| p.2.as_str()).collect::<Vec<_>>())
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

async fn count(
    tx: &mut Transaction<'_, Postgres>,
    release: &Release,
    etag: Option<&str>,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE vuln_feeds SET etag = $2,
             advisories = (SELECT count(*) FROM advisories WHERE release = $1)
         WHERE release = $1",
    )
    .bind(&release.name)
    .bind(etag)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
