//! Weekly time windows for downloading and speed limits.

use chrono::{Datelike, Timelike};

use crate::models::{ScheduleAction, ScheduleEntry, Settings};

/// What the schedule asks for right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub may_run: bool,
    /// Overrides the normal speed limit.
    pub limit: Option<u64>,
}

pub fn now(s: &Settings) -> Plan {
    let t = chrono::Local::now();
    at(s, t.weekday().num_days_from_monday() as u8, (t.hour() * 60 + t.minute()) as u16)
}

/// `day` is 0 for Monday; `minute` counts from midnight.
pub fn at(s: &Settings, day: u8, minute: u16) -> Plan {
    if !s.schedule_enabled {
        return Plan { may_run: true, limit: None };
    }
    let of = |a: ScheduleAction| s.schedule.iter().filter(move |e| e.enabled && e.action == a);
    let inside = |e: &&ScheduleEntry| is_inside(e, day, minute);
    Plan {
        may_run: of(ScheduleAction::Download).next().is_none()
            || of(ScheduleAction::Download).any(|e| inside(&e)),
        limit: of(ScheduleAction::Limit).find(inside).map(|e| e.limit),
    }
}

fn is_inside(e: &ScheduleEntry, day: u8, minute: u16) -> bool {
    let on = |d: u8| e.days & (1 << d) != 0;
    if e.start < e.end {
        on(day) && (e.start..e.end).contains(&minute)
    } else {
        // Runs past midnight, so it may have started yesterday.
        (on(day) && minute >= e.start) || (on((day + 6) % 7) && minute < e.end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(days: u8, start: u16, end: u16, action: ScheduleAction) -> ScheduleEntry {
        ScheduleEntry { enabled: true, days, start, end, action, limit: 1000 }
    }

    #[test]
    fn windows() {
        let mut s = Settings {
            // Monday 23:00 to Tuesday 06:00.
            schedule: vec![entry(1, 23 * 60, 6 * 60, ScheduleAction::Download)],
            ..Default::default()
        };
        assert!(at(&s, 3, 0).may_run, "disabled schedule never blocks");
        s.schedule_enabled = true;
        assert!(at(&s, 0, 23 * 60).may_run);
        assert!(at(&s, 1, 5 * 60).may_run);
        assert!(!at(&s, 1, 6 * 60).may_run);
        assert!(!at(&s, 0, 5 * 60).may_run, "Monday morning belongs to Sunday");

        s.schedule = vec![entry(0x7f, 9 * 60, 17 * 60, ScheduleAction::Limit)];
        assert_eq!(at(&s, 2, 600), Plan { may_run: true, limit: Some(1000) });
        assert_eq!(at(&s, 2, 17 * 60).limit, None);
    }
}
