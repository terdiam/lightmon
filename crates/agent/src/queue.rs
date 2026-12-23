//! Batches wait on disk until the server acknowledges them.

use std::{fs, io, path::PathBuf};

use lightmon_protocol::{LogLine, Sample};
use serde::{Deserialize, Serialize};

/// 24 hours at one batch every 10 seconds; the oldest is dropped beyond that.
pub const LIMIT: usize = 8_640;
/// Logs can make batches large; a server that is down must not fill the disk.
const MAX_BYTES: u64 = 512 * 1024 * 1024;

/// One file in the queue.
#[derive(Serialize, Deserialize, Default)]
pub struct Stored {
    pub samples: Vec<Sample>,
    #[serde(default)]
    pub logs: Vec<LogLine>,
}

pub struct Queue(PathBuf);

impl Queue {
    pub fn open(dir: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }

    /// Oldest first.
    pub fn list(&self) -> io::Result<Vec<PathBuf>> {
        let mut files: Vec<PathBuf> = fs::read_dir(&self.0)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        files.sort();
        Ok(files)
    }

    pub fn push(&self, batch: &Stored, limit: usize) -> io::Result<()> {
        let Some(first) = batch.samples.first() else {
            return Ok(());
        };
        let path = self.0.join(format!("{:020}.json", first.t_ms));
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, serde_json::to_vec(batch)?)?;
        fs::rename(tmp, path)?;
        let files = self.list()?;
        let mut bytes = 0;
        for (newer, file) in files.iter().rev().enumerate() {
            bytes += fs::metadata(file).map_or(0, |m| m.len());
            if newer >= limit || bytes > MAX_BYTES {
                fs::remove_file(file)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_newest_in_order() {
        let dir = std::env::temp_dir().join(format!("lightmon-queue-{}", std::process::id()));
        let queue = Queue::open(dir.clone()).unwrap();
        for t_ms in [3, 20, 100] {
            let sample = Sample {
                t_ms,
                name: "x".into(),
                labels: Default::default(),
                value: 1.0,
            };
            let batch = Stored {
                samples: vec![sample],
                ..Stored::default()
            };
            queue.push(&batch, 2).unwrap();
        }
        let names: Vec<_> = queue
            .list()
            .unwrap()
            .iter()
            .map(|p| {
                p.file_stem()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .parse::<i64>()
                    .unwrap()
            })
            .collect();
        assert_eq!(names, [20, 100]);
        fs::remove_dir_all(dir).unwrap();
    }
}
