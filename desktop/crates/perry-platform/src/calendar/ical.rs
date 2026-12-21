use std::collections::BTreeMap;
use std::path::Path;

use super::CalendarEvent;
use super::zone::{Zone, civil_from_days, days_from_civil, days_in_month, load, local};

const MAX_INSTANCES: usize = 10_000;
const MAX_EVENT_DAYS: i64 = 400;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Moment {
    Date { days: i64 },
    Utc { seconds: i64 },
    Local { seconds: i64, tzid: Option<String> },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct VEvent {
    pub uid: String,
    pub summary: Option<String>,
    pub location: Option<String>,
    pub start: Option<Moment>,
    pub end: Option<Moment>,
    pub duration: Option<i64>,
    pub rrule: Option<String>,
    pub exdates: Vec<Moment>,
    pub recurrence_id: Option<Moment>,
    pub cancelled: bool,
}

pub(crate) fn unfold(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(continued) = raw.strip_prefix(' ').or_else(|| raw.strip_prefix('\t'))
            && let Some(last) = lines.last_mut()
        {
            last.push_str(continued);
            continue;
        }
        lines.push(raw.to_owned());
    }
    lines
}

pub(crate) fn unescape(value: &str) -> String {
    let mut text = String::with_capacity(value.len());
    let mut characters = value.chars();
    while let Some(c) = characters.next() {
        if c != '\\' {
            text.push(c);
            continue;
        }
        match characters.next() {
            Some('n' | 'N') => text.push('\n'),
            Some(other) => text.push(other),
            None => text.push('\\'),
        }
    }
    text
}

fn split_property(line: &str) -> Option<(String, BTreeMap<String, String>, &str)> {
    let mut in_quotes = false;
    let colon = line.char_indices().find(|(_, c)| {
        if *c == '"' {
            in_quotes = !in_quotes;
        }
        *c == ':' && !in_quotes
    })?.0;
    let (head, value) = (&line[..colon], &line[colon + 1..]);
    let mut parts = head.split(';');
    let name = parts.next()?.to_ascii_uppercase();
    let parameters = parts
        .filter_map(|part| {
            let (key, value) = part.split_once('=')?;
            Some((key.to_ascii_uppercase(), value.trim_matches('"').to_owned()))
        })
        .collect();
    Some((name, parameters, value))
}

fn digits(text: &str, range: std::ops::Range<usize>) -> Option<i64> {
    let part = text.get(range)?;
    part.bytes().all(|byte| byte.is_ascii_digit()).then(|| part.parse().ok()).flatten()
}

pub(crate) fn parse_moment(value: &str, parameters: &BTreeMap<String, String>) -> Option<Moment> {
    let value = value.trim();
    let days = days_from_civil(digits(value, 0..4)?, digits(value, 4..6)? as u32, digits(value, 6..8)? as u32);
    if value.len() == 8 || parameters.get("VALUE").is_some_and(|kind| kind.eq_ignore_ascii_case("DATE")) {
        return Some(Moment::Date { days });
    }
    if value.as_bytes().get(8) != Some(&b'T') {
        return None;
    }
    let seconds = days * 86_400 + digits(value, 9..11)? * 3600 + digits(value, 11..13)? * 60 + digits(value, 13..15)?;
    match &value[15..] {
        "Z" => Some(Moment::Utc { seconds }),
        "" => Some(Moment::Local { seconds, tzid: parameters.get("TZID").cloned() }),
        _ => None,
    }
}

pub(crate) fn parse_duration(value: &str) -> Option<i64> {
    let (sign, rest) = match value.trim().strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, value.trim().trim_start_matches('+')),
    };
    let rest = rest.strip_prefix('P')?;
    let mut seconds = 0i64;
    let mut number = String::new();
    let mut in_time = false;
    for c in rest.chars() {
        match c {
            '0'..='9' => number.push(c),
            'T' => in_time = true,
            unit => {
                let amount: i64 = number.parse().ok()?;
                number.clear();
                seconds += amount
                    * match (unit, in_time) {
                        ('W', false) => 604_800,
                        ('D', false) => 86_400,
                        ('H', true) => 3600,
                        ('M', true) => 60,
                        ('S', true) => 1,
                        _ => return None,
                    };
            }
        }
    }
    number.is_empty().then_some(sign * seconds)
}

pub(crate) fn parse_events(text: &str) -> Vec<VEvent> {
    let mut events = Vec::new();
    let mut current: Option<VEvent> = None;
    let mut nested = 0usize;
    for line in unfold(text) {
        let Some((name, parameters, value)) = split_property(&line) else { continue };
        match (name.as_str(), value.trim().to_ascii_uppercase().as_str()) {
            ("BEGIN", "VEVENT") if current.is_none() => current = Some(VEvent::default()),
            ("BEGIN", _) if current.is_some() => nested += 1,
            ("END", "VEVENT") if nested == 0 => events.extend(current.take()),
            ("END", _) if current.is_some() => nested = nested.saturating_sub(1),
            _ => {}
        }
        let Some(event) = current.as_mut().filter(|_| nested == 0) else { continue };
        match name.as_str() {
            "UID" => event.uid = value.trim().to_owned(),
            "SUMMARY" => event.summary = Some(unescape(value)),
            "LOCATION" => event.location = Some(unescape(value)),
            "DTSTART" => event.start = parse_moment(value, &parameters),
            "DTEND" => event.end = parse_moment(value, &parameters),
            "DURATION" => event.duration = parse_duration(value),
            "RRULE" => event.rrule = Some(value.trim().to_owned()),
            "EXDATE" => event.exdates.extend(value.split(',').filter_map(|date| parse_moment(date, &parameters))),
            "RECURRENCE-ID" => event.recurrence_id = parse_moment(value, &parameters),
            "STATUS" => event.cancelled = value.trim().eq_ignore_ascii_case("CANCELLED"),
            _ => {}
        }
    }
    events
}

pub(crate) struct Zones<'a> {
    zoneinfo: &'a Path,
    local: Zone,
    loaded: BTreeMap<String, Zone>,
}

impl<'a> Zones<'a> {
    pub(crate) fn new(zoneinfo: &'a Path) -> Self {
        Self { zoneinfo, local: local(zoneinfo), loaded: BTreeMap::new() }
    }

    #[cfg(test)]
    pub(crate) fn with_local(zoneinfo: &'a Path, local: Zone) -> Self {
        Self { zoneinfo, local, loaded: BTreeMap::new() }
    }

    fn zone(&mut self, tzid: Option<&str>) -> &Zone {
        let Some(tzid) = tzid else { return &self.local };
        if !self.loaded.contains_key(tzid) {
            let zone = load(self.zoneinfo, tzid).unwrap_or_else(|| self.local.clone());
            self.loaded.insert(tzid.to_owned(), zone);
        }
        &self.loaded[tzid]
    }

    pub(crate) fn utc(&mut self, moment: &Moment) -> i64 {
        match moment {
            Moment::Date { days } => self.local.to_utc(days * 86_400),
            Moment::Utc { seconds } => *seconds,
            Moment::Local { seconds, tzid } => self.zone(tzid.as_deref()).to_utc(*seconds),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Frequency {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Rule {
    frequency: Frequency,
    interval: i64,
    count: Option<usize>,
    until: Option<Moment>,
    by_day: Vec<(Option<i64>, u32)>,
    by_month_day: Vec<i64>,
    by_month: Vec<u32>,
}

fn weekday_number(code: &str) -> Option<u32> {
    ["SU", "MO", "TU", "WE", "TH", "FR", "SA"].iter().position(|day| *day == code).map(|index| index as u32)
}

pub(crate) fn parse_rule(text: &str) -> Option<Rule> {
    let mut rule = Rule {
        frequency: Frequency::Daily,
        interval: 1,
        count: None,
        until: None,
        by_day: Vec::new(),
        by_month_day: Vec::new(),
        by_month: Vec::new(),
    };
    let mut frequency = None;
    for part in text.split(';').filter(|part| !part.is_empty()) {
        let (key, value) = part.split_once('=')?;
        match key.to_ascii_uppercase().as_str() {
            "FREQ" => {
                frequency = Some(match value.to_ascii_uppercase().as_str() {
                    "DAILY" => Frequency::Daily,
                    "WEEKLY" => Frequency::Weekly,
                    "MONTHLY" => Frequency::Monthly,
                    "YEARLY" => Frequency::Yearly,
                    _ => return None,
                })
            }
            "INTERVAL" => rule.interval = value.parse().ok().filter(|interval: &i64| *interval > 0)?,
            "COUNT" => rule.count = Some(value.parse().ok()?),
            "UNTIL" => rule.until = Some(parse_moment(value, &BTreeMap::new())?),
            "BYDAY" => {
                for day in value.split(',') {
                    let day = day.trim().to_ascii_uppercase();
                    let split = day.len().checked_sub(2)?;
                    let (ordinal, code) = (day.get(..split)?, day.get(split..)?);
                    let ordinal = if ordinal.is_empty() { None } else { Some(ordinal.parse::<i64>().ok()?) };
                    rule.by_day.push((ordinal, weekday_number(code)?));
                }
            }
            "BYMONTHDAY" => {
                rule.by_month_day = value.split(',').map(|day| day.trim().parse().ok()).collect::<Option<_>>()?
            }
            "BYMONTH" => rule.by_month = value.split(',').map(|month| month.trim().parse().ok()).collect::<Option<_>>()?,
            "WKST" => {}
            _ => return None,
        }
    }
    rule.frequency = frequency?;
    Some(rule)
}

fn month_days(rule: &Rule, year: i64, month: u32, start_day: u32) -> Vec<u32> {
    let length = days_in_month(year, month);
    let first = days_from_civil(year, month, 1);
    let mut days: Vec<u32> = Vec::new();
    for day in &rule.by_month_day {
        let resolved = if *day > 0 { *day } else { i64::from(length) + day + 1 };
        if (1..=i64::from(length)).contains(&resolved) {
            days.push(resolved as u32);
        }
    }
    for (ordinal, weekday) in &rule.by_day {
        let matching: Vec<u32> =
            (1..=length).filter(|day| super::zone::weekday(first + i64::from(*day) - 1) == *weekday).collect();
        match ordinal {
            None => days.extend(matching),
            Some(n) if *n > 0 => days.extend(matching.get(*n as usize - 1)),
            Some(n) => days.extend(matching.len().checked_sub(n.unsigned_abs() as usize).and_then(|index| matching.get(index))),
        }
    }
    if rule.by_month_day.is_empty() && rule.by_day.is_empty() && start_day <= length {
        days.push(start_day);
    }
    days.sort_unstable();
    days.dedup();
    days
}

fn first_period(rule: &Rule, start_days: i64, from_day: i64) -> i64 {
    if rule.count.is_some() || from_day <= start_days {
        return 0;
    }
    let (start_year, start_month, _) = civil_from_days(start_days);
    let (year, month, _) = civil_from_days(from_day);
    let elapsed = match rule.frequency {
        Frequency::Daily => from_day - start_days,
        Frequency::Weekly => (from_day - start_days) / 7,
        Frequency::Monthly => (year - start_year) * 12 + i64::from(month) - i64::from(start_month),
        Frequency::Yearly => year - start_year,
    };
    (elapsed / rule.interval - 1).max(0)
}

fn occurrence_days(rule: &Rule, start_days: i64, from_day: i64, mut stop: impl FnMut(i64) -> bool) -> Vec<i64> {
    let (start_year, start_month, start_day) = civil_from_days(start_days);
    let mut found = Vec::new();
    let mut period = first_period(rule, start_days, from_day);
    while found.len() < MAX_INSTANCES && period < 100_000 {
        let candidates: Vec<i64> = match rule.frequency {
            Frequency::Daily => vec![start_days + period * rule.interval],
            Frequency::Weekly => {
                let monday = start_days - i64::from((super::zone::weekday(start_days) + 6) % 7) + 7 * period * rule.interval;
                let weekdays: Vec<u32> = if rule.by_day.is_empty() {
                    vec![super::zone::weekday(start_days)]
                } else {
                    rule.by_day.iter().map(|(_, day)| *day).collect()
                };
                let mut days: Vec<i64> = weekdays.iter().map(|day| monday + i64::from((day + 6) % 7)).collect();
                days.sort_unstable();
                days.dedup();
                days
            }
            Frequency::Monthly => {
                let index = i64::from(start_month) - 1 + period * rule.interval;
                let (year, month) = (start_year + index.div_euclid(12), index.rem_euclid(12) as u32 + 1);
                month_days(rule, year, month, start_day)
                    .into_iter()
                    .map(|day| days_from_civil(year, month, day))
                    .collect()
            }
            Frequency::Yearly => {
                let year = start_year + period * rule.interval;
                let months = if rule.by_month.is_empty() { vec![start_month] } else { rule.by_month.clone() };
                let mut days: Vec<i64> = months
                    .into_iter()
                    .filter(|month| (1..=12).contains(month))
                    .flat_map(|month| {
                        month_days(rule, year, month, start_day).into_iter().map(move |day| days_from_civil(year, month, day))
                    })
                    .collect();
                days.sort_unstable();
                days
            }
        };
        for day in candidates.into_iter().filter(|day| *day >= start_days) {
            if stop(day) || rule.count.is_some_and(|count| found.len() >= count) {
                return found;
            }
            found.push(day);
        }
        period += 1;
    }
    found
}

fn moment_at_day(moment: &Moment, days: i64) -> Moment {
    match moment {
        Moment::Date { .. } => Moment::Date { days },
        Moment::Utc { seconds } => Moment::Utc { seconds: days * 86_400 + seconds.rem_euclid(86_400) },
        Moment::Local { seconds, tzid } => {
            Moment::Local { seconds: days * 86_400 + seconds.rem_euclid(86_400), tzid: tzid.clone() }
        }
    }
}

fn moment_days(moment: &Moment) -> i64 {
    match moment {
        Moment::Date { days } => *days,
        Moment::Utc { seconds } | Moment::Local { seconds, .. } => seconds.div_euclid(86_400),
    }
}

fn end_of(event: &VEvent, start: &Moment, zones: &mut Zones<'_>) -> i64 {
    let start_utc = zones.utc(start);
    if let Some(duration) = event.duration {
        return start_utc + duration;
    }
    match (&event.start, &event.end, start) {
        (Some(Moment::Date { days: first }), Some(Moment::Date { days: last }), Moment::Date { days }) => {
            zones.utc(&Moment::Date { days: days + (last - first) })
        }
        (Some(first), Some(last), _) => start_utc + (zones.utc(last) - zones.utc(first)),
        (Some(Moment::Date { .. }), None, Moment::Date { days }) => zones.utc(&Moment::Date { days: days + 1 }),
        _ => start_utc,
    }
}

fn overlaps(start: i64, end: i64, window: (i64, i64)) -> bool {
    if end > start { start < window.1 && end > window.0 } else { start >= window.0 && start < window.1 }
}

pub(crate) fn occurrences(
    events: &[VEvent],
    window: (i64, i64),
    calendar: &str,
    zones: &mut Zones<'_>,
) -> Vec<CalendarEvent> {
    let mut found = Vec::new();
    let overrides: Vec<&VEvent> = events.iter().filter(|event| event.recurrence_id.is_some()).collect();
    for event in events.iter().filter(|event| event.recurrence_id.is_none()) {
        let Some(start) = &event.start else { continue };
        let rule = event.rrule.as_deref().and_then(parse_rule);
        let starts: Vec<Moment> = match &rule {
            Some(rule) => {
                let until = rule.until.as_ref().map(|until| zones.utc(until));
                let from_day = window.0.div_euclid(86_400) - MAX_EVENT_DAYS;
                occurrence_days(rule, moment_days(start), from_day, |day| {
                    let at = zones.utc(&moment_at_day(start, day));
                    at >= window.1 || until.is_some_and(|until| at > until)
                })
                .into_iter()
                .map(|day| moment_at_day(start, day))
                .collect()
            }
            None => vec![start.clone()],
        };
        let excluded: Vec<i64> = event.exdates.iter().map(|date| zones.utc(date)).collect();
        let recurring = rule.is_some();
        for occurrence in starts {
            let at = zones.utc(&occurrence);
            if excluded.contains(&at) {
                continue;
            }
            let replacement = overrides.iter().find(|candidate| {
                candidate.uid == event.uid && candidate.recurrence_id.as_ref().is_some_and(|id| zones.utc(id) == at)
            });
            let (source, instance_start) = match replacement {
                Some(replacement) if replacement.cancelled => continue,
                Some(replacement) => (*replacement, replacement.start.clone().unwrap_or(occurrence)),
                None if event.cancelled => continue,
                None => (event, occurrence),
            };
            let start_utc = zones.utc(&instance_start);
            let end_utc = end_of(source, &instance_start, zones);
            if !overlaps(start_utc, end_utc, window) {
                continue;
            }
            found.push(CalendarEvent {
                id: if recurring { format!("{}@{at}", event.uid) } else { event.uid.clone() },
                title: source.summary.clone().filter(|title| !title.is_empty()).unwrap_or_else(|| "Untitled".to_owned()),
                start: start_utc as f64,
                end: end_utc as f64,
                all_day: matches!(instance_start, Moment::Date { .. }),
                location: source.location.clone().filter(|location| !location.is_empty()),
                calendar: calendar.to_owned(),
            });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::zone::tests::berlin;

    fn utc(year: i64, month: u32, day: u32, hour: i64, minute: i64) -> i64 {
        days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60
    }

    fn zones() -> Zones<'static> {
        Zones::with_local(Path::new("/nonexistent-zoneinfo"), berlin())
    }

    fn expand(text: &str, window: (i64, i64)) -> Vec<CalendarEvent> {
        occurrences(&parse_events(text), window, "Work", &mut zones())
    }

    fn starts(events: &[CalendarEvent]) -> Vec<i64> {
        events.iter().map(|event| event.start as i64).collect()
    }

    #[test]
    fn lines_unfold_and_text_unescapes() {
        let text = "BEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Lunch with\r\n  Sam\\, Kim\\nand Lee\r\nLOCATION;LANGUAGE=en:Caf\\;e\r\nDTSTART:20261112T120000Z\r\nBEGIN:VALARM\r\nSUMMARY:alarm\r\nEND:VALARM\r\nEND:VEVENT\r\n";
        let events = parse_events(text);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].summary.as_deref(), Some("Lunch with Sam, Kim\nand Lee"));
        assert_eq!(events[0].location.as_deref(), Some("Caf;e"));
        assert_eq!(events[0].start, Some(Moment::Utc { seconds: utc(2026, 11, 12, 12, 0) }));
    }

    #[test]
    fn moments_and_durations_parse() {
        let none = BTreeMap::new();
        let mut tz = BTreeMap::new();
        tz.insert("TZID".to_owned(), "Europe/Berlin".to_owned());
        assert_eq!(parse_moment("20261112", &none), Some(Moment::Date { days: days_from_civil(2026, 11, 12) }));
        assert_eq!(
            parse_moment("20261112T093000", &tz),
            Some(Moment::Local { seconds: utc(2026, 11, 12, 9, 30), tzid: Some("Europe/Berlin".into()) })
        );
        assert_eq!(parse_moment("2026111", &none), None);
        assert_eq!(parse_moment("20261112T0930", &none), None);
        assert_eq!(parse_duration("PT1H30M"), Some(5400));
        assert_eq!(parse_duration("P1W"), Some(604_800));
        assert_eq!(parse_duration("P1DT2H"), Some(93_600));
        assert_eq!(parse_duration("-PT15M"), Some(-900));
        assert_eq!(parse_duration("P1H"), None);
    }

    #[test]
    fn a_single_event_keeps_swift_defaults_and_overlap_rules() {
        let text = "BEGIN:VEVENT\nUID:one\nDTSTART:20261112T090000Z\nDTEND:20261112T100000Z\nLOCATION:\nEND:VEVENT\n";
        let day = (utc(2026, 11, 12, 0, 0), utc(2026, 11, 13, 0, 0));
        let events = expand(text, day);
        assert_eq!(
            events,
            [CalendarEvent {
                id: "one".into(),
                title: "Untitled".into(),
                start: utc(2026, 11, 12, 9, 0) as f64,
                end: utc(2026, 11, 12, 10, 0) as f64,
                all_day: false,
                location: None,
                calendar: "Work".into(),
            }]
        );
        assert!(expand(text, (utc(2026, 11, 12, 10, 0), utc(2026, 11, 13, 0, 0))).is_empty());
        assert_eq!(expand(text, (utc(2026, 11, 12, 9, 59), utc(2026, 11, 12, 9, 59) + 1)).len(), 1);
    }

    #[test]
    fn all_day_and_zoned_events_use_their_zones() {
        let text = "BEGIN:VEVENT\nUID:holiday\nSUMMARY:Holiday\nDTSTART;VALUE=DATE:20260701\nDTEND;VALUE=DATE:20260703\nEND:VEVENT\nBEGIN:VEVENT\nUID:standup\nDTSTART;TZID=/freeassociation.sourceforge.net/Europe/Berlin:20260701T093000\nDURATION:PT15M\nEND:VEVENT\n";
        let events = expand(text, (utc(2026, 6, 1, 0, 0), utc(2026, 8, 1, 0, 0)));
        assert_eq!(events.len(), 2);
        assert!(events[0].all_day);
        assert_eq!(events[0].start as i64, utc(2026, 6, 30, 22, 0));
        assert_eq!(events[0].end as i64, utc(2026, 7, 2, 22, 0));
        assert!(!events[1].all_day);
        assert_eq!(events[1].start as i64, utc(2026, 7, 1, 7, 30));
        assert_eq!(events[1].end as i64, utc(2026, 7, 1, 7, 45));
    }

    #[test]
    fn weekly_rules_expand_across_daylight_time_with_exdates_and_overrides() {
        let text = "BEGIN:VEVENT\nUID:sync\nSUMMARY:Sync\nDTSTART;TZID=Europe/Berlin:20261019T100000\nDTEND;TZID=Europe/Berlin:20261019T103000\nRRULE:FREQ=WEEKLY;BYDAY=MO,WE;COUNT=6\nEXDATE;TZID=Europe/Berlin:20261021T100000\nEND:VEVENT\nBEGIN:VEVENT\nUID:sync\nRECURRENCE-ID;TZID=Europe/Berlin:20261028T100000\nSUMMARY:Sync (moved)\nDTSTART;TZID=Europe/Berlin:20261028T150000\nDTEND;TZID=Europe/Berlin:20261028T153000\nEND:VEVENT\nBEGIN:VEVENT\nUID:sync\nRECURRENCE-ID;TZID=Europe/Berlin:20261102T100000\nSTATUS:CANCELLED\nDTSTART;TZID=Europe/Berlin:20261102T100000\nEND:VEVENT\n";
        let events = expand(text, (utc(2026, 10, 1, 0, 0), utc(2026, 12, 1, 0, 0)));
        assert_eq!(
            starts(&events),
            [utc(2026, 10, 19, 8, 0), utc(2026, 10, 26, 9, 0), utc(2026, 10, 28, 14, 0), utc(2026, 11, 4, 9, 0)]
        );
        assert_eq!(events[2].title, "Sync (moved)");
        assert_eq!(events[0].id, format!("sync@{}", utc(2026, 10, 19, 8, 0)));
        assert_eq!(events[1].end as i64 - events[1].start as i64, 1800);
    }

    #[test]
    fn monthly_and_yearly_rules_follow_rfc_5545() {
        let last_friday = "BEGIN:VEVENT\nUID:m\nDTSTART:20260130T120000Z\nRRULE:FREQ=MONTHLY;BYDAY=-1FR;UNTIL=20260501T000000Z\nEND:VEVENT\n";
        assert_eq!(
            starts(&expand(last_friday, (utc(2026, 1, 1, 0, 0), utc(2027, 1, 1, 0, 0)))),
            [utc(2026, 1, 30, 12, 0), utc(2026, 2, 27, 12, 0), utc(2026, 3, 27, 12, 0), utc(2026, 4, 24, 12, 0)]
        );
        let thirty_first = "BEGIN:VEVENT\nUID:t\nDTSTART:20260131T080000Z\nRRULE:FREQ=MONTHLY;COUNT=3\nEND:VEVENT\n";
        assert_eq!(
            starts(&expand(thirty_first, (utc(2026, 1, 1, 0, 0), utc(2027, 1, 1, 0, 0)))),
            [utc(2026, 1, 31, 8, 0), utc(2026, 3, 31, 8, 0), utc(2026, 5, 31, 8, 0)]
        );
        let birthday = "BEGIN:VEVENT\nUID:b\nDTSTART;VALUE=DATE:20200229\nRRULE:FREQ=YEARLY\nEND:VEVENT\n";
        let leap = expand(birthday, (utc(2026, 1, 1, 0, 0), utc(2029, 1, 1, 0, 0)));
        assert_eq!(starts(&leap), [utc(2028, 2, 28, 23, 0)]);
        let every_other_day = "BEGIN:VEVENT\nUID:d\nDTSTART:20261101T060000Z\nRRULE:FREQ=DAILY;INTERVAL=2\nEND:VEVENT\n";
        assert_eq!(
            starts(&expand(every_other_day, (utc(2026, 11, 4, 0, 0), utc(2026, 11, 9, 0, 0)))),
            [utc(2026, 11, 5, 6, 0), utc(2026, 11, 7, 6, 0)]
        );
    }

    #[test]
    fn unsupported_rules_show_only_the_first_occurrence() {
        assert_eq!(parse_rule("FREQ=MONTHLY;BYDAY=MO,TU;BYSETPOS=-1"), None);
        assert_eq!(parse_rule("FREQ=HOURLY"), None);
        assert_eq!(parse_rule("INTERVAL=2"), None);
        let text = "BEGIN:VEVENT\nUID:x\nDTSTART:20261102T090000Z\nRRULE:FREQ=MINUTELY\nEND:VEVENT\n";
        assert_eq!(starts(&expand(text, (utc(2026, 11, 1, 0, 0), utc(2026, 12, 1, 0, 0)))), [utc(2026, 11, 2, 9, 0)]);
    }

    #[test]
    fn an_endless_rule_stops_at_the_window() {
        let text = "BEGIN:VEVENT\nUID:e\nDTSTART:19700101T000000Z\nRRULE:FREQ=DAILY\nEND:VEVENT\n";
        let events = expand(text, (utc(2026, 11, 12, 0, 0), utc(2026, 11, 26, 0, 0)));
        assert_eq!(events.len(), 14);
    }
}
