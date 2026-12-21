use std::path::PathBuf;

use chrono::{NaiveDate, TimeZone};
use perry_core::Date;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use uuid::Uuid;

use crate::error::BrainError;
use crate::fs_util::{read_string, replace_item, write_atomic};
use crate::serde_util::upper_uuid;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScheduleKind {
    Daily { hour: i64, minute: i64 },
    Interval(f64),
    Once(Date),
}

#[derive(Serialize, Deserialize)]
struct DailyFields {
    hour: i64,
    minute: i64,
}

#[derive(Serialize, Deserialize)]
struct Unlabeled<T> {
    #[serde(rename = "_0")]
    value: T,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum KindWire {
    Daily(DailyFields),
    Interval(Unlabeled<f64>),
    Once(Unlabeled<Date>),
}

impl Serialize for ScheduleKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match *self {
            Self::Daily { hour, minute } => KindWire::Daily(DailyFields { hour, minute }),
            Self::Interval(seconds) => KindWire::Interval(Unlabeled { value: seconds }),
            Self::Once(date) => KindWire::Once(Unlabeled { value: date }),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ScheduleKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        if value.as_object().is_none_or(|map| map.len() != 1) {
            return Err(D::Error::custom("Invalid number of keys found, expected one."));
        }
        Ok(match serde_json::from_value::<KindWire>(value).map_err(D::Error::custom)? {
            KindWire::Daily(fields) => Self::Daily { hour: fields.hour, minute: fields.minute },
            KindWire::Interval(seconds) => Self::Interval(seconds.value),
            KindWire::Once(date) => Self::Once(date.value),
        })
    }
}

/// `RoutineSchedule`, stored as Swift's synthesized `Codable` writes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoutineSchedule {
    pub kind: ScheduleKind,
    #[serde(rename = "consecutiveFailures")]
    pub consecutive_failures: i64,
    pub paused: bool,
    #[serde(rename = "lastRun", default, skip_serializing_if = "Option::is_none")]
    pub last_run: Option<Date>,
}

impl RoutineSchedule {
    pub fn new(kind: ScheduleKind) -> Self {
        Self { kind, consecutive_failures: 0, paused: false, last_run: None }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Perry {
    #[serde(with = "upper_uuid")]
    pub id: Uuid,
    pub name: String,
    pub job: String,
    #[serde(rename = "threadID")]
    pub thread_id: String,
    #[serde(rename = "folderPath", default, skip_serializing_if = "Option::is_none")]
    pub folder_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<RoutineSchedule>,
}

impl Perry {
    /// `Perry(name:job:threadID:)`: a fresh id, no folder and no schedule.
    pub fn new(name: impl Into<String>, job: impl Into<String>, thread_id: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            job: job.into(),
            thread_id: thread_id.into(),
            folder_path: None,
            schedule: None,
        }
    }
}

const KEYWORD_NAMES: [(&[&str], &str); 7] = [
    (&["clean", "desktop", "tidy"], "Tidy Desk"),
    (&["mail", "inbox", "email"], "Inbox Keeper"),
    (&["watch", "monitor", "track"], "Quiet Watcher"),
    (&["research", "news", "read"], "Morning Scout"),
    (&["file", "organize", "sort"], "Shelf Sorter"),
    (&["calendar", "schedule", "meeting"], "Day Planner"),
    (&["backup", "sync"], "Copy Keeper"),
];
const FALLBACK_ADJECTIVES: [&str; 5] = ["Bright", "Steady", "Quick", "Kind", "Calm"];
const FALLBACK_NOUNS: [&str; 5] = ["Helper", "Scout", "Keeper", "Runner", "Spotter"];

pub struct PerryNameGenerator;

impl PerryNameGenerator {
    /// A two-word name from the job's keywords. Swift hashes other jobs with a per-process random seed;
    /// this uses FNV-1a, so the same job always gets the same name.
    pub fn two_word_name(job: &str) -> String {
        let lowered = job.to_lowercase();
        let words: std::collections::HashSet<&str> =
            lowered.split(|c: char| !c.is_alphabetic()).filter(|word| !word.is_empty()).collect();
        for (keys, name) in KEYWORD_NAMES {
            if keys.iter().any(|key| words.contains(key)) {
                return name.to_owned();
            }
        }
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in job.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        let h = (hash as i64).unsigned_abs() as usize;
        format!(
            "{} {}",
            FALLBACK_ADJECTIVES[h % FALLBACK_ADJECTIVES.len()],
            FALLBACK_NOUNS[(h / 97) % FALLBACK_NOUNS.len()]
        )
    }
}

/// `PerryStore`: one JSON file per Perry, plus its memory note.
#[derive(Debug, Clone)]
pub struct PerryStore {
    directory: PathBuf,
}

impl PerryStore {
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        let directory = directory.into();
        let _ = std::fs::create_dir_all(&directory);
        Self { directory }
    }

    pub fn list(&self) -> Vec<Perry> {
        let Ok(entries) = std::fs::read_dir(&self.directory) else { return Vec::new() };
        let mut perrys: Vec<Perry> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "json"))
            .filter_map(|path| std::fs::read(path).ok())
            .filter_map(|data| serde_json::from_slice(&data).ok())
            .collect();
        perrys.sort_by(|a, b| perry_core::text::localized_case_insensitive_compare(&a.name, &b.name));
        perrys
    }

    pub fn create(
        &self,
        job: &str,
        name: Option<&str>,
        folder_path: Option<String>,
        schedule: Option<RoutineSchedule>,
    ) -> Result<Perry, BrainError> {
        let perry = Perry {
            id: Uuid::new_v4(),
            name: name.map(str::to_owned).unwrap_or_else(|| PerryNameGenerator::two_word_name(job)),
            job: job.to_owned(),
            thread_id: perry_core::uuid_string(Uuid::new_v4()),
            folder_path,
            schedule,
        };
        self.write(&perry)?;
        Ok(perry)
    }

    pub fn update(&self, perry: &Perry) -> Result<(), BrainError> {
        self.write(perry)
    }

    pub fn remove(&self, id: Uuid) -> Result<(), BrainError> {
        std::fs::remove_file(self.file(id))?;
        let _ = std::fs::remove_file(self.memory_file(id));
        Ok(())
    }

    pub fn memory(&self, id: Uuid) -> String {
        read_string(&self.memory_file(id)).unwrap_or_default()
    }

    pub fn set_memory(&self, text: &str, id: Uuid) -> Result<(), BrainError> {
        let temporary = self.directory.join(format!(".{}.memory.tmp", perry_core::uuid_string(id)));
        write_atomic(&temporary, text.as_bytes())?;
        replace_item(&self.memory_file(id), &temporary)?;
        Ok(())
    }

    fn file(&self, id: Uuid) -> PathBuf {
        self.directory.join(format!("{}.json", perry_core::uuid_string(id)))
    }

    fn memory_file(&self, id: Uuid) -> PathBuf {
        self.directory.join(format!("{}.memory.md", perry_core::uuid_string(id)))
    }

    /// The bytes written for `perry`: pretty, sorted keys, dates as seconds since 2001.
    pub fn encode(perry: &Perry) -> Vec<u8> {
        perry_core::json::encode(perry, perry_core::json::Format::PRETTY_SORTED).unwrap_or_default()
    }

    fn write(&self, perry: &Perry) -> Result<(), BrainError> {
        let temporary = self.directory.join(format!(".{}.tmp", perry_core::uuid_string(perry.id)));
        write_atomic(&temporary, &Self::encode(perry))?;
        replace_item(&self.file(perry.id), &temporary)?;
        Ok(())
    }
}

/// The calendar a schedule is read in: `Calendar.current` is the local time zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Calendar {
    Local,
    FixedOffset(i32),
}

impl Calendar {
    fn slot(self, now: Date, hour: i64, minute: i64) -> Option<Date> {
        let seconds = now.unix();
        let instant = chrono::DateTime::from_timestamp(seconds.floor() as i64, 0)?;
        match self {
            Calendar::Local => {
                let day = instant.with_timezone(&chrono::Local).date_naive();
                Self::at(day, hour, minute, &chrono::Local)
            }
            Calendar::FixedOffset(offset) => {
                let zone = chrono::FixedOffset::east_opt(offset)?;
                let day = instant.with_timezone(&zone).date_naive();
                Self::at(day, hour, minute, &zone)
            }
        }
    }

    fn at<Z: TimeZone>(day: NaiveDate, hour: i64, minute: i64, zone: &Z) -> Option<Date> {
        let midnight = day.and_hms_opt(0, 0, 0)?;
        let naive = midnight + chrono::Duration::hours(hour) + chrono::Duration::minutes(minute);
        let local = zone.from_local_datetime(&naive);
        let resolved =
            local.earliest().or_else(|| zone.from_local_datetime(&(naive + chrono::Duration::hours(1))).earliest())?;
        Some(Date::from_unix(resolved.timestamp() as f64))
    }
}

pub const DISTANT_PAST: f64 = -63_114_076_800.0;

pub struct RoutineDecisions;

impl RoutineDecisions {
    pub const MAX_CONSECUTIVE_FAILURES: i64 = 3;

    pub fn should_run(
        schedule: &RoutineSchedule,
        now: Date,
        is_awake: bool,
        has_network: bool,
        calendar: Calendar,
    ) -> bool {
        if !is_awake || !has_network || schedule.paused {
            return false;
        }
        Self::is_due(schedule, now, calendar)
    }

    pub fn record(schedule: &RoutineSchedule, succeeded: bool, ran_at: Date) -> RoutineSchedule {
        let mut copy = schedule.clone();
        copy.last_run = Some(ran_at);
        if succeeded {
            copy.consecutive_failures = 0;
        } else {
            copy.consecutive_failures += 1;
            if copy.consecutive_failures >= Self::MAX_CONSECUTIVE_FAILURES {
                copy.paused = true;
            }
        }
        copy
    }

    fn is_due(schedule: &RoutineSchedule, now: Date, calendar: Calendar) -> bool {
        if schedule.paused {
            return false;
        }
        let last_run = schedule.last_run.unwrap_or_else(|| Date::from_reference(DISTANT_PAST));
        match schedule.kind {
            ScheduleKind::Daily { hour, minute } => {
                let Some(today_slot) = calendar.slot(now, hour, minute) else { return false };
                now.unix() >= today_slot.unix() && last_run.unix() < today_slot.unix()
            }
            ScheduleKind::Interval(seconds) => now.unix() >= last_run.adding(seconds).unix(),
            ScheduleKind::Once(date) => schedule.last_run.is_none() && now.unix() >= date.unix(),
        }
    }
}
