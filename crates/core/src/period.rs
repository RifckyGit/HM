use chrono::{Datelike, Duration, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::error::DomainError;

pub const MIN_YEAR: i32 = 1970;
pub const MAX_YEAR: i32 = 2100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PeriodKind {
    Day,
    Month,
    Year,
}

impl PeriodKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            PeriodKind::Day => "day",
            PeriodKind::Month => "month",
            PeriodKind::Year => "year",
        }
    }

    pub fn from_str_strict(s: &str) -> Result<Self, DomainError> {
        match s {
            "day" => Ok(PeriodKind::Day),
            "month" => Ok(PeriodKind::Month),
            "year" => Ok(PeriodKind::Year),
            other => Err(DomainError::InvalidPeriod(format!(
                "jenis periode tidak dikenal: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPeriod {
    pub kind: PeriodKind,
    pub key: String,
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub start_str: String,
    pub end_str: String,
    pub label: String,
    pub days_in_period: i64,
}

/// Validates and parses an `occurred_on` date string (`YYYY-MM-DD`, `1970-01-01..=2100-12-31`).
pub fn parse_and_validate_date(date_str: &str) -> Result<NaiveDate, DomainError> {
    if date_str.len() != 10 {
        return Err(DomainError::InvalidDate(date_str.to_string()));
    }
    let bytes = date_str.as_bytes();
    if bytes[4] != b'-' || bytes[7] != b'-' {
        return Err(DomainError::InvalidDate(date_str.to_string()));
    }
    if !date_str
        .chars()
        .enumerate()
        .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
    {
        return Err(DomainError::InvalidDate(date_str.to_string()));
    }

    let date = NaiveDate::parse_from_str(date_str, "%Y-%m-%d")
        .map_err(|_| DomainError::InvalidDate(date_str.to_string()))?;

    let year = date.year();
    if !(MIN_YEAR..=MAX_YEAR).contains(&year) {
        return Err(DomainError::InvalidDate(date_str.to_string()));
    }
    Ok(date)
}

pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

pub fn days_in_month(year: i32, month: u32) -> Result<u32, DomainError> {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Ok(31),
        4 | 6 | 9 | 11 => Ok(30),
        2 => Ok(if is_leap_year(year) { 29 } else { 28 }),
        _ => Err(DomainError::InvalidPeriod(format!("bulan tidak valid: {month}"))),
    }
}

pub fn month_name_id(month: u32) -> &'static str {
    match month {
        1 => "Januari",
        2 => "Februari",
        3 => "Maret",
        4 => "April",
        5 => "Mei",
        6 => "Juni",
        7 => "Juli",
        8 => "Agustus",
        9 => "September",
        10 => "Oktober",
        11 => "November",
        12 => "Desember",
        _ => "",
    }
}

pub fn month_short_id(month: u32) -> &'static str {
    match month {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "Mei",
        6 => "Jun",
        7 => "Jul",
        8 => "Agu",
        9 => "Sep",
        10 => "Okt",
        11 => "Nov",
        12 => "Des",
        _ => "",
    }
}

pub fn weekday_name_id(date: NaiveDate) -> &'static str {
    match date.weekday() {
        chrono::Weekday::Mon => "Senin",
        chrono::Weekday::Tue => "Selasa",
        chrono::Weekday::Wed => "Rabu",
        chrono::Weekday::Thu => "Kamis",
        chrono::Weekday::Fri => "Jumat",
        chrono::Weekday::Sat => "Sabtu",
        chrono::Weekday::Sun => "Minggu",
    }
}

pub fn format_date_id_long(date: NaiveDate) -> String {
    format!(
        "{} {} {}",
        date.day(),
        month_name_id(date.month()),
        date.year()
    )
}

pub fn format_date_header_id(date: NaiveDate, today: NaiveDate) -> String {
    if date == today {
        format!("Hari ini · {} {}", date.day(), month_short_id(date.month()))
    } else if date + Duration::days(1) == today {
        format!("Kemarin · {} {}", date.day(), month_short_id(date.month()))
    } else {
        format!(
            "{}, {} {} {}",
            weekday_name_id(date),
            date.day(),
            month_short_id(date.month()),
            date.year()
        )
    }
}

/// Resolves a `(kind, key)` pair into exact `[start, end]` dates, label, and day count.
pub fn resolve_period(kind: PeriodKind, key: &str) -> Result<ResolvedPeriod, DomainError> {
    match kind {
        PeriodKind::Day => {
            let date = parse_and_validate_date(key)
                .map_err(|_| DomainError::InvalidPeriod(key.to_string()))?;
            let ds = date.format("%Y-%m-%d").to_string();
            Ok(ResolvedPeriod {
                kind,
                key: ds.clone(),
                start: date,
                end: date,
                start_str: ds.clone(),
                end_str: ds,
                label: format_date_id_long(date),
                days_in_period: 1,
            })
        }
        PeriodKind::Month => {
            if key.len() != 7 || key.as_bytes()[4] != b'-' {
                return Err(DomainError::InvalidPeriod(key.to_string()));
            }
            let year: i32 = key[0..4]
                .parse()
                .map_err(|_| DomainError::InvalidPeriod(key.to_string()))?;
            let month: u32 = key[5..7]
                .parse()
                .map_err(|_| DomainError::InvalidPeriod(key.to_string()))?;
            if !(MIN_YEAR..=MAX_YEAR).contains(&year) || !(1..=12).contains(&month) {
                return Err(DomainError::InvalidPeriod(key.to_string()));
            }
            let last_day = days_in_month(year, month)?;
            let start = NaiveDate::from_ymd_opt(year, month, 1)
                .ok_or_else(|| DomainError::InvalidPeriod(key.to_string()))?;
            let end = NaiveDate::from_ymd_opt(year, month, last_day)
                .ok_or_else(|| DomainError::InvalidPeriod(key.to_string()))?;
            Ok(ResolvedPeriod {
                kind,
                key: format!("{year:04}-{month:02}"),
                start,
                end,
                start_str: start.format("%Y-%m-%d").to_string(),
                end_str: end.format("%Y-%m-%d").to_string(),
                label: format!("{} {}", month_name_id(month), year),
                days_in_period: last_day as i64,
            })
        }
        PeriodKind::Year => {
            if key.len() != 4 || !key.chars().all(|c| c.is_ascii_digit()) {
                return Err(DomainError::InvalidPeriod(key.to_string()));
            }
            let year: i32 = key
                .parse()
                .map_err(|_| DomainError::InvalidPeriod(key.to_string()))?;
            if !(MIN_YEAR..=MAX_YEAR).contains(&year) {
                return Err(DomainError::InvalidPeriod(key.to_string()));
            }
            let start = NaiveDate::from_ymd_opt(year, 1, 1)
                .ok_or_else(|| DomainError::InvalidPeriod(key.to_string()))?;
            let end = NaiveDate::from_ymd_opt(year, 12, 31)
                .ok_or_else(|| DomainError::InvalidPeriod(key.to_string()))?;
            let days = if is_leap_year(year) { 366 } else { 365 };
            Ok(ResolvedPeriod {
                kind,
                key: format!("{year:04}"),
                start,
                end,
                start_str: start.format("%Y-%m-%d").to_string(),
                end_str: end.format("%Y-%m-%d").to_string(),
                label: format!("{year}"),
                days_in_period: days,
            })
        }
    }
}

/// Returns the immediately preceding period, if still within `[1970..=2100]`.
pub fn prev_period_of(period: &ResolvedPeriod) -> Option<ResolvedPeriod> {
    match period.kind {
        PeriodKind::Day => {
            let prev = period.start.pred_opt()?;
            if prev.year() < MIN_YEAR {
                return None;
            }
            resolve_period(PeriodKind::Day, &prev.format("%Y-%m-%d").to_string()).ok()
        }
        PeriodKind::Month => {
            let (y, m) = if period.start.month() == 1 {
                (period.start.year() - 1, 12)
            } else {
                (period.start.year(), period.start.month() - 1)
            };
            if y < MIN_YEAR {
                return None;
            }
            resolve_period(PeriodKind::Month, &format!("{y:04}-{m:02}")).ok()
        }
        PeriodKind::Year => {
            let y = period.start.year() - 1;
            if y < MIN_YEAR {
                return None;
            }
            resolve_period(PeriodKind::Year, &format!("{y:04}")).ok()
        }
    }
}

/// Returns the immediately following period, if within `[1970..=2100]`.
pub fn next_period_of(period: &ResolvedPeriod) -> Option<ResolvedPeriod> {
    match period.kind {
        PeriodKind::Day => {
            let next = period.start.succ_opt()?;
            if next.year() > MAX_YEAR {
                return None;
            }
            resolve_period(PeriodKind::Day, &next.format("%Y-%m-%d").to_string()).ok()
        }
        PeriodKind::Month => {
            let (y, m) = if period.start.month() == 12 {
                (period.start.year() + 1, 1)
            } else {
                (period.start.year(), period.start.month() + 1)
            };
            if y > MAX_YEAR {
                return None;
            }
            resolve_period(PeriodKind::Month, &format!("{y:04}-{m:02}")).ok()
        }
        PeriodKind::Year => {
            let y = period.start.year() + 1;
            if y > MAX_YEAR {
                return None;
            }
            resolve_period(PeriodKind::Year, &format!("{y:04}")).ok()
        }
    }
}

/// Checks whether navigating to the next period is allowed (not past the current active period).
pub fn can_navigate_next(period: &ResolvedPeriod, today: NaiveDate) -> bool {
    if let Some(next) = next_period_of(period) {
        next.start <= today
    } else {
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeriodRelation {
    Past,
    Current,
    Future,
}

pub fn classify_period(period: &ResolvedPeriod, today: NaiveDate) -> PeriodRelation {
    if period.end < today {
        PeriodRelation::Past
    } else if period.start > today {
        PeriodRelation::Future
    } else {
        PeriodRelation::Current
    }
}

/// Computes `days_elapsed`:
/// - current period: days from `start` to `today` inclusive
/// - past period: `days_in_period`
/// - future period: `0`
pub fn calc_days_elapsed(period: &ResolvedPeriod, today: NaiveDate) -> i64 {
    match classify_period(period, today) {
        PeriodRelation::Past => period.days_in_period,
        PeriodRelation::Future => 0,
        PeriodRelation::Current => (today - period.start).num_days() + 1,
    }
}

/// `avg_per_day = expense_total / max(days_elapsed, 1)`, rounded half-up to nearest Rupiah.
pub fn calc_avg_per_day(expense_total: i64, days_elapsed: i64) -> i64 {
    if expense_total <= 0 {
        return 0;
    }
    let denom = days_elapsed.max(1) as i128;
    let num = expense_total as i128;
    ((num * 2 + denom) / (2 * denom)) as i64
}

/// `projected_expense`:
/// - current period: `avg_per_day * days_in_period`
/// - past period: `expense_total`
/// - future period: `0`
pub fn calc_projected_expense(
    relation: PeriodRelation,
    expense_total: i64,
    avg_per_day: i64,
    days_in_period: i64,
) -> i64 {
    match relation {
        PeriodRelation::Current => avg_per_day.saturating_mul(days_in_period),
        PeriodRelation::Past => expense_total,
        PeriodRelation::Future => 0,
    }
}

/// `safe_to_spend_per_day`:
/// - current period: `max(balance, 0) / (days_in_period - days_elapsed + 1)`
/// - past / future period: `0`
pub fn calc_safe_to_spend_per_day(
    relation: PeriodRelation,
    balance: i64,
    days_in_period: i64,
    days_elapsed: i64,
) -> i64 {
    match relation {
        PeriodRelation::Current => {
            let positive_balance = balance.max(0);
            let remaining_days = (days_in_period - days_elapsed + 1).max(1);
            positive_balance / remaining_days
        }
        PeriodRelation::Past | PeriodRelation::Future => 0,
    }
}

/// Category share `total_kategori / expense_total`, `0.0` when `expense_total == 0`.
pub fn calc_category_share(category_total: i64, expense_total: i64) -> f64 {
    if expense_total <= 0 || category_total <= 0 {
        0.0
    } else {
        (category_total as f64) / (expense_total as f64)
    }
}

/// Percentage delta `(current - prev) / prev * 100.0`, `None` when `prev == 0`.
pub fn calc_delta_pct(current: i64, prev: i64) -> Option<f64> {
    if prev == 0 {
        None
    } else {
        Some(((current - prev) as f64 / (prev as f64)) * 100.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_date_and_leap_year() {
        // Valid dates
        assert!(parse_and_validate_date("1970-01-01").is_ok());
        assert!(parse_and_validate_date("2100-12-31").is_ok());
        assert!(parse_and_validate_date("2024-02-29").is_ok()); // Leap year
        assert!(parse_and_validate_date("2000-02-29").is_ok()); // Divisible by 400

        // Invalid dates
        assert!(parse_and_validate_date("2025-02-29").is_err()); // Non-leap
        assert!(parse_and_validate_date("2100-02-29").is_err()); // Century non-leap
        assert!(parse_and_validate_date("1969-12-31").is_err()); // Below min
        assert!(parse_and_validate_date("2101-01-01").is_err()); // Above max
        assert!(parse_and_validate_date("2026-13-01").is_err());
        assert!(parse_and_validate_date("2026-11-31").is_err());
        assert!(parse_and_validate_date("2026/11/26").is_err());
        assert!(parse_and_validate_date("26-11-2026").is_err());
    }

    #[test]
    fn test_period_boundaries_day_month_year() {
        let day = resolve_period(PeriodKind::Day, "2026-11-26").unwrap();
        assert_eq!(day.start_str, "2026-11-26");
        assert_eq!(day.end_str, "2026-11-26");
        assert_eq!(day.days_in_period, 1);

        let month = resolve_period(PeriodKind::Month, "2026-11").unwrap();
        assert_eq!(month.start_str, "2026-11-01");
        assert_eq!(month.end_str, "2026-11-30");
        assert_eq!(month.days_in_period, 30);

        let leap_feb = resolve_period(PeriodKind::Month, "2024-02").unwrap();
        assert_eq!(leap_feb.start_str, "2024-02-01");
        assert_eq!(leap_feb.end_str, "2024-02-29");
        assert_eq!(leap_feb.days_in_period, 29);

        let non_leap_feb = resolve_period(PeriodKind::Month, "2026-02").unwrap();
        assert_eq!(non_leap_feb.end_str, "2026-02-28");
        assert_eq!(non_leap_feb.days_in_period, 28);

        let leap_year = resolve_period(PeriodKind::Year, "2024").unwrap();
        assert_eq!(leap_year.start_str, "2024-01-01");
        assert_eq!(leap_year.end_str, "2024-12-31");
        assert_eq!(leap_year.days_in_period, 366);

        let regular_year = resolve_period(PeriodKind::Year, "2026").unwrap();
        assert_eq!(regular_year.days_in_period, 365);
    }

    #[test]
    fn test_formulas_avg_projected_safe_to_spend() {
        let period = resolve_period(PeriodKind::Month, "2026-11").unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 11, 10).unwrap();

        let rel = classify_period(&period, today);
        assert_eq!(rel, PeriodRelation::Current);

        let elapsed = calc_days_elapsed(&period, today);
        assert_eq!(elapsed, 10);

        // 255_555 / 10 = 25_555.5 -> rounds to 25_556
        let avg = calc_avg_per_day(255_555, elapsed);
        assert_eq!(avg, 25_556);

        let projected = calc_projected_expense(rel, 255_555, avg, period.days_in_period);
        assert_eq!(projected, 25_556 * 30);

        // Remaining days inclusive = 30 - 10 + 1 = 21
        // Balance = 2_100_000 -> safe_to_spend = 100_000
        let safe = calc_safe_to_spend_per_day(rel, 2_100_000, period.days_in_period, elapsed);
        assert_eq!(safe, 100_000);

        // Negative balance -> safe_to_spend = 0
        assert_eq!(
            calc_safe_to_spend_per_day(rel, -50_000, period.days_in_period, elapsed),
            0
        );

        // Past period
        let future_today = NaiveDate::from_ymd_opt(2026, 12, 5).unwrap();
        let past_rel = classify_period(&period, future_today);
        assert_eq!(past_rel, PeriodRelation::Past);
        let past_elapsed = calc_days_elapsed(&period, future_today);
        assert_eq!(past_elapsed, 30);
        assert_eq!(calc_projected_expense(past_rel, 900_000, 30_000, 30), 900_000);
        assert_eq!(calc_safe_to_spend_per_day(past_rel, 500_000, 30, 30), 0);

        // Future period
        let past_today = NaiveDate::from_ymd_opt(2026, 10, 15).unwrap();
        let fut_rel = classify_period(&period, past_today);
        assert_eq!(fut_rel, PeriodRelation::Future);
        let fut_elapsed = calc_days_elapsed(&period, past_today);
        assert_eq!(fut_elapsed, 0);
        assert_eq!(calc_avg_per_day(100_000, fut_elapsed), 100_000); // max(0, 1) = 1
        assert_eq!(calc_projected_expense(fut_rel, 100_000, 100_000, 30), 0);
        assert_eq!(calc_safe_to_spend_per_day(fut_rel, 500_000, 30, 0), 0);
    }

    #[test]
    fn test_share_and_delta_pct() {
        assert_eq!(calc_category_share(0, 0), 0.0);
        assert_eq!(calc_category_share(450_000, 0), 0.0);
        assert!((calc_category_share(480_000, 1_000_000) - 0.48).abs() < 1e-9);

        assert_eq!(calc_delta_pct(500_000, 0), None);
        assert!((calc_delta_pct(1_200_000, 1_000_000).unwrap() - 20.0).abs() < 1e-9);
        assert!((calc_delta_pct(750_000, 1_000_000).unwrap() - (-25.0)).abs() < 1e-9);
    }
}
