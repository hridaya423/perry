//! Short times of day in the user's locale, in place of `DateFormatter` with `timeStyle = .short`.

/// One locale's short-time conventions, as Foundation's formatter reports them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortTimeStyle {
    pub pattern: String,
    pub am: String,
    pub pm: String,
    pub zero: char,
    pub day_periods: Vec<String>,
}

static TABLE: &str = include_str!("locale_time/short_times.tsv");

/// The style Foundation uses for `locale` (`en_GB`, `de-DE`), falling back to another region of
/// the same language and then to `en_US`.
pub fn style(locale: &str) -> ShortTimeStyle {
    let wanted = locale.replace('-', "_");
    let language = wanted.split('_').next().unwrap_or_default().to_lowercase();
    let rows: Vec<Vec<&str>> = TABLE.lines().map(|line| line.split('\t').collect()).collect();
    let row = rows
        .iter()
        .find(|row| row[0].eq_ignore_ascii_case(&wanted))
        .or_else(|| {
            let likely = match language.as_str() {
                "en" => "en_US".to_owned(),
                "pt" => "pt_BR".to_owned(),
                "zh" => "zh_CN".to_owned(),
                other => format!("{other}_{other}"),
            };
            rows.iter().find(|row| row[0].eq_ignore_ascii_case(&likely))
        })
        .or_else(|| rows.iter().find(|row| row[0].split('_').next() == Some(language.as_str())))
        .or_else(|| rows.iter().find(|row| row[0] == "en_US"))
        .expect("the table has en_US");
    ShortTimeStyle {
        pattern: row[1].to_owned(),
        am: row[2].to_owned(),
        pm: row[3].to_owned(),
        zero: row[4].chars().next().unwrap_or('0'),
        day_periods: if row[5].is_empty() { Vec::new() } else { row[5].split('|').map(str::to_owned).collect() },
    }
}

impl ShortTimeStyle {
    /// `hour` (0-23) and `minute` written as this locale writes a short time.
    pub fn format(&self, hour: u32, minute: u32) -> String {
        let mut out = String::new();
        let mut characters = self.pattern.chars().peekable();
        while let Some(c) = characters.next() {
            if c == '\'' {
                for quoted in characters.by_ref() {
                    if quoted == '\'' {
                        break;
                    }
                    out.push(quoted);
                }
                continue;
            }
            if !c.is_ascii_alphabetic() {
                out.push(c);
                continue;
            }
            let mut width = 1;
            while characters.peek() == Some(&c) {
                characters.next();
                width += 1;
            }
            let number = |value: u32| -> String {
                format!("{value:0width$}")
                    .chars()
                    .map(|digit| char::from_u32(self.zero as u32 + digit.to_digit(10).unwrap_or(0)).unwrap_or(digit))
                    .collect()
            };
            match c {
                'h' => out.push_str(&number(if hour.is_multiple_of(12) { 12 } else { hour % 12 })),
                'H' => out.push_str(&number(hour)),
                'K' => out.push_str(&number(hour % 12)),
                'k' => out.push_str(&number(if hour == 0 { 24 } else { hour })),
                'm' => out.push_str(&number(minute)),
                'a' => out.push_str(if hour < 12 { &self.am } else { &self.pm }),
                'B' => {
                    let index = (hour as usize) * 2 + usize::from(minute > 0);
                    out.push_str(self.day_periods.get(index).map(String::as_str).unwrap_or_default());
                }
                _ => {}
            }
        }
        out
    }
}

/// The locale identifier from POSIX environment values, in the order the C library reads them.
pub fn locale_from_environment(lc_all: Option<&str>, lc_time: Option<&str>, lang: Option<&str>) -> String {
    let value = [lc_all, lc_time, lang].into_iter().flatten().find(|value| !value.is_empty()).unwrap_or("en_US");
    let name = value.split(['.', '@']).next().unwrap_or_default();
    match name {
        "" | "C" | "POSIX" => "en_US".to_owned(),
        name => name.to_owned(),
    }
}

/// The user's locale identifier.
pub fn current_locale() -> String {
    #[cfg(windows)]
    if let Some(name) = system::user_locale() {
        return name;
    }
    let read = |name: &str| std::env::var(name).ok();
    locale_from_environment(read("LC_ALL").as_deref(), read("LC_TIME").as_deref(), read("LANG").as_deref())
}

/// `hour` (0-23) and `minute` written as the user writes a short time. Windows formats with the
/// user's own regional settings; elsewhere the user's locale picks Foundation's style.
pub fn short_time(hour: u32, minute: u32) -> String {
    #[cfg(windows)]
    if let Some(text) = system::system_short_time(None, hour, minute) {
        return text;
    }
    style(&current_locale()).format(hour, minute)
}

#[cfg(windows)]
pub use system::system_short_time;

#[cfg(windows)]
mod system {
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::Globalization::{GetTimeFormatEx, GetUserDefaultLocaleName, TIME_NOSECONDS};
    use windows::core::PCWSTR;

    const LOCALE_NAME_MAX_LENGTH: usize = 85;

    pub(super) fn user_locale() -> Option<String> {
        let mut buffer = [0u16; LOCALE_NAME_MAX_LENGTH];
        // SAFETY: the buffer holds LOCALE_NAME_MAX_LENGTH wide characters, as the call requires.
        let length = unsafe { GetUserDefaultLocaleName(&mut buffer) };
        (length > 1).then(|| String::from_utf16_lossy(&buffer[..length as usize - 1]))
    }

    /// Windows' own short time for `locale` (`en-GB`), or for the user's settings when `None`.
    pub fn system_short_time(locale: Option<&str>, hour: u32, minute: u32) -> Option<String> {
        let time = SYSTEMTIME {
            wYear: 2000,
            wMonth: 1,
            wDay: 1,
            wHour: hour as u16,
            wMinute: minute as u16,
            ..Default::default()
        };
        let name: Option<Vec<u16>> = locale.map(|locale| locale.encode_utf16().chain(Some(0)).collect());
        let name_pointer = name.as_ref().map_or(PCWSTR::null(), |name| PCWSTR(name.as_ptr()));
        let mut buffer = [0u16; 128];
        // SAFETY: the locale name is a live NUL-terminated wide string or null for the user default,
        // the time is a valid SYSTEMTIME, and the output buffer's length is passed with it.
        let length =
            unsafe { GetTimeFormatEx(name_pointer, TIME_NOSECONDS, Some(&time), PCWSTR::null(), Some(&mut buffer)) };
        (length > 1).then(|| String::from_utf16_lossy(&buffer[..length as usize - 1]))
    }
}
