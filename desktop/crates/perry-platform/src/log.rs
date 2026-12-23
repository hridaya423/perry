//! Logging, in place of `OSLog.Logger`.

use std::sync::{Arc, OnceLock, RwLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Debug,
    Info,
    Warning,
    Error,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

/// A log sink. `subsystem` and `category` are the `Logger(subsystem:category:)` pair.
pub trait Log: Send + Sync {
    fn write(&self, level: Level, subsystem: &str, category: &str, message: &str);
}

/// Writes one line per message to standard error, on every operating system.
#[derive(Debug, Default, Clone, Copy)]
pub struct StderrLog;

impl Log for StderrLog {
    fn write(&self, level: Level, subsystem: &str, category: &str, message: &str) {
        use std::io::Write;
        let seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs_f64())
            .unwrap_or(0.0);
        let line = format!("{seconds:.3} {} [{subsystem}:{category}] {message}\n", level.name());
        let _ = std::io::stderr().lock().write_all(line.as_bytes());
    }
}

fn slot() -> &'static RwLock<Arc<dyn Log>> {
    static SLOT: OnceLock<RwLock<Arc<dyn Log>>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(Arc::new(StderrLog)))
}

/// Replaces the process-wide log sink.
pub fn set_logger(log: Arc<dyn Log>) {
    *slot().write().unwrap_or_else(|poisoned| poisoned.into_inner()) = log;
}

pub fn logger() -> Arc<dyn Log> {
    slot().read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
}

pub fn write(level: Level, subsystem: &str, category: &str, message: &str) {
    logger().write(level, subsystem, category, message);
}

pub fn warning(subsystem: &str, category: &str, message: &str) {
    write(Level::Warning, subsystem, category, message);
}

#[cfg(feature = "testing")]
pub mod testing {
    use std::sync::Mutex;

    use super::{Level, Log};

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Entry {
        pub level: Level,
        pub subsystem: String,
        pub category: String,
        pub message: String,
    }

    /// Keeps every message in memory.
    #[derive(Debug, Default)]
    pub struct MemoryLog {
        entries: Mutex<Vec<Entry>>,
    }

    impl MemoryLog {
        pub fn entries(&self) -> Vec<Entry> {
            self.entries.lock().unwrap().clone()
        }
    }

    impl Log for MemoryLog {
        fn write(&self, level: Level, subsystem: &str, category: &str, message: &str) {
            self.entries.lock().unwrap().push(Entry {
                level,
                subsystem: subsystem.into(),
                category: category.into(),
                message: message.into(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stderr_log_writes_without_panicking() {
        StderrLog.write(Level::Warning, "ai.perry.brain", "test", "hello");
    }
}
