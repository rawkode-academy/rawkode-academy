//! When a pipeline's `when.scheduled` comes round: cron expressions as GitHub Actions reads them,
//! with five fields, in UTC.

const MINUTE_MS: i64 = 60_000;
const DAY_MINUTES: i64 = 24 * 60;
/// 29 February comes round within this many days, also over a century without one.
const HORIZON_DAYS: i64 = 366 * 8;

const MONTHS: [&str; 12] = [
    "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
];
const DAYS: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];

struct Field {
    name: &'static str,
    min: u32,
    max: u32,
    /// Names for the values from `min` on.
    names: &'static [&'static str],
}

const FIELDS: [Field; 5] = [
    field("minute", 0, 59, &[]),
    field("hour", 0, 23, &[]),
    field("day of the month", 1, 31, &[]),
    field("month", 1, 12, &MONTHS),
    // 7 is Sunday too.
    field("day of the week", 0, 7, &DAYS),
];

const fn field(name: &'static str, min: u32, max: u32, names: &'static [&'static str]) -> Field {
    Field {
        name,
        min,
        max,
        names,
    }
}

/// A cron expression. Each field is the set of its values, as bits.
#[derive(Debug, PartialEq, Eq)]
pub struct Cron {
    minutes: u64,
    hours: u64,
    days: u64,
    months: u64,
    weekdays: u64,
    /// Whether both day fields are restricted: a day then only has to match one of them.
    either_day: bool,
}

impl Cron {
    pub fn parse(expression: &str) -> Result<Self, String> {
        let parts: Vec<&str> = expression.split_ascii_whitespace().collect();
        let [minutes, hours, days, months, weekdays] = parts[..] else {
            return Err(format!("{expression:?} does not have five fields"));
        };
        let set = |index: usize, part: &str| {
            FIELDS[index]
                .values(part)
                .ok_or_else(|| format!("{part:?} in {expression:?} is no {}", FIELDS[index].name))
        };
        let weekdays_set = set(4, weekdays)?;
        Ok(Self {
            minutes: set(0, minutes)?,
            hours: set(1, hours)?,
            days: set(2, days)?,
            months: set(3, months)?,
            weekdays: (weekdays_set | (weekdays_set >> 7)) & 0x7f,
            either_day: !days.starts_with('*') && !weekdays.starts_with('*'),
        })
    }

    /// The first time after `after_ms` that matches, or `None` for a date there never is.
    pub fn next(&self, after_ms: i64) -> Option<i64> {
        let from = after_ms.div_euclid(MINUTE_MS) + 1;
        let first_day = from.div_euclid(DAY_MINUTES);
        (first_day..first_day + HORIZON_DAYS)
            .filter(|day| self.on_day(*day))
            .find_map(|day| {
                let start = day * DAY_MINUTES;
                (from.max(start)..start + DAY_MINUTES).find(|minute| {
                    let of_day = minute - start;
                    has(self.hours, of_day / 60) && has(self.minutes, of_day % 60)
                })
            })
            .map(|minute| minute * MINUTE_MS)
    }

    fn on_day(&self, day: i64) -> bool {
        let (month, of_month) = month_and_day(day);
        let in_month = has(self.days, of_month);
        // Day 0, 1 January 1970, was a Thursday.
        let in_week = has(self.weekdays, (day + 4).rem_euclid(7));
        has(self.months, month)
            && if self.either_day {
                in_month || in_week
            } else {
                in_month && in_week
            }
    }
}

/// The first time after `after_ms` that any of `expressions` matches.
pub fn next(expressions: &[String], after_ms: i64) -> Result<Option<i64>, String> {
    let mut first: Option<i64> = None;
    for expression in expressions {
        let at = Cron::parse(expression)?.next(after_ms);
        first = match (first, at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
    }
    Ok(first)
}

fn has(set: u64, value: i64) -> bool {
    u32::try_from(value).is_ok_and(|value| value < 64 && set & (1 << value) != 0)
}

impl Field {
    /// The values a comma-separated list of `*`, `a`, `a-b` and any of them with `/step` names.
    fn values(&self, part: &str) -> Option<u64> {
        part.split(',').try_fold(0, |set, item| {
            let (range, step) = match item.split_once('/') {
                Some((range, step)) => (range, Some(number(step).filter(|step| *step > 0)?)),
                None => (item, None),
            };
            let (from, to) = match range.split_once('-') {
                _ if range == "*" => (self.min, self.max),
                Some((from, to)) => (self.value(from)?, self.value(to)?),
                // `5/15` goes on to the end.
                None if step.is_some() => (self.value(range)?, self.max),
                None => (self.value(range)?, self.value(range)?),
            };
            if from > to {
                return None;
            }
            let step = usize::try_from(step.unwrap_or(1)).ok()?;
            Some((from..=to).step_by(step).fold(set, |set, v| set | (1 << v)))
        })
    }

    fn value(&self, word: &str) -> Option<u32> {
        let named = self.names.iter().position(|n| n.eq_ignore_ascii_case(word));
        match named {
            Some(index) => u32::try_from(index).ok().map(|index| self.min + index),
            None => number(word).filter(|value| (self.min..=self.max).contains(value)),
        }
    }
}

fn number(word: &str) -> Option<u32> {
    word.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| word.parse().ok())
        .flatten()
}

/// The month and the day in it, of a day counted from 1 January 1970 (Howard Hinnant's
/// `civil_from_days`).
fn month_and_day(day: i64) -> (i64, i64) {
    let of_era = (day + 719_468).rem_euclid(146_097);
    let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let shifted = (5 * of_year + 2) / 153;
    let of_month = of_year - (153 * shifted + 2) / 5 + 1;
    (
        if shifted < 10 {
            shifted + 3
        } else {
            shifted - 9
        },
        of_month,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 60 * MINUTE_MS;
    const DAY: i64 = 24 * HOUR;
    /// Wednesday 23 December 2026, 09:00:30 UTC.
    const NOW: i64 = 1_798_016_430_000;
    /// The start of that day.
    const TODAY: i64 = 1_797_984_000_000;

    fn after(expression: &str) -> Option<i64> {
        Cron::parse(expression).expect(expression).next(NOW)
    }

    #[test]
    fn the_next_time_is_the_first_that_matches() {
        for (expression, at) in [
            ("* * * * *", TODAY + 9 * HOUR + MINUTE_MS),
            ("0 9 * * *", TODAY + DAY + 9 * HOUR),
            ("17 */6 * * *", TODAY + 12 * HOUR + 17 * MINUTE_MS),
            ("5/20 9 * * *", TODAY + 9 * HOUR + 5 * MINUTE_MS),
            ("0,30 9-17 * * mon-fri", TODAY + 9 * HOUR + 30 * MINUTE_MS),
            // Sunday, by either number or its name.
            ("0 3 * * 0", TODAY + 4 * DAY + 3 * HOUR),
            ("0 3 * * 7", TODAY + 4 * DAY + 3 * HOUR),
            ("0 3 * * SUN", TODAY + 4 * DAY + 3 * HOUR),
            // New Year's Day.
            ("0 0 1 * *", TODAY + 9 * DAY),
            ("0 0 1 JAN *", TODAY + 9 * DAY),
            // With both day fields, either is enough: Thursday comes before the 1st.
            ("0 0 1 * 4", TODAY + DAY),
            // 29 February 2028.
            ("0 0 29 2 *", TODAY + 433 * DAY),
        ] {
            assert_eq!(after(expression), Some(at), "{expression}");
        }
        assert_eq!(after("0 0 31 2 *"), None);
    }

    #[test]
    fn the_first_of_several_wins() {
        let crons = ["0 12 * * *".to_owned(), "0 10 * * *".to_owned()];
        assert_eq!(next(&crons, NOW), Ok(Some(TODAY + 10 * HOUR)));
        assert!(next(&["0 12 * * *".to_owned(), "daily".to_owned()], NOW).is_err());
    }

    #[test]
    fn what_is_no_cron_expression_is_refused() {
        for expression in [
            "",
            "@daily",
            "* * * *",
            "* * * * * *",
            "60 * * * *",
            "* 24 * * *",
            "* * 0 * *",
            "* * * 13 *",
            "* * * * 8",
            "*/0 * * * *",
            "9-5 * * * *",
            "+5 * * * *",
            "a * * * *",
            "1,,2 * * * *",
        ] {
            assert!(Cron::parse(expression).is_err(), "{expression}");
        }
    }
}
