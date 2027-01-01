//! The kind of a schedule's When, and the fields each kind shows. The saved
//! format is the cron line: a kind is only how the page shows it.
use super::{at_of, days_of, week_of};
use skiff_client::schedule::{When, when::ALL_DAYS};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Kind {
    #[default]
    Daily,
    Weekdays,
    Weekly,
    Monthly,
    Interval,
    Continuous,
    Custom,
}

pub(super) const KINDS: [Kind; 7] = [
    Kind::Daily,
    Kind::Weekdays,
    Kind::Weekly,
    Kind::Monthly,
    Kind::Interval,
    Kind::Continuous,
    Kind::Custom,
];

/// The interval values of each unit: they divide the hour or the day evenly.
pub(super) const MINUTES: [i64; 5] = [5, 10, 15, 20, 30];
pub(super) const HOURS: [i64; 7] = [1, 2, 3, 4, 6, 8, 12];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unit {
    Minutes,
    Hours,
}

impl Unit {
    pub(super) fn id(self) -> &'static str {
        match self {
            Unit::Minutes => "minutes",
            Unit::Hours => "hours",
        }
    }

    pub(super) fn values(self) -> &'static [i64] {
        match self {
            Unit::Minutes => &MINUTES,
            Unit::Hours => &HOURS,
        }
    }
}

/// An interval as its number and unit: 30 minutes, 2 hours.
pub(super) fn amount(minutes: u32) -> (i64, Unit) {
    if minutes < 60 {
        (minutes.into(), Unit::Minutes)
    } else {
        ((minutes / 60).into(), Unit::Hours)
    }
}

/// The minutes of `n` units. `None`: not an interval value.
pub(super) fn minutes_of(n: i64, unit: Unit) -> Option<u32> {
    let n = *unit.values().iter().find(|v| **v == n)? as u32;
    Some(match unit {
        Unit::Minutes => n,
        Unit::Hours => n * 60,
    })
}

impl Kind {
    pub(super) fn id(self) -> &'static str {
        match self {
            Kind::Daily => "daily",
            Kind::Weekdays => "weekdays",
            Kind::Weekly => "weekly",
            Kind::Monthly => "monthly",
            Kind::Interval => "interval",
            Kind::Continuous => "continuous",
            Kind::Custom => "custom",
        }
    }

    pub(super) fn from_id(id: &str) -> Option<Kind> {
        KINDS.into_iter().find(|k| k.id() == id)
    }

    /// The kind a saved schedule shows.
    pub(super) fn of(continuous: bool, cron: &str) -> Kind {
        if continuous {
            return Kind::Continuous;
        }
        match When::from_cron(cron) {
            When::Day { .. } => Kind::Daily,
            When::Weekday { .. } => Kind::Weekdays,
            When::Week { .. } => Kind::Weekly,
            When::Month { .. } => Kind::Monthly,
            When::Interval { .. } => Kind::Interval,
            When::Custom(_) => Kind::Custom,
        }
    }

    /// The shape of this kind, with the time and days that carry over from `w`.
    /// A shape that is already of the kind stays as it is.
    pub(super) fn shape(self, w: &When) -> When {
        let at = at_of(w);
        let days = days_of(w);
        match (self, w) {
            (Kind::Daily, _) => When::Day { at },
            (Kind::Weekdays, _) => When::Weekday { at },
            // A week starts with Monday. A week of Monday to Friday keeps its days.
            (Kind::Weekly, _) => week_of(if days == ALL_DAYS { 1 << 1 } else { days }, at),
            (Kind::Monthly, When::Month { .. }) | (Kind::Interval, When::Interval { .. }) => {
                w.clone()
            }
            (Kind::Monthly, _) => When::Month { day: 1, at },
            (Kind::Interval, _) => When::Interval {
                minutes: 60,
                window: None,
                days,
            },
            (Kind::Continuous, _) => w.clone(),
            (Kind::Custom, _) => When::Custom(w.cron()),
        }
    }

    /// The shape the page edits: a Custom page keeps the line as the person wrote it.
    pub(super) fn when(self, cron: &str) -> When {
        if self == Kind::Custom {
            When::Custom(cron.to_owned())
        } else {
            When::from_cron(cron)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{with_at, with_days};
    use super::*;

    /// The line the page saves after each field of `kind` gets the value it shows.
    fn saved(kind: Kind, cron: &str) -> String {
        let w = kind.when(cron);
        let w = kind.shape(&w);
        let w = match &w {
            When::Day { .. } | When::Weekday { .. } => with_at(&w, at_of(&w)),
            When::Week { .. } => with_at(&with_days(&w, days_of(&w)), at_of(&w)),
            When::Month { day, .. } => When::Month {
                day: *day,
                at: at_of(&w),
            },
            When::Interval {
                minutes,
                window,
                days,
            } => {
                let (n, unit) = amount(*minutes);
                When::Interval {
                    minutes: minutes_of(n, unit).expect("an interval value"),
                    window: *window,
                    days: *days,
                }
            }
            When::Custom(_) => w.clone(),
        };
        w.cron()
    }

    /// Every cadence the old When menu made loads into its kind and saves
    /// the same cron line.
    #[test]
    fn each_saved_cadence_loads_into_its_kind_and_saves_unchanged() {
        let mut table = vec![
            ("0 9 * * *", Kind::Daily),
            ("30 1 * * *", Kind::Daily),
            ("0 8 * * 1-5", Kind::Weekdays),
            ("0 9 * * 1,4", Kind::Weekly),
            ("15 18 * * 0", Kind::Weekly),
            ("0 6 1 * *", Kind::Monthly),
            ("45 3 28 * *", Kind::Monthly),
            ("*/30 9-17 * * 1-5", Kind::Interval),
            ("0 9-17/2 * * *", Kind::Interval),
            ("0 9-17 * * 1,3", Kind::Interval),
            ("0 9 1,15 * *", Kind::Custom),
            ("7 */5 * * 2", Kind::Custom),
            ("*/7 * * * *", Kind::Custom),
            ("@hourly", Kind::Custom),
        ];
        let minutes: Vec<String> = MINUTES.iter().map(|m| format!("*/{m} * * * *")).collect();
        let hours: Vec<String> = HOURS
            .iter()
            .map(|h| match h {
                1 => "0 * * * *".to_owned(),
                h => format!("0 */{h} * * *"),
            })
            .collect();
        table.extend(
            minutes
                .iter()
                .chain(&hours)
                .map(|c| (c.as_str(), Kind::Interval)),
        );
        for (cron, kind) in table {
            assert_eq!(Kind::of(false, cron), kind, "{cron}");
            assert_eq!(saved(kind, cron), cron, "{cron}");
        }
    }

    #[test]
    fn an_interval_shows_its_number_and_unit() {
        for m in MINUTES {
            assert_eq!(amount(m as u32), (m, Unit::Minutes));
            assert_eq!(minutes_of(m, Unit::Minutes), Some(m as u32));
        }
        for h in HOURS {
            assert_eq!(amount(h as u32 * 60), (h, Unit::Hours));
            assert_eq!(minutes_of(h, Unit::Hours), Some(h as u32 * 60));
        }
        assert_eq!(minutes_of(7, Unit::Minutes), None);
        assert_eq!(minutes_of(5, Unit::Hours), None);
    }

    /// A continuous schedule has no cron line, and a change of kind gives one.
    #[test]
    fn a_kind_keeps_what_carries_over() {
        assert_eq!(Kind::of(true, ""), Kind::Continuous);
        assert_eq!(Kind::of(true, "0 9 * * *"), Kind::Continuous);
        let week = When::from_cron("30 7 * * 1,3");
        assert_eq!(Kind::Daily.shape(&week).cron(), "30 7 * * *");
        assert_eq!(Kind::Weekdays.shape(&week).cron(), "30 7 * * 1-5");
        assert_eq!(Kind::Monthly.shape(&week).cron(), "30 7 1 * *");
        assert_eq!(Kind::Interval.shape(&week).cron(), "0 * * * 1,3");
        assert_eq!(Kind::Custom.shape(&week).cron(), "30 7 * * 1,3");
        let day = When::from_cron("30 7 * * *");
        assert_eq!(Kind::Weekly.shape(&day).cron(), "30 7 * * 1");
        for id in KINDS.map(Kind::id) {
            assert_eq!(Kind::from_id(id).map(Kind::id), Some(id));
        }
    }
}
