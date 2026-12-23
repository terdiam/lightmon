//! Log lines from the journal, from files and from containers. Secrets are blanked
//! here, before anything is stored or sent.

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::LazyLock,
    time::{Duration, Instant, SystemTime},
};

use lightmon_protocol::LogLine;
use regex::Regex;
use serde_json::Value;

use super::{Batch, Root, Source, clip, containers::Engine, run};
use crate::{redact::redact, settings::Settings};

const EVERY: Duration = Duration::from_secs(10);
/// Of one source in one reading. More would be a flood, not information.
const MAX_LINES: usize = 500;
/// Of one reading, before compression.
const MAX_BYTES: usize = 1024 * 1024;
const MAX_MESSAGE: usize = 4 * 1024;
/// Read from one file in one reading; a file further behind loses the middle.
const MAX_READ: u64 = 4 * 1024 * 1024;

const ERROR: u8 = 3;
const WARNING: u8 = 4;
const INFO: u8 = 6;
const DEBUG: u8 = 7;

const FILES: [&str; 6] = [
    "/var/log/nginx/*.log",
    "/var/log/apache2/*.log",
    "/var/log/httpd/*_log",
    "/var/log/caddy/*.log",
    "/var/log/php*-fpm.log",
    "/var/log/php-fpm/*.log",
];

pub fn now_ms() -> i64 {
    let now = SystemTime::UNIX_EPOCH.elapsed();
    now.map_or(0, |d| d.as_millis() as i64)
}

/// Takes lines in, blanks secrets, keeps to the limits and counts.
struct Intake {
    /// `journal`, `files` or `containers`.
    from: &'static str,
    level: i16,
    /// Sources in the middle of a private key, line by line.
    in_key: HashMap<String, bool>,
}

struct Reading<'a> {
    intake: &'a mut Intake,
    out: &'a mut Batch,
    lines: HashMap<String, usize>,
    bytes: usize,
    left_out: usize,
    errors: usize,
    warnings: usize,
}

impl Intake {
    fn new(from: &'static str, settings: &Settings) -> Self {
        Self {
            from,
            level: settings.log_level as i16,
            in_key: HashMap::new(),
        }
    }

    fn off(&self) -> bool {
        self.level < 0
    }

    fn start<'a>(&'a mut self, out: &'a mut Batch) -> Reading<'a> {
        Reading {
            intake: self,
            out,
            lines: HashMap::new(),
            bytes: 0,
            left_out: 0,
            errors: 0,
            warnings: 0,
        }
    }
}

impl Reading<'_> {
    fn add(&mut self, t_ms: i64, source: &str, level: u8, message: &str) {
        let source = clip(source, 200);
        let begins = message.contains("-----BEGIN") && message.contains("PRIVATE KEY-----");
        let ends = message.contains("-----END");
        let inside = self.intake.in_key.insert(source.clone(), false) == Some(true);
        if (inside || begins) && !ends {
            self.intake.in_key.insert(source.clone(), true);
        }
        let message = if inside {
            return;
        } else {
            clean(message)
        };
        if message.is_empty() {
            return;
        }
        self.errors += usize::from(level <= ERROR);
        self.warnings += usize::from(level == WARNING);
        if i16::from(level) > self.intake.level {
            return;
        }
        let lines = self.lines.entry(source.clone()).or_default();
        if *lines >= MAX_LINES || self.bytes + message.len() > MAX_BYTES {
            self.left_out += 1;
            return;
        }
        *lines += 1;
        self.bytes += message.len();
        self.out.logs.push(LogLine {
            t_ms,
            source,
            level,
            message,
        });
    }

    fn finish(self) {
        let from = self.intake.from;
        let minutes = self.out.seconds.max(1.0) / 60.0;
        for (name, count) in [
            ("log_errors_per_minute", self.errors),
            ("log_warnings_per_minute", self.warnings),
        ] {
            let rate = count as f64 / minutes;
            self.out.push_labeled(name, "from", from, rate);
        }
        if self.left_out > 0 {
            let message = format!(
                "{} lines of {from} left out: too many at once",
                self.left_out
            );
            self.out.logs.push(LogLine {
                t_ms: now_ms(),
                source: "lightmon".into(),
                level: WARNING,
                message,
            });
        }
    }
}

/// Without colours and control characters, secrets blanked, cut to size.
pub fn clean(message: &str) -> String {
    static COLOUR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("\x1b\\[[0-9;?]*[A-Za-z]").expect("fixed pattern"));
    // Cut a very long line first: the rules below should not have to read it all.
    let mut end = message.len().min(4 * MAX_MESSAGE);
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    let text = COLOUR.replace_all(message[..end].trim_end(), "");
    let text: String = text
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect();
    let mut text = redact(&text);
    let mut end = text.len().min(MAX_MESSAGE);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text
}

/// Files and containers seldom say how important a line is; the words in it do.
fn guess(line: &str) -> u8 {
    static WORDS: LazyLock<Regex> = LazyLock::new(|| {
        let words = r"(?i)\b(?:(emerg|alert|crit|critical|fatal|panic|error|err|exception|segfault)|(warn|warning)|(debug|trace))\b";
        Regex::new(words).expect("fixed pattern")
    });
    if let Some(level) = stated(line) {
        return level;
    }
    // The level comes early in a line; later words are the story.
    let mut end = line.len().min(120);
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    match WORDS.captures(&line[..end]) {
        Some(found) if found.get(1).is_some() => ERROR,
        Some(found) if found.get(2).is_some() => WARNING,
        Some(_) => DEBUG,
        None => INFO,
    }
}

/// The level a program writes itself, as `level=warn` or `"level":"error"`.
fn stated(line: &str) -> Option<u8> {
    static LEVEL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)\blevel"?\s*[=:]\s*"?([a-z]+)"#).expect("fixed pattern")
    });
    let word = LEVEL.captures(line)?.get(1)?.as_str().to_ascii_lowercase();
    match word.as_str() {
        "emerg" | "alert" | "crit" | "critical" | "fatal" | "panic" | "dpanic" | "error"
        | "err" => Some(ERROR),
        "warn" | "warning" => Some(WARNING),
        "info" | "notice" => Some(INFO),
        "debug" | "trace" => Some(DEBUG),
        _ => None,
    }
}

/// What survives a restart of the agent.
pub fn load<T: serde::de::DeserializeOwned + Default>(path: &Path) -> T {
    let saved = fs::read(path).ok();
    saved
        .and_then(|text| serde_json::from_slice(&text).ok())
        .unwrap_or_default()
}

pub fn save<T: serde::Serialize>(path: &Path, value: &T) {
    let written = serde_json::to_vec(value)
        .map_err(std::io::Error::from)
        .and_then(|text| fs::write(path.with_extension("tmp"), text))
        .and_then(|()| fs::rename(path.with_extension("tmp"), path));
    if let Err(e) = written {
        tracing::warn!("cannot remember the place in the logs: {e}");
    }
}

/// How often something happened in the last five minutes.
#[derive(Default)]
struct Recent(VecDeque<(Instant, usize)>);

impl Recent {
    fn add(&mut self, count: usize) -> f64 {
        self.0.push_back((Instant::now(), count));
        while self
            .0
            .front()
            .is_some_and(|(at, _)| at.elapsed() > Duration::from_secs(300))
        {
            self.0.pop_front();
        }
        self.0.iter().map(|(_, count)| count).sum::<usize>() as f64
    }
}

pub struct Journal {
    intake: Intake,
    place: PathBuf,
    cursor: Option<String>,
    failed_logins: Recent,
    sudo: Recent,
}

impl Journal {
    pub fn new(keep: &Path, settings: &Settings) -> Self {
        let place = keep.join("journal.json");
        Self {
            intake: Intake::new("journal", settings),
            cursor: load(&place),
            place,
            failed_logins: Recent::default(),
            sudo: Recent::default(),
        }
    }

    fn take(&mut self, text: &str, out: &mut Batch) {
        let mut reading = self.intake.start(out);
        // A wrong password writes "Failed", and often "Connection closed" as well.
        let (mut failed, mut closed, mut sudo) = (0, 0, 0);
        for line in text.lines() {
            let Ok(entry) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if let Some(cursor) = entry["__CURSOR"].as_str() {
                self.cursor = Some(cursor.to_string());
            }
            // Docker's journald driver: read as a container already.
            if entry["CONTAINER_NAME"].is_string() {
                continue;
            }
            let number = |key: &str| entry[key].as_str()?.parse::<i64>().ok();
            let program = entry["SYSLOG_IDENTIFIER"].as_str().unwrap_or("unknown");
            let unit = entry["_SYSTEMD_UNIT"].as_str().unwrap_or_default();
            let source = unit.strip_suffix(".service").unwrap_or(program);
            // Not text: the journal gives the bytes as numbers.
            let message = match &entry["MESSAGE"] {
                Value::String(text) => text.clone(),
                Value::Array(bytes) => {
                    let bytes = bytes.iter().filter_map(|b| u8::try_from(b.as_u64()?).ok());
                    String::from_utf8_lossy(&bytes.collect::<Vec<u8>>()).into_owned()
                }
                _ => continue,
            };
            if program.starts_with("sshd") {
                failed += usize::from(message.starts_with("Failed "));
                closed += usize::from(
                    message.starts_with("Connection closed by invalid user")
                        || message.starts_with("Connection closed by authenticating user"),
                );
            }
            sudo += usize::from(program == "sudo" && message.contains("COMMAND="));
            // What a service prints is all "information" to the journal.
            let level = match number("PRIORITY").map_or(INFO, |p| p.clamp(0, 7) as u8) {
                INFO => stated(&message).unwrap_or(INFO),
                level => level,
            };
            let t_ms = number("__REALTIME_TIMESTAMP").map_or_else(now_ms, |us| us / 1000);
            reading.add(t_ms, source, level, &message);
        }
        reading.finish();
        out.push(
            "ssh_failed_logins",
            self.failed_logins.add(failed.max(closed)),
        );
        out.push("sudo_commands", self.sudo.add(sudo));
    }
}

impl Source for Journal {
    const EVERY: Duration = EVERY;

    async fn read(&mut self, out: &mut Batch) {
        if self.intake.off() {
            return;
        }
        let after = self.cursor.as_ref().map(|c| format!("--after-cursor={c}"));
        let mut args = vec![
            "-o",
            "json",
            "--no-pager",
            "--output-fields=MESSAGE,PRIORITY,SYSLOG_IDENTIFIER,_SYSTEMD_UNIT,CONTAINER_NAME",
        ];
        match &after {
            Some(after) => args.extend(["-n", "5000", after]),
            // The first time: remember where the journal ends, send nothing old.
            None => args.extend(["-n", "1"]),
        }
        let Some(text) = run("journalctl", &args).await else {
            return;
        };
        if after.is_none() {
            let last = text.lines().next().unwrap_or_default();
            let last: Value = serde_json::from_str(last).unwrap_or_default();
            self.cursor = last["__CURSOR"].as_str().map(String::from);
        } else if text.is_empty() && self.cursor.is_some() {
            // Nothing new, or the cursor is of a journal that is gone.
            self.take("", out);
            return;
        } else {
            self.take(&text, out);
        }
        save(&self.place, &self.cursor);
    }
}

struct Tail {
    file: File,
    inode: u64,
    /// The end of the last whole line that was read.
    offset: u64,
}

pub struct Files {
    root: Root,
    intake: Intake,
    patterns: Vec<String>,
    place: PathBuf,
    tails: BTreeMap<String, Tail>,
    /// Of the pods on this Kubernetes node, instead of `patterns`.
    pods: bool,
    /// Beginnings of lines that the container runtime cut in pieces.
    pieces: HashMap<String, String>,
    /// `path -> (inode, offset)` from before a restart; `None` after the first reading.
    saved: Option<BTreeMap<String, (u64, u64)>>,
}

impl Files {
    pub fn new(root: Root, keep: &Path, settings: &Settings) -> Self {
        let place = keep.join("files.json");
        let usual = || FILES.iter().map(|f| f.to_string()).collect();
        Self {
            root,
            intake: Intake::new("files", settings),
            patterns: settings.logs.clone().unwrap_or_else(usual),
            saved: Some(load(&place)),
            place,
            tails: BTreeMap::new(),
            pods: false,
            pieces: HashMap::new(),
        }
    }

    pub fn pods(root: Root, keep: &Path, settings: &Settings) -> Self {
        let place = keep.join("pods.json");
        Self {
            intake: Intake::new("pods", settings),
            saved: Some(load(&place)),
            place,
            pods: true,
            ..Self::new(root, keep, settings)
        }
    }

    /// Existing files that match, as paths on the host.
    fn matching(&self) -> Vec<String> {
        let mut found = Vec::new();
        if self.pods {
            for pod in self.root.names(PODS) {
                for container in self.root.names(&format!("{PODS}/{pod}")) {
                    let dir = format!("{PODS}/{pod}/{container}");
                    let files = self.root.names(&dir).into_iter();
                    let files = files.filter(|f| f.ends_with(".log"));
                    found.extend(files.map(|f| format!("{dir}/{f}")));
                }
            }
            return found;
        }
        for pattern in &self.patterns {
            let Some((dir, name)) = pattern.rsplit_once('/') else {
                continue;
            };
            let Some((start, end)) = name.split_once('*') else {
                found.push(pattern.clone());
                continue;
            };
            let names = self.root.names(dir).into_iter();
            let fits = |n: &String| {
                n.len() >= start.len() + end.len() && n.starts_with(start) && n.ends_with(end)
            };
            found.extend(names.filter(fits).map(|n| format!("{dir}/{n}")));
        }
        found.sort();
        found.dedup();
        found
    }

    fn open(&self, path: &str) -> Option<(File, u64, u64)> {
        let file = File::open(self.root.0.join(path.trim_start_matches('/'))).ok()?;
        let meta = file.metadata().ok()?;
        meta.is_file().then(|| (file, meta.ino(), meta.len()))
    }
}

/// Whole lines since `offset`, which moves on. A line still being written waits.
fn whole_lines(tail: &mut Tail) -> Option<String> {
    let size = tail.file.metadata().ok()?.len();
    if size < tail.offset {
        // Emptied in place, as logrotate does with `copytruncate`.
        tail.offset = 0;
    }
    if size - tail.offset > MAX_READ {
        tail.offset = size - MAX_READ;
    }
    tail.file.seek(SeekFrom::Start(tail.offset)).ok()?;
    let mut bytes = Vec::new();
    (&tail.file).take(MAX_READ).read_to_end(&mut bytes).ok()?;
    let end = match bytes.iter().rposition(|b| *b == b'\n') {
        Some(at) => at + 1,
        // One line longer than everything we would read: give it up.
        None if bytes.len() as u64 == MAX_READ => bytes.len(),
        None => 0,
    };
    tail.offset += end as u64;
    Some(String::from_utf8_lossy(&bytes[..end]).into_owned())
}

const PODS: &str = "/var/log/pods";

/// `/var/log/pods/shop_cart-1_<uid>/app/0.log` as `shop/cart-1/app`.
fn pod_source(path: &str) -> String {
    let mut parts = path.rsplit('/').skip(1);
    let container = parts.next().unwrap_or_default();
    let mut pod = parts.next().unwrap_or_default().split('_');
    let (namespace, name) = (pod.next(), pod.next());
    format!(
        "{}/{}/{container}",
        namespace.unwrap_or_default(),
        name.unwrap_or_default()
    )
}

/// `<time> stdout F <message>`; `P` instead of `F` when the line goes on in the next.
fn pod_line(line: &str, pieces: &mut String) -> Option<(i64, String)> {
    let mut parts = line.splitn(4, ' ');
    let t_ms = rfc3339(parts.next()?)?;
    let (_, tag) = (parts.next()?, parts.next()?);
    let message = parts.next().unwrap_or_default();
    if pieces.len() < 4 * MAX_MESSAGE {
        pieces.push_str(message);
    }
    (!tag.starts_with('P')).then(|| (t_ms, std::mem::take(pieces)))
}

/// The status code of a line in the access log of nginx, Apache or Caddy.
fn access(line: &str) -> Option<u16> {
    static COMMON: LazyLock<Regex> = LazyLock::new(|| {
        let line = r#"^\S+ \S+ .*?\[[^\]]+\] "(?:[^"\\]|\\.)*" (\d{3}) (?:\d+|-)"#;
        Regex::new(line).expect("fixed pattern")
    });
    if let Some(found) = COMMON.captures(line) {
        return found[1].parse().ok();
    }
    if !line.starts_with('{') || !line.contains("\"status\"") {
        return None;
    }
    let entry: Value = serde_json::from_str(line).ok()?;
    entry["request"].as_object()?;
    u16::try_from(entry["status"].as_u64()?).ok()
}

impl Source for Files {
    const EVERY: Duration = EVERY;

    async fn read(&mut self, out: &mut Batch) {
        if self.intake.off() {
            return;
        }
        let paths = self.matching();
        let saved = self.saved.take();
        let mut texts = Vec::new();
        for path in &paths {
            let Some((file, inode, size)) = self.open(path) else {
                continue;
            };
            let known = self.tails.get_mut(path);
            if let Some(old) = known.filter(|old| old.inode != inode) {
                // Rotated: what was written to the old file since the last reading.
                texts.push((path.clone(), whole_lines(old).unwrap_or_default()));
                self.tails.remove(path);
            }
            let tail = self.tails.entry(path.clone()).or_insert_with(|| {
                let offset = match saved.as_ref().map(|s| s.get(path)) {
                    // From before a restart: go on there, unless it is another file.
                    Some(Some((old, offset))) if *old == inode => *offset,
                    Some(Some(_)) => 0,
                    // Never seen, and the agent just started: only what comes from now on.
                    Some(None) => size,
                    // Created while we were running.
                    None => 0,
                };
                Tail {
                    file,
                    inode,
                    offset,
                }
            });
            texts.push((path.clone(), whole_lines(tail).unwrap_or_default()));
        }
        self.tails.retain(|path, _| paths.contains(path));
        self.pieces.retain(|path, _| paths.contains(path));

        // `(file, 5xx)` and so on; every class is there, so that quiet is 0 and not nothing.
        let mut answers: BTreeMap<String, [usize; 5]> = BTreeMap::new();
        let seconds = out.seconds;
        let mut reading = self.intake.start(out);
        for (path, text) in texts {
            for line in text.lines() {
                if self.pods {
                    let pieces = self.pieces.entry(path.clone()).or_default();
                    if let Some((t_ms, message)) = pod_line(line, pieces) {
                        reading.add(t_ms, &pod_source(&path), guess(&message), &message);
                    }
                    continue;
                }
                let Some(status) = access(line) else {
                    reading.add(now_ms(), &path, guess(line), line);
                    continue;
                };
                let classes = answers.entry(path.clone()).or_default();
                let class = (status / 100).clamp(1, 5) as usize;
                classes[class - 1] += 1;
                // Ordinary requests are figures; only failures are worth a line.
                if class == 5 {
                    reading.add(now_ms(), &path, ERROR, line);
                }
            }
        }
        reading.finish();
        for (path, classes) in answers {
            for (class, count) in classes.into_iter().enumerate().skip(1) {
                let labels = [
                    ("log".to_string(), clip(&path, 200)),
                    ("status".to_string(), format!("{}xx", class + 1)),
                ];
                let rate = count as f64 / seconds;
                out.add("http_answers_per_second", labels.into(), rate);
            }
        }
        let places: BTreeMap<&String, (u64, u64)> = self
            .tails
            .iter()
            .map(|(path, tail)| (path, (tail.inode, tail.offset)))
            .collect();
        save(&self.place, &places);
    }
}

pub struct Containers {
    engine: Engine,
    intake: Intake,
    /// Time of the last line of each container, as the engine wrote it.
    last: HashMap<String, String>,
    started: i64,
}

impl Containers {
    pub fn new(engine: Engine, settings: &Settings) -> Self {
        Self {
            engine,
            intake: Intake::new("containers", settings),
            last: HashMap::new(),
            started: now_ms(),
        }
    }
}

/// Without a terminal, output comes in frames: stream, three zeros, length, bytes.
fn unframe(bytes: &[u8]) -> Vec<u8> {
    let mut rest = bytes;
    let mut out = Vec::with_capacity(bytes.len());
    while let [0..=2, 0, 0, 0, a, b, c, d, tail @ ..] = rest {
        let length = u32::from_be_bytes([*a, *b, *c, *d]) as usize;
        let (frame, next) = tail.split_at(length.min(tail.len()));
        out.extend_from_slice(frame);
        rest = next;
    }
    out.extend_from_slice(rest);
    out
}

/// `2026-12-22T19:55:28.123456789Z` in milliseconds.
pub fn rfc3339(text: &str) -> Option<i64> {
    let number = |from: usize, to: usize| text.get(from..to)?.parse::<i64>().ok();
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let time = number(11, 13)? * 3600 + number(14, 16)? * 60 + number(17, 19)?;
    let ms = match text.as_bytes().get(19) {
        Some(b'.') => number(20, 23).unwrap_or(0),
        _ => 0,
    };
    // Days since 1970, counting years from March.
    let (y, m) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + day - 1 - 719_468;
    Some((days * 86_400 + time) * 1000 + ms)
}

impl Source for Containers {
    const EVERY: Duration = EVERY;

    async fn read(&mut self, out: &mut Batch) {
        if self.intake.off() {
            return;
        }
        let Some(Value::Array(list)) = self.engine.get("/containers/json?all=1").await else {
            return;
        };
        let mut reading = self.intake.start(out);
        let mut present = Vec::new();
        for entry in &list {
            let hex = |id: &&str| !id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit());
            let Some(id) = entry["Id"].as_str().filter(hex) else {
                continue;
            };
            present.push(id.to_string());
            let name = entry["Names"][0]
                .as_str()
                .unwrap_or(id)
                .trim_start_matches('/');
            let since = self
                .last
                .get(id)
                .and_then(|t| rfc3339(t))
                .unwrap_or(self.started);
            // Stopped since before the last reading: nothing new. A restart loop has.
            if entry["State"] != "running" && self.last.contains_key(&format!("{id} done")) {
                continue;
            }
            let path = format!(
                "/containers/{id}/logs?stdout=1&stderr=1&timestamps=1&tail=2000&since={}.{:03}",
                since / 1000,
                since % 1000
            );
            let Some(bytes) = self.engine.bytes(&path).await else {
                continue;
            };
            for line in String::from_utf8_lossy(&unframe(&bytes)).lines() {
                let Some((time, message)) = line.split_once(' ') else {
                    continue;
                };
                let Some(t_ms) = rfc3339(time) else { continue };
                // `since` includes the last line we already have.
                if self.last.get(id).is_some_and(|last| time <= last.as_str()) {
                    continue;
                }
                self.last.insert(id.to_string(), time.to_string());
                reading.add(t_ms, name, guess(message), message);
            }
            let done = format!("{id} done");
            if entry["State"] == "exited" {
                self.last.insert(done, String::new());
            } else {
                self.last.remove(&done);
            }
        }
        reading.finish();
        self.last
            .retain(|key, _| present.iter().any(|id| key.starts_with(id.as_str())));
    }
}

#[cfg(test)]
mod tests {
    use super::{super::fs::Tree, *};

    fn messages(out: &Batch) -> Vec<(&str, u8, &str)> {
        let all = out.logs.iter();
        all.map(|l| (l.source.as_str(), l.level, l.message.as_str()))
            .collect()
    }

    fn value(out: &Batch, name: &str, label: &str) -> Option<f64> {
        let mut all = out.samples.iter();
        let found = all.find(|s| {
            s.name == name && (label.is_empty() || s.labels.values().any(|v| v == label))
        });
        found.map(|s| s.value)
    }

    fn files(tree: &Tree, patterns: &[&str]) -> Files {
        let settings = Settings {
            logs: Some(patterns.iter().map(|p| p.to_string()).collect()),
            ..Settings::default()
        };
        Files::new(tree.0.clone(), &tree.0.0, &settings)
    }

    #[test]
    fn journal_entries() {
        let entry = |program: &str, unit: &str, level: u8, message: &str| {
            format!(
                "{}\n",
                serde_json::json!({ "__CURSOR": "c9", "__REALTIME_TIMESTAMP": "1797969342006108",
                    "SYSLOG_IDENTIFIER": program, "_SYSTEMD_UNIT": unit, "PRIORITY": level.to_string(), "MESSAGE": message })
            )
        };
        let text = [
            entry(
                "sshd-session",
                "ssh.service",
                6,
                "Failed password for root from 10.0.0.9 port 1 ssh2",
            ),
            entry(
                "sshd-session",
                "ssh.service",
                6,
                "Connection closed by authenticating user root 10.0.0.9 port 1 [preauth]",
            ),
            entry(
                "sudo",
                "session-3.scope",
                5,
                "  ani : TTY=pts/0 ; COMMAND=/bin/ls",
            ),
            entry("app", "app.service", 3, "cannot connect: password=hunter2"),
            entry("app", "app.service", 7, "noise"),
            "not json\n".into(),
            r#"{"__CURSOR":"c10","SYSLOG_IDENTIFIER":"x","MESSAGE":[104,105,255]}"#.into(),
        ]
        .concat();
        let mut journal = Journal::new(Path::new("/nowhere"), &Settings::default());
        let mut out = Batch::new(10.0);
        journal.take(&text, &mut out);
        assert_eq!(
            messages(&out),
            [
                (
                    "ssh",
                    6,
                    "Failed password for root from 10.0.0.9 port 1 ssh2"
                ),
                (
                    "ssh",
                    6,
                    "Connection closed by authenticating user root 10.0.0.9 port 1 [preauth]"
                ),
                ("sudo", 5, "  ani : TTY=pts/0 ; COMMAND=/bin/ls"),
                ("app", 3, "cannot connect: password=[redacted]"),
                ("x", 6, "hi\u{fffd}"),
            ]
        );
        assert_eq!(out.logs[0].t_ms, 1_797_969_342_006);
        assert_eq!(value(&out, "ssh_failed_logins", ""), Some(1.0));
        assert_eq!(value(&out, "sudo_commands", ""), Some(1.0));
        assert_eq!(value(&out, "log_errors_per_minute", "journal"), Some(6.0));
        assert_eq!(journal.cursor.as_deref(), Some("c10"));
    }

    #[tokio::test]
    async fn follows_files_through_rotation_and_restart() {
        let tree = Tree::new(&[("logs/a.log", "old line\n")]);
        let mut tailed = files(&tree, &["/logs/*.log"]);
        let mut out = Batch::new(10.0);
        tailed.read(&mut out).await;
        assert!(out.logs.is_empty(), "nothing from before the first start");

        tree.write("logs/a.log", "old line\none\nhalf a li");
        tree.write("logs/new.log", "ERROR: first\n");
        tree.write("logs/other.txt", "no\n");
        tailed.read(&mut out).await;
        assert_eq!(
            messages(&out),
            [
                ("/logs/a.log", 6, "one"),
                ("/logs/new.log", 3, "ERROR: first")
            ]
        );

        // Rotated with a last line in the old file.
        let at = |name: &str| tree.0.0.join("logs").join(name);
        tree.write("logs/a.log", "old line\none\nhalf a line\n");
        fs::rename(at("a.log"), at("a.log.1")).unwrap();
        tree.write("logs/a.log", "two\n");
        let mut out = Batch::new(10.0);
        tailed.read(&mut out).await;
        assert_eq!(
            messages(&out),
            [("/logs/a.log", 6, "half a line"), ("/logs/a.log", 6, "two")]
        );

        // Restarted: goes on where it was. Emptied in place: starts over.
        tree.write("logs/a.log", "two\nthree\n");
        let mut tailed = files(&tree, &["/logs/*.log"]);
        let mut out = Batch::new(10.0);
        tailed.read(&mut out).await;
        tree.write("logs/a.log", "four\n");
        tailed.read(&mut out).await;
        assert_eq!(
            messages(&out),
            [("/logs/a.log", 6, "three"), ("/logs/a.log", 6, "four")]
        );
    }

    #[tokio::test]
    async fn access_logs_become_figures() {
        let tree = Tree::new(&[]);
        let mut tailed = files(&tree, &["/access.log"]);
        tailed.read(&mut Batch::new(10.0)).await;
        let line = |status: u16| {
            format!(
                "10.0.0.1 - ani [22/Dec/2026:19:55:13 +0000] \"GET /a?token=abc\\\"d HTTP/1.1\" {status} 106 \"-\" \"-\"\n"
            )
        };
        let caddy =
            r#"{"level":"info","logger":"http.log.access","request":{"uri":"/"},"status":404}"#;
        let text = [
            line(200),
            line(200),
            line(301),
            line(502),
            format!("{caddy}\n"),
        ]
        .concat();
        tree.write("access.log", &text);
        let mut out = Batch::new(10.0);
        tailed.read(&mut out).await;
        assert_eq!(out.logs.len(), 1, "only the failure");
        assert!(
            out.logs[0].message.contains("token=[redacted]"),
            "{:?}",
            out.logs[0]
        );
        for (class, rate) in [("2xx", 0.2), ("3xx", 0.1), ("4xx", 0.1), ("5xx", 0.1)] {
            assert_eq!(
                value(&out, "http_answers_per_second", class),
                Some(rate),
                "{class}"
            );
        }
    }

    #[tokio::test]
    async fn pod_logs() {
        let tree = Tree::new(&[]);
        let mut pods = Files::pods(tree.0.clone(), &tree.0.0, &Settings::default());
        pods.read(&mut Batch::new(10.0)).await;
        let text = "2026-12-22T19:55:42.006108Z stdout F ready\n\
                    2026-12-22T19:55:43.1Z stderr P ERROR: password=hun\n\
                    2026-12-22T19:55:43.2Z stderr F ter2 is wrong\n";
        tree.write("var/log/pods/shop_cart-1_0a1b/app/0.log", text);
        let mut out = Batch::new(10.0);
        pods.read(&mut out).await;
        assert_eq!(
            messages(&out),
            [
                ("shop/cart-1/app", 6, "ready"),
                ("shop/cart-1/app", 3, "ERROR: password=[redacted] is wrong"),
            ]
        );
        assert_eq!(out.logs[0].t_ms, 1_797_969_342_006);
    }

    #[test]
    fn floods_and_keys_are_kept_back() {
        let mut intake = Intake::new("files", &Settings::default());
        let mut out = Batch::new(10.0);
        let mut reading = intake.start(&mut out);
        for i in 0..600 {
            reading.add(1, "loud", 6, &format!("line {i}"));
        }
        for line in [
            "-----BEGIN PRIVATE KEY-----",
            "MIIEsecret",
            "-----END PRIVATE KEY-----",
            "after",
        ] {
            reading.add(1, "leaky", 6, line);
        }
        reading.add(1, "red", 6, "\x1b[31mhot\x1b[0m\0");
        reading.add(1, "long", 6, &"é".repeat(5_000));
        reading.finish();
        assert!(out.logs.iter().all(|l| !l.message.contains("MIIE")));
        let of = |source| {
            messages(&out)
                .into_iter()
                .filter(|m| m.0 == source)
                .collect::<Vec<_>>()
        };
        assert_eq!(of("loud").len(), MAX_LINES);
        assert_eq!(
            of("leaky"),
            [("leaky", 6, "[redacted]"), ("leaky", 6, "after")]
        );
        assert_eq!(of("red"), [("red", 6, "hot")]);
        assert_eq!(of("long")[0].2.len(), MAX_MESSAGE);
        assert_eq!(
            of("lightmon"),
            [(
                "lightmon",
                4,
                "100 lines of files left out: too many at once"
            )]
        );
    }

    #[test]
    fn container_output() {
        let mut raw = vec![1, 0, 0, 0, 0, 0, 0, 3, b'a', b'b', b'\n'];
        raw.extend([2, 0, 0, 0, 0, 0, 0, 2, b'c', b'\n']);
        assert_eq!(unframe(&raw), b"ab\nc\n");
        assert_eq!(unframe(b"terminal\n"), b"terminal\n");
        assert_eq!(
            rfc3339("2026-12-22T19:55:42.006108Z"),
            Some(1_797_969_342_006)
        );
        assert_eq!(rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(rfc3339("2024-02-29T12:00:00.5Z"), Some(1_709_208_000_000));
        assert_eq!(rfc3339("yesterday"), None);
    }

    #[test]
    fn importance_from_words() {
        for (line, level) in [
            ("2026/12/22 [error] 12#12: connect() failed", ERROR),
            ("WARNING: [pool www] seems busy", WARNING),
            ("level=debug msg=x", DEBUG),
            (r#"{"level":"error","ts":1}"#, ERROR),
            (r#"{"level":"info","msg":"no error"}"#, INFO),
            ("GET /terror 200", INFO),
        ] {
            assert_eq!(guess(line), level, "{line}");
        }
    }
}
