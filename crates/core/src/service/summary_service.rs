use chrono::{Datelike, NaiveDate};
use rusqlite::Connection;

use crate::error::DomainError;
use crate::models::{
    CategorySummaryItem, GetSummaryPayload, PeakDaySummary, PrevPeriodSummary, SeriesItem,
    SummaryPeriodInfo, SummaryResponse,
};
use crate::period::{
    calc_avg_per_day, calc_category_share, calc_days_elapsed, calc_delta_pct,
    calc_projected_expense, calc_safe_to_spend_per_day, can_navigate_next, classify_period,
    format_date_id_long, month_short_id, next_period_of, parse_and_validate_date, prev_period_of,
    resolve_period, PeriodKind, PeriodRelation,
};
use crate::repo::tx_repo;

fn build_monthly_series_for_year(
    conn: &Connection,
    year: i32,
) -> Result<Vec<SeriesItem>, DomainError> {
    let year_start = format!("{year:04}-01-01");
    let year_end = format!("{year:04}-12-31");
    let monthly_map = tx_repo::aggregate_monthly_series(conn, &year_start, &year_end)?;

    // Also fetch December of previous year so January delta_pct is accurate when data exists
    let prev_dec_exp = if year > crate::period::MIN_YEAR {
        let pd_start = format!("{:04}-12-01", year - 1);
        let pd_end = format!("{:04}-12-31", year - 1);
        tx_repo::aggregate_period_totals(conn, &pd_start, &pd_end)?.expense_total
    } else {
        0
    };

    let mut items = Vec::with_capacity(12);
    let mut prev_exp = prev_dec_exp;
    for m in 1..=12_u32 {
        let key = format!("{year:04}-{m:02}");
        let (inc, exp, cnt) = monthly_map.get(&key).copied().unwrap_or((0, 0, 0));
        let delta = calc_delta_pct(exp, prev_exp);
        items.push(SeriesItem {
            key,
            label: month_short_id(m).to_string(),
            income_total: inc,
            expense_total: exp,
            tx_count: cnt,
            delta_pct: delta,
        });
        prev_exp = exp;
    }
    Ok(items)
}

pub fn get_summary_at(
    conn: &Connection,
    payload: GetSummaryPayload,
    today: NaiveDate,
) -> Result<SummaryResponse, DomainError> {
    let kind = PeriodKind::from_str_strict(&payload.period.kind)?;
    let resolved = resolve_period(kind, &payload.period.key)?;
    let relation = classify_period(&resolved, today);

    let totals = tx_repo::aggregate_period_totals(conn, &resolved.start_str, &resolved.end_str)?;
    let balance = totals.income_total - totals.expense_total;
    let days_elapsed = calc_days_elapsed(&resolved, today);
    let avg_per_day = calc_avg_per_day(totals.expense_total, days_elapsed);
    let projected_expense = calc_projected_expense(
        relation,
        totals.expense_total,
        avg_per_day,
        resolved.days_in_period,
    );
    let safe_to_spend_per_day = calc_safe_to_spend_per_day(
        relation,
        balance,
        resolved.days_in_period,
        days_elapsed,
    );

    let raw_cats =
        tx_repo::aggregate_expense_by_category(conn, &resolved.start_str, &resolved.end_str)?;
    let categories: Vec<CategorySummaryItem> = raw_cats
        .into_iter()
        .map(|c| CategorySummaryItem {
            id: c.id,
            name: c.name,
            icon: c.icon,
            color_hex: c.color_hex,
            total: c.total,
            share: calc_category_share(c.total, totals.expense_total),
            count: c.count,
        })
        .collect();

    let biggest_expense =
        tx_repo::find_biggest_expense(conn, &resolved.start_str, &resolved.end_str)?;

    let peak_day = match tx_repo::find_peak_expense_day(
        conn,
        &resolved.start_str,
        &resolved.end_str,
    )? {
        Some((date_str, total)) => {
            let label = parse_and_validate_date(&date_str)
                .map(format_date_id_long)
                .unwrap_or_else(|_| date_str.clone());
            Some(PeakDaySummary {
                occurred_on: date_str,
                label,
                total,
            })
        }
        None => None,
    };

    let prev_resolved = prev_period_of(&resolved);
    let next_resolved = next_period_of(&resolved);
    let can_next = can_navigate_next(&resolved, today);

    let prev_period = match prev_resolved {
        Some(ref prev) => {
            let prev_totals =
                tx_repo::aggregate_period_totals(conn, &prev.start_str, &prev.end_str)?;
            let delta_pct = calc_delta_pct(totals.expense_total, prev_totals.expense_total);
            Some(PrevPeriodSummary {
                key: prev.key.clone(),
                label: prev.label.clone(),
                income_total: prev_totals.income_total,
                expense_total: prev_totals.expense_total,
                balance: prev_totals.income_total - prev_totals.expense_total,
                delta_pct,
            })
        }
        None => None,
    };
    let delta_pct = prev_period.as_ref().and_then(|p| p.delta_pct);

    // Build series and auxiliary series strictly via SQL grouped queries
    let (series, year_months_series, month_avg_per_day) = match kind {
        PeriodKind::Day => {
            let ym_key = format!("{:04}-{:02}", resolved.start.year(), resolved.start.month());
            let month_period = resolve_period(PeriodKind::Month, &ym_key)?;
            let month_totals = tx_repo::aggregate_period_totals(
                conn,
                &month_period.start_str,
                &month_period.end_str,
            )?;
            let month_elapsed = calc_days_elapsed(&month_period, today);
            let m_avg = calc_avg_per_day(month_totals.expense_total, month_elapsed);

            let daily_map = tx_repo::aggregate_daily_series(
                conn,
                &month_period.start_str,
                &month_period.end_str,
            )?;
            let mut items = Vec::with_capacity(month_period.days_in_period as usize);
            let mut prev_exp = 0_i64;
            for d in 1..=(month_period.days_in_period as u32) {
                let key = format!(
                    "{:04}-{:02}-{:02}",
                    resolved.start.year(),
                    resolved.start.month(),
                    d
                );
                let (inc, exp, cnt) = daily_map.get(&key).copied().unwrap_or((0, 0, 0));
                let delta = calc_delta_pct(exp, prev_exp);
                items.push(SeriesItem {
                    key,
                    label: d.to_string(),
                    income_total: inc,
                    expense_total: exp,
                    tx_count: cnt,
                    delta_pct: delta,
                });
                prev_exp = exp;
            }
            (items, Vec::new(), m_avg)
        }
        PeriodKind::Month => {
            let items = build_monthly_series_for_year(conn, resolved.start.year())?;
            (items, Vec::new(), avg_per_day)
        }
        PeriodKind::Year => {
            let yearly_rows = tx_repo::aggregate_yearly_series(conn)?;
            let mut y_items = Vec::with_capacity(yearly_rows.len());
            let mut prev_year_num: Option<i32> = None;
            let mut prev_exp = 0_i64;
            for (yr_str, inc, exp, cnt) in yearly_rows {
                let yr_num = yr_str.parse::<i32>().ok();
                let delta = match (prev_year_num, yr_num) {
                    (Some(py), Some(cy)) if cy == py + 1 => calc_delta_pct(exp, prev_exp),
                    _ => None,
                };
                y_items.push(SeriesItem {
                    key: yr_str.clone(),
                    label: yr_str,
                    income_total: inc,
                    expense_total: exp,
                    tx_count: cnt,
                    delta_pct: delta,
                });
                prev_year_num = yr_num;
                prev_exp = exp;
            }
            let months_of_year = build_monthly_series_for_year(conn, resolved.start.year())?;
            (y_items, months_of_year, avg_per_day)
        }
    };

    let recent_transactions =
        tx_repo::list_recent_in_period(conn, &resolved.start_str, &resolved.end_str, 5, today)?;

    Ok(SummaryResponse {
        period: SummaryPeriodInfo {
            kind: resolved.kind.as_str().to_string(),
            key: resolved.key,
            start: resolved.start_str,
            end: resolved.end_str,
            label: resolved.label,
            prev_key: prev_resolved.as_ref().map(|p| p.key.clone()),
            next_key: if can_next {
                next_resolved.as_ref().map(|n| n.key.clone())
            } else {
                None
            },
            can_prev: prev_resolved.is_some(),
            can_next,
        },
        income_total: totals.income_total,
        expense_total: totals.expense_total,
        balance,
        tx_count: totals.tx_count,
        days_in_period: resolved.days_in_period,
        days_elapsed,
        avg_per_day,
        projected_expense,
        safe_to_spend_per_day,
        active_days: totals.active_days,
        categories,
        series,
        biggest_expense,
        prev_period,
        has_income: totals.income_total > 0,
        delta_pct,
        is_current_period: relation == PeriodRelation::Current,
        is_future_period: relation == PeriodRelation::Future,
        month_avg_per_day,
        peak_day,
        recent_transactions,
        year_months_series,
    })
}
