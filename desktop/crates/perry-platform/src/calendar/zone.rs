use std::path::Path;

pub(crate) fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month = i64::from(month);
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

pub(crate) fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_index + 2) / 5 + 1) as u32;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

pub(crate) fn weekday(days: i64) -> u32 {
    (days + 4).rem_euclid(7) as u32
}

pub(crate) fn days_in_month(year: i64, month: u32) -> u32 {
    let next = if month == 12 { days_from_civil(year + 1, 1, 1) } else { days_from_civil(year, month + 1, 1) };
    (next - days_from_civil(year, month, 1)) as u32
}

#[derive(Debug, Clone, PartialEq)]
enum RuleDay {
    MonthWeekDay { month: u32, week: u32, day: u32 },
    Julian(u32),
    ZeroBased(u32),
}

#[derive(Debug, Clone, PartialEq)]
struct PosixRule {
    standard: i64,
    daylight: Option<(i64, RuleDay, i64, RuleDay, i64)>,
}

fn parse_name(text: &str) -> Option<&str> {
    if let Some(rest) = text.strip_prefix('<') {
        return Some(&rest[rest.find('>')? + 1..]);
    }
    let end = text.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(text.len());
    (end >= 3).then(|| &text[end..])
}

fn parse_time(text: &str) -> Option<(i64, &str)> {
    let (sign, text) = match text.as_bytes().first() {
        Some(b'-') => (-1, &text[1..]),
        Some(b'+') => (1, &text[1..]),
        _ => (1, text),
    };
    let end = text.find(|c: char| !c.is_ascii_digit() && c != ':').unwrap_or(text.len());
    let mut seconds = 0i64;
    for (index, part) in text[..end].split(':').enumerate() {
        let value: i64 = part.parse().ok()?;
        seconds += value * [3600, 60, 1].get(index)?;
    }
    Some((sign * seconds, &text[end..]))
}

fn parse_rule_day(text: &str) -> Option<(RuleDay, i64, &str)> {
    let end = text.find(',').unwrap_or(text.len());
    let (date, rest) = (&text[..end], &text[end..]);
    let (date, time) = match date.split_once('/') {
        Some((date, time)) => (date, parse_time(time)?.0),
        None => (date, 7200),
    };
    let day = if let Some(spec) = date.strip_prefix('M') {
        let mut parts = spec.split('.').map(|part| part.parse::<u32>().ok());
        RuleDay::MonthWeekDay { month: parts.next()??, week: parts.next()??, day: parts.next()?? }
    } else if let Some(julian) = date.strip_prefix('J') {
        RuleDay::Julian(julian.parse().ok()?)
    } else {
        RuleDay::ZeroBased(date.parse().ok()?)
    };
    Some((day, time, rest))
}

fn parse_posix(text: &str) -> Option<PosixRule> {
    let rest = parse_name(text)?;
    let (offset, rest) = parse_time(rest)?;
    let standard = -offset;
    if rest.is_empty() {
        return Some(PosixRule { standard, daylight: None });
    }
    let rest = parse_name(rest)?;
    let (daylight, rest) = match parse_time(rest) {
        Some((offset, rest)) => (-offset, rest),
        None => (standard + 3600, rest),
    };
    let rest = rest.strip_prefix(',')?;
    let (start, start_time, rest) = parse_rule_day(rest)?;
    let (end, end_time, _) = parse_rule_day(rest.strip_prefix(',')?)?;
    Some(PosixRule { standard, daylight: Some((daylight, start, start_time, end, end_time)) })
}

fn rule_day(year: i64, day: &RuleDay) -> i64 {
    match *day {
        RuleDay::MonthWeekDay { month, week, day } => {
            let first = days_from_civil(year, month, 1);
            let mut date = first + i64::from((day + 7 - weekday(first)) % 7) + 7 * i64::from(week.saturating_sub(1));
            while date >= first + i64::from(days_in_month(year, month)) {
                date -= 7;
            }
            date
        }
        RuleDay::Julian(n) => {
            let leap = days_in_month(year, 2) == 29;
            days_from_civil(year, 1, 1) + i64::from(n) - 1 + i64::from(leap && n >= 60)
        }
        RuleDay::ZeroBased(n) => days_from_civil(year, 1, 1) + i64::from(n),
    }
}

impl PosixRule {
    fn offset_at(&self, utc: i64) -> i64 {
        let Some((daylight, start, start_time, end, end_time)) = &self.daylight else { return self.standard };
        let year = civil_from_days((utc + self.standard).div_euclid(86_400)).0;
        let begins = rule_day(year, start) * 86_400 + start_time - self.standard;
        let ends = rule_day(year, end) * 86_400 + end_time - daylight;
        let in_daylight = if begins < ends { utc >= begins && utc < ends } else { utc >= begins || utc < ends };
        if in_daylight { *daylight } else { self.standard }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Zone {
    transitions: Vec<(i64, i64)>,
    initial: i64,
    rule: Option<PosixRule>,
}

impl Zone {
    pub(crate) fn utc() -> Self {
        Self { transitions: Vec::new(), initial: 0, rule: None }
    }

    pub(crate) fn parse(data: &[u8]) -> Option<Self> {
        let header = |at: usize| -> Option<(u8, [usize; 6])> {
            let bytes = data.get(at..at + 44)?;
            if &bytes[..4] != b"TZif" {
                return None;
            }
            let count = |index: usize| {
                let start = 20 + index * 4;
                u32::from_be_bytes(bytes[start..start + 4].try_into().unwrap()) as usize
            };
            Some((bytes[4], [count(0), count(1), count(2), count(3), count(4), count(5)]))
        };
        let (version, counts) = header(0)?;
        let block = |counts: [usize; 6], width: usize| {
            let [utc_count, std_count, leap_count, time_count, type_count, char_count] = counts;
            time_count * width + time_count + type_count * 6 + char_count + leap_count * (width + 4) + std_count + utc_count
        };
        let (start, counts, width) = if version >= b'2' {
            let second = 44 + block(counts, 4);
            (second + 44, header(second)?.1, 8)
        } else {
            (44, counts, 4)
        };
        let [_, _, _, time_count, type_count, _] = counts;
        let times = data.get(start..start + time_count * width)?;
        let indices = data.get(start + time_count * width..start + time_count * (width + 1))?;
        let types_at = start + time_count * (width + 1);
        let types: Vec<i64> = (0..type_count)
            .map(|index| {
                let bytes = data.get(types_at + index * 6..types_at + index * 6 + 4)?;
                Some(i64::from(i32::from_be_bytes(bytes.try_into().ok()?)))
            })
            .collect::<Option<_>>()?;
        let transitions = (0..time_count)
            .map(|index| {
                let time = if width == 8 {
                    i64::from_be_bytes(times[index * 8..index * 8 + 8].try_into().ok()?)
                } else {
                    i64::from(i32::from_be_bytes(times[index * 4..index * 4 + 4].try_into().ok()?))
                };
                Some((time, *types.get(indices[index] as usize)?))
            })
            .collect::<Option<Vec<_>>>()?;
        let rule = (version >= b'2')
            .then(|| {
                let footer = data.get(start + block(counts, 8)..)?;
                let text = std::str::from_utf8(footer).ok()?.trim_matches('\n');
                parse_posix(text)
            })
            .flatten();
        Some(Self { transitions, initial: types.first().copied().unwrap_or(0), rule })
    }

    pub(crate) fn offset_at(&self, utc: i64) -> i64 {
        let from_rule = |fallback: i64| self.rule.as_ref().map_or(fallback, |rule| rule.offset_at(utc));
        match self.transitions.iter().rposition(|(at, _)| *at <= utc) {
            None if self.transitions.is_empty() => from_rule(self.initial),
            None => self.initial,
            Some(index) if index + 1 < self.transitions.len() => self.transitions[index].1,
            Some(index) => from_rule(self.transitions[index].1),
        }
    }

    pub(crate) fn to_utc(&self, local: i64) -> i64 {
        let before = self.offset_at(local - 86_400);
        let after = self.offset_at(local + 86_400);
        [local - before, local - after]
            .into_iter()
            .filter(|utc| local - self.offset_at(*utc) == *utc)
            .min()
            .unwrap_or(local - before)
    }
}

pub(crate) fn zone_name(tzid: &str) -> Option<String> {
    let name = match tzid.find("freeassociation.sourceforge.net/") {
        Some(at) => {
            let rest = &tzid[at + "freeassociation.sourceforge.net/".len()..];
            rest.strip_prefix("Tzfile/").unwrap_or(rest)
        }
        None => tzid,
    };
    let valid = !name.is_empty()
        && name.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-' | '/'));
    valid.then(|| name.to_owned())
}

pub(crate) fn load(zoneinfo: &Path, tzid: &str) -> Option<Zone> {
    Zone::parse(&std::fs::read(zoneinfo.join(zone_name(tzid)?)).ok()?)
}

pub(crate) fn local(zoneinfo: &Path) -> Zone {
    std::env::var("TZ")
        .ok()
        .and_then(|tz| load(zoneinfo, tz.trim_start_matches(':')))
        .or_else(|| Zone::parse(&std::fs::read("/etc/localtime").ok()?))
        .unwrap_or_else(Zone::utc)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn berlin() -> Zone {
        Zone { transitions: Vec::new(), initial: 3600, rule: parse_posix("CET-1CEST,M3.5.0,M10.5.0/3") }
    }

    #[test]
    fn civil_dates_round_trip_and_weekdays_are_right() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2026, 11, 12), 20_769);
        assert_eq!(civil_from_days(20_769), (2026, 11, 12));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert_eq!(weekday(days_from_civil(2026, 11, 12)), 4);
        assert_eq!(days_in_month(2028, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
        for days in -800_000..-799_000 {
            let (year, month, day) = civil_from_days(days);
            assert_eq!(days_from_civil(year, month, day), days);
        }
    }

    #[test]
    fn posix_rules_give_daylight_time_between_their_dates() {
        let zone = berlin();
        let utc = |year, month, day, hour: i64| days_from_civil(year, month, day) * 86_400 + hour * 3600;
        assert_eq!(zone.offset_at(utc(2026, 1, 15, 12)), 3600);
        assert_eq!(zone.offset_at(utc(2026, 7, 1, 12)), 7200);
        assert_eq!(zone.offset_at(utc(2026, 3, 29, 0)), 3600);
        assert_eq!(zone.offset_at(utc(2026, 3, 29, 1)), 7200);
        assert_eq!(zone.offset_at(utc(2026, 10, 25, 0)), 7200);
        assert_eq!(zone.offset_at(utc(2026, 10, 25, 1)), 3600);
        assert_eq!(zone.to_utc(utc(2026, 7, 1, 10)), utc(2026, 7, 1, 8));
        assert_eq!(zone.to_utc(utc(2026, 12, 1, 10)), utc(2026, 12, 1, 9));
        let sydney = parse_posix("AEST-10AEDT,M10.1.0,M4.1.0/3").unwrap();
        assert_eq!(sydney.offset_at(utc(2026, 1, 15, 0)), 11 * 3600);
        assert_eq!(sydney.offset_at(utc(2026, 7, 15, 0)), 10 * 3600);
        assert_eq!(parse_posix("<+0530>-5:30").unwrap().offset_at(0), 5 * 3600 + 1800);
        assert_eq!(parse_posix("EST5EDT,M3.2.0,M11.1.0").unwrap().offset_at(utc(2026, 7, 1, 12)), -4 * 3600);
    }

    #[test]
    fn a_tzif_file_is_read_with_its_footer() {
        let mut data = Vec::new();
        let header = |data: &mut Vec<u8>, version: u8, times: u32, types: u32, chars: u32| {
            data.extend_from_slice(b"TZif");
            data.push(version);
            data.extend_from_slice(&[0; 15]);
            for count in [0, 0, 0, times, types, chars] {
                data.extend_from_slice(&u32::to_be_bytes(count));
            }
        };
        header(&mut data, b'2', 1, 2, 8);
        data.extend_from_slice(&i32::to_be_bytes(1_000_000));
        data.push(1);
        for offset in [0i32, 3600] {
            data.extend_from_slice(&offset.to_be_bytes());
            data.extend_from_slice(&[0, 0]);
        }
        data.extend_from_slice(b"UTC\0CET\0");
        header(&mut data, b'2', 1, 2, 8);
        data.extend_from_slice(&i64::to_be_bytes(2_000_000));
        data.push(1);
        for offset in [0i32, 3600] {
            data.extend_from_slice(&offset.to_be_bytes());
            data.extend_from_slice(&[0, 0]);
        }
        data.extend_from_slice(b"UTC\0CET\0");
        data.extend_from_slice(b"\nCET-1CEST,M3.5.0,M10.5.0/3\n");
        let zone = Zone::parse(&data).unwrap();
        assert_eq!(zone.offset_at(0), 0);
        assert_eq!(zone.offset_at(2_000_000), 3600);
        let summer = days_from_civil(2030, 7, 1) * 86_400;
        assert_eq!(zone.offset_at(summer), 7200);
        assert_eq!(Zone::parse(b"not a zone"), None);
    }

    #[test]
    fn zone_names_cannot_leave_the_zoneinfo_folder() {
        assert_eq!(zone_name("Europe/Berlin").as_deref(), Some("Europe/Berlin"));
        assert_eq!(zone_name("/freeassociation.sourceforge.net/Tzfile/Europe/Berlin").as_deref(), Some("Europe/Berlin"));
        assert_eq!(zone_name("/freeassociation.sourceforge.net/America/New_York").as_deref(), Some("America/New_York"));
        assert_eq!(zone_name("Etc/GMT+5").as_deref(), Some("Etc/GMT+5"));
        for hostile in ["../../etc/shadow", "/etc/shadow", "Europe/../../x", "Europe//Berlin", "W. Europe Standard Time", ""] {
            assert_eq!(zone_name(hostile), None, "{hostile}");
        }
    }
}
