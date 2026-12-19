//! AMD Software's optional Performance Logging writes Hardware.YYYYMMDD-HHMMSS.CSV.
//! The TIME STAMP column can be N/A, and Windows can defer the last-write time
//! until close. Require growth between polls before trusting a temperature.

use std::cell::RefCell;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MAX_AGE: Duration = Duration::from_secs(15);

pub(super) fn sample() -> Option<f32> {
    thread_local! {
        static LOG: RefCell<Log> = RefCell::new(Log::default());
        static DIR: Option<PathBuf> = std::env::var_os("LOCALAPPDATA")
            .map(|dir| PathBuf::from(dir).join("AMD/CN"));
    }
    DIR.with(|dir| {
        let dir = dir.as_deref()?;
        LOG.with_borrow_mut(|log| log.poll(dir, Instant::now()))
    })
}

#[derive(Default)]
struct Log {
    path: Option<PathBuf>,
    search: Option<Instant>,
    previous: Option<(Instant, u64)>,
    reading: Option<(Instant, f32)>,
}

impl Log {
    fn poll(&mut self, dir: &Path, now: Instant) -> Option<f32> {
        if self
            .search
            .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(5))
        {
            let path = latest(dir);
            if self.path != path {
                self.path = path;
                self.previous = None;
                self.reading = None;
            }
            self.search = Some(now);
        }
        let path = self.path.as_ref()?;
        // Consecutive one-second ticks can land closer together after a slow
        // counter query. Coalesce only a burst of frame-spike reports.
        if self
            .previous
            .is_none_or(|(t, _)| now.duration_since(t) >= Duration::from_millis(500))
        {
            let previous = self.previous.take();
            let file = File::open(path).ok()?;
            let len = file.metadata().ok()?.len();
            self.previous = Some((now, len));
            let Some((time, size)) = previous else {
                self.reading = None;
                return None;
            };
            if now.duration_since(time) >= MAX_AGE || len < size {
                self.reading = None;
            } else if len > size {
                self.reading = temperature(file, len).map(|t| (now, t));
            }
        }
        self.reading
            .filter(|(t, _)| now.duration_since(*t) < MAX_AGE)
            .map(|(_, t)| t)
    }
}

fn latest(dir: &Path) -> Option<PathBuf> {
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            let (stamp, ext) = name.strip_prefix("Hardware.")?.rsplit_once('.')?;
            let (date, time) = stamp.split_once('-')?;
            (ext.eq_ignore_ascii_case("csv")
                && date.len() == 8
                && time.len() == 6
                && date.bytes().chain(time.bytes()).all(|b| b.is_ascii_digit())
                && entry.file_type().ok()?.is_file())
            .then(|| entry.path())
        })
        .max()
}

fn temperature(mut file: File, len: u64) -> Option<f32> {
    // Read only the header and tail even after hours of logging.
    let mut head = [0; 4096];
    let mut tail = [0; 4096];
    let n = len.min(head.len() as u64) as usize;
    file.read_exact(&mut head[..n]).ok()?;
    let header = &head[..head[..n].iter().position(|&b| b == b'\n')?];
    let end = if len > n as u64 {
        file.seek(SeekFrom::Start(len - n as u64)).ok()?;
        file.read_exact(&mut tail).ok()?;
        &tail[..]
    } else {
        &head[..n]
    };
    // Never parse a partial row or go back to an older value after N/A.
    let end = end.strip_suffix(b"\n")?;
    let row = &end[end.iter().rposition(|&b| b == b'\n')? + 1..];
    parse(
        std::str::from_utf8(header).ok()?,
        std::str::from_utf8(row).ok()?,
    )
}

fn parse(header: &str, row: &str) -> Option<f32> {
    let columns = header.split(',');
    let index = columns
        .clone()
        .position(|s| s.trim() == "CPU TEMPERATURE")?;
    let mut fields = row.split(',');
    if fields.clone().count() != columns.count() {
        return None;
    }
    super::celsius(fields.nth(index)?.trim().parse().ok()?, b"C")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const HEADER: &str = "TIME STAMP,GPU TEMP,CPU TEMPERATURE,CPU POWER\r\n";

    #[test]
    fn only_a_valid_cpu_column_in_a_complete_record_is_used() {
        assert_eq!(parse(HEADER, "N/A,51,68.50,115"), Some(68.5));
        assert_eq!(
            parse("CPU POWER,CPU TEMPERATURE,GPU TEMP", "42,71,55"),
            Some(71.0)
        );
        assert_eq!(parse("GPU TEMP,CPU POWER", "46,87"), None);
        for invalid in [
            "N/A,51,0.0,65",
            "N/A,51,N/A,65",
            "N/A,51,NaN,65",
            "N/A,51,126,65",
            "N/A,51,42",
            "N/A,51,42,1,1",
        ] {
            assert_eq!(parse(HEADER, invalid), None);
        }
    }

    #[test]
    fn only_growing_hardware_logs_supply_current_readings() {
        let dir = std::env::temp_dir().join(format!("jaxe-amd-log-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let mut log = Log::default();
        let start = Instant::now();
        fs::write(dir.join("Hardware.other.csv"), HEADER).unwrap();
        assert_eq!(latest(&dir), None);
        let path = dir.join("Hardware.20261219-120000.CSV");
        let mut file = File::create(&path).unwrap();
        write!(file, "{HEADER}{}", "N/A,52,77.00,51\r\n".repeat(600)).unwrap();
        assert_eq!(log.poll(&dir, start), None);
        assert_eq!(log.poll(&dir, start + Duration::from_secs(1)), None);
        write!(file, "N/A,58,68.50,62\r\n").unwrap();
        assert_eq!(log.poll(&dir, start + Duration::from_millis(1100)), None);
        assert_eq!(
            log.poll(&dir, start + Duration::from_millis(1650)),
            Some(68.5)
        );
        let mut poll = |s| log.poll(&dir, start + Duration::from_secs(s));
        assert_eq!(poll(7), Some(68.5));
        assert_eq!(poll(17), None);
        write!(file, "N/A,58,71").unwrap();
        assert_eq!(poll(18), None);
        write!(file, ".25,63\r\n").unwrap();
        assert_eq!(poll(19), Some(71.25));
        write!(file, "N/A,58,0.0,63\r\n").unwrap();
        assert_eq!(poll(20), None);
        write!(file, "N/A,58,70,62\r\n").unwrap();
        assert_eq!(poll(21), Some(70.0));
        let next = dir.join("Hardware.20261219-120100.csv");
        fs::write(&next, format!("{HEADER}N/A,52,81,51\r\n")).unwrap();
        assert_eq!(poll(22), None);
        drop(file);
        fs::remove_dir_all(dir).unwrap();
    }
}
