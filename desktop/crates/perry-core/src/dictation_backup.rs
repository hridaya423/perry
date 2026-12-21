use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Days, LocalResult, NaiveDate, NaiveDateTime, TimeZone};
use serde::{Deserialize, Serialize};

use crate::{Date, json, text};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub at: Date,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

pub const RETENTION_DAYS: u64 = 7;
pub const DIRECTORY_NAME: &str = "dictation-backup";

/// A week of dictated text, one JSON line per dictation, one file per calendar day.
#[derive(Debug, Clone)]
pub struct DictationBackupStore<Tz: TimeZone> {
    directory: PathBuf,
    time_zone: Tz,
}

fn resolve<Tz: TimeZone>(time_zone: &Tz, local: NaiveDateTime) -> Option<DateTime<Tz>> {
    match time_zone.from_local_datetime(&local) {
        LocalResult::Single(date) => Some(date),
        LocalResult::Ambiguous(earliest, _) => Some(earliest),
        LocalResult::None => (1..=24)
            .find_map(|hours| time_zone.from_local_datetime(&(local + chrono::Duration::hours(hours))).earliest()),
    }
}

fn to_date<Tz: TimeZone>(date: &DateTime<Tz>) -> Date {
    Date::from_unix(date.timestamp() as f64 + f64::from(date.timestamp_subsec_nanos()) / 1e9)
}

impl<Tz: TimeZone> DictationBackupStore<Tz> {
    pub fn new(directory: impl Into<PathBuf>, time_zone: Tz) -> Self {
        Self { directory: directory.into(), time_zone }
    }

    fn in_zone(&self, date: Date) -> Option<DateTime<Tz>> {
        let unix = date.unix();
        let seconds = unix.floor();
        let nanos = ((unix - seconds) * 1e9) as u32;
        self.time_zone.timestamp_opt(seconds as i64, nanos.min(999_999_999)).single()
    }

    pub fn record(&self, text: &str, language: Option<&str>, at: Date) -> io::Result<()> {
        let trimmed = text::trim(text);
        if trimmed.is_empty() {
            return Ok(());
        }
        fs::create_dir_all(&self.directory)?;
        let entry = Entry { at, text: trimmed.to_owned(), language: language.map(str::to_owned) };
        let mut data = json::encode(&entry, json::Format::COMPACT)?;
        data.push(b'\n');
        let path = self.day_path(at).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "dictation date is outside the calendar's range")
        })?;
        if path.exists() {
            fs::OpenOptions::new().append(true).open(&path)?.write_all(&data)?;
        } else {
            perry_platform::FileSystem::write_atomic(&perry_platform::StdFileSystem, &path, &data)?;
        }
        self.prune(at)
    }

    pub fn entries(&self) -> Vec<Entry> {
        self.day_files()
            .iter()
            .flat_map(|path| {
                let content = fs::read(path).ok().and_then(|data| String::from_utf8(data).ok()).unwrap_or_default();
                content
                    .split('\n')
                    .filter(|line| !line.is_empty())
                    .filter_map(|line| json::decode::<Entry>(line.as_bytes()).ok())
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    pub fn prune(&self, now: Date) -> io::Result<()> {
        let cutoff = self
            .in_zone(now)
            .and_then(|local| local.naive_local().checked_sub_days(Days::new(RETENTION_DAYS)))
            .and_then(|cutoff| resolve(&self.time_zone, cutoff))
            .map_or(now, |cutoff| to_date(&cutoff));
        for file in self.day_files() {
            if self.day_date(&file).is_some_and(|day| day < cutoff) {
                fs::remove_file(&file)?;
            }
        }
        Ok(())
    }

    fn day_path(&self, date: Date) -> Option<PathBuf> {
        let day = self.in_zone(date)?.date_naive();
        Some(self.directory.join(format!("{}.jsonl", day.format("%Y-%m-%d"))))
    }

    fn day_files(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = fs::read_dir(&self.directory)
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                    .filter(|path| path.extension().is_some_and(|extension| extension == "jsonl"))
                    .collect()
            })
            .unwrap_or_default();
        files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
        files
    }

    fn day_date(&self, path: &Path) -> Option<Date> {
        let stem = path.file_stem()?.to_str()?;
        let parts: Vec<&str> = stem.split('-').filter(|part| !part.is_empty()).collect();
        let [year, month, day] = parts.as_slice() else { return None };
        let date = lenient_date(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?)?;
        resolve(&self.time_zone, date.and_hms_opt(0, 0, 0)?).map(|start| to_date(&start))
    }
}

/// `Calendar.date(from:)` for year, month and day: a month past 12 or a day past the month's
/// end carries into the next year or month, and month or day 0 means the one before the first.
/// `None` when the result is outside chrono's range.
fn lenient_date(year: i64, month: i64, day: i64) -> Option<NaiveDate> {
    let months = month.checked_sub(1)?;
    let year = i32::try_from(year.checked_add(months.div_euclid(12))?).ok()?;
    let first = NaiveDate::from_ymd_opt(year, u32::try_from(months.rem_euclid(12) + 1).ok()?, 1)?;
    let offset = day.checked_sub(1)?;
    if offset >= 0 {
        first.checked_add_days(Days::new(offset.unsigned_abs()))
    } else {
        first.checked_sub_days(Days::new(offset.unsigned_abs()))
    }
}
