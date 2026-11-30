use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use chrono::{Datelike, Local, NaiveDate};
use duitku_core::models::{
    Category, ListTransactionsResponse, SummaryResponse, TransactionView,
};
use duitku_core::money::{
    format_rupiah, format_signed_rupiah, validate_amount, MAX_AMOUNT,
};
use duitku_core::period::{
    format_date_id_long, next_period_of, parse_and_validate_date, prev_period_of, resolve_period,
    PeriodKind,
};
use serde_json::{json, Value};
use slint::{Color, ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel, Weak};

use crate::{
    MainWindow, Theme, UiBreakdownItem, UiCategory, UiHistoryRow, UiSeriesBar, UiTxItem,
};

#[derive(Debug, Clone)]
pub enum WorkerJob {
    Bootstrap {
        data_dir: PathBuf,
    },
    SetTheme {
        mode: String,
    },
    FinishOnboarding {
        initial_income: i64,
        theme_mode: String,
    },
    RefreshHome {
        period_kind: String,
        period_key: String,
    },
    RefreshStats {
        period_kind: String,
        period_key: String,
    },
    RefreshHistory {
        q: String,
        kind: String,
        category_id: String,
        from: String,
        to: String,
        limit: i64,
    },
    RefreshCategories,
    OpenAddForm {
        edit_tx_id: Option<String>,
        default_kind: String,
    },
    LoadAddCategories {
        kind: String,
    },
    SaveTransaction {
        edit_id: Option<String>,
        kind: String,
        amount: i64,
        category_id: String,
        occurred_on: String,
        note: String,
        refresh_ctx: RefreshContext,
    },
    OpenTxDetail {
        id: String,
    },
    DeleteTransaction {
        id: String,
        refresh_ctx: RefreshContext,
    },
    RestoreTransaction {
        id: String,
        refresh_ctx: RefreshContext,
    },
    UpsertCategory {
        id: Option<String>,
        name: String,
        kind: String,
        icon: String,
        color_hex: String,
        refresh_ctx: RefreshContext,
    },
    ArchiveCategory {
        id: String,
        archived: bool,
        hard_delete: bool,
        refresh_ctx: RefreshContext,
    },
    ExportBackup {
        is_csv: bool,
        data_dir: PathBuf,
        cache_dir: PathBuf,
    },
    ImportFromPath {
        from_path: String,
        mode: String,
        cleanup_after: bool,
        refresh_ctx: RefreshContext,
    },
    RequestImportPicker {
        mode: String,
        data_dir: PathBuf,
    },
    WipeAllData {
        refresh_ctx: RefreshContext,
    },
}

#[derive(Debug, Clone)]
pub struct RefreshContext {
    pub home_kind: String,
    pub home_key: String,
    pub stats_kind: String,
    pub stats_key: String,
    pub hist_q: String,
    pub hist_kind: String,
    pub hist_cat: String,
    pub hist_from: String,
    pub hist_to: String,
    pub hist_limit: i64,
}

static GLOBAL_WORKER_TX: OnceLock<Sender<WorkerJob>> = OnceLock::new();

pub fn send_global_worker_job(job: WorkerJob) {
    if let Some(tx) = GLOBAL_WORKER_TX.get() {
        let _ = tx.send(job);
    }
}

pub fn show_snackbar_from_any_thread(ui_weak: Weak<MainWindow>, msg: String, undo_id: Option<String>) {
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_snackbar_message(SharedString::from(msg));
            ui.set_snackbar_show_undo(undo_id.is_some());
            ui.set_snackbar_shown(true);
        }
    });
}

struct UiControllerState {
    data_dir: PathBuf,
    cache_dir: PathBuf,
    onboarding_amount: i64,

    home_kind: String,
    home_key: String,

    stats_kind: String,
    stats_key: String,

    hist_limit: i64,

    // Add/Edit transaction sheet draft state (input buffer only; financial state lives in DB)
    edit_tx_id: Option<String>,
    add_kind: String,
    add_amount: i64,
    add_category_id: String,
    add_occurred_on: String,
    add_note: String,
    last_save_tap: Option<Instant>,

    // Undo state
    last_deleted_tx_id: Option<String>,

    // Timers kept alive in UI thread state
    search_debounce_timer: Timer,
    snackbar_timer: Timer,
    home_transition_timer: Timer,
    stats_transition_timer: Timer,
}

impl UiControllerState {
    fn refresh_context(&self, ui: &MainWindow) -> RefreshContext {
        RefreshContext {
            home_kind: self.home_kind.clone(),
            home_key: self.home_key.clone(),
            stats_kind: self.stats_kind.clone(),
            stats_key: self.stats_key.clone(),
            hist_q: ui.get_history_search().to_string(),
            hist_kind: ui.get_history_filter_kind().to_string(),
            hist_cat: ui.get_history_filter_category_id().to_string(),
            hist_from: ui.get_history_filter_from().to_string(),
            hist_to: ui.get_history_filter_to().to_string(),
            hist_limit: self.hist_limit,
        }
    }

    fn sync_add_form_to_ui(&self, ui: &MainWindow) {
        let today = Local::now().date_naive();
        let amount_valid = validate_amount(self.add_amount).is_ok();
        let date_opt = parse_and_validate_date(&self.add_occurred_on).ok();
        let is_future = date_opt.map(|d| d > today).unwrap_or(false);
        let date_label = date_opt
            .map(format_date_id_long)
            .unwrap_or_else(|| "Tanggal tidak valid".to_string());
        let note_chars = self.add_note.chars().count() as i32;
        let can_save = amount_valid
            && !self.add_category_id.is_empty()
            && date_opt.is_some()
            && note_chars <= 140;

        ui.set_add_is_edit(self.edit_tx_id.is_some());
        ui.set_add_kind(SharedString::from(&self.add_kind));
        ui.set_add_amount_display(SharedString::from(format_rupiah(self.add_amount)));
        ui.set_add_amount_valid(amount_valid);
        ui.set_add_selected_category_id(SharedString::from(&self.add_category_id));
        ui.set_add_occurred_on(SharedString::from(&self.add_occurred_on));
        ui.set_add_occurred_label(SharedString::from(date_label));
        ui.set_add_is_future_date(is_future);
        ui.set_add_note(SharedString::from(&self.add_note));
        ui.set_add_note_len(note_chars);
        ui.set_add_can_save(can_save);
    }
}

fn apply_keypad_digit(current: i64, key: &str) -> i64 {
    match key {
        "BACK" => current / 10,
        "000" => {
            if current == 0 {
                0
            } else {
                let candidate = (current as i128) * 1_000;
                if candidate <= MAX_AMOUNT as i128 {
                    candidate as i64
                } else {
                    current
                }
            }
        }
        digit_str => {
            if let Ok(d) = digit_str.parse::<i64>() {
                let candidate = (current as i128) * 10 + (d as i128);
                if candidate <= MAX_AMOUNT as i128 {
                    candidate as i64
                } else {
                    current
                }
            } else {
                current
            }
        }
    }
}

fn default_period_key_for_kind(kind: &str, today: NaiveDate) -> String {
    match kind {
        "day" => today.format("%Y-%m-%d").to_string(),
        "year" => format!("{:04}", today.year()),
        _ => format!("{:04}-{:02}", today.year(), today.month()),
    }
}

fn step_period_key(kind_str: &str, current_key: &str, forward: bool, today: NaiveDate) -> Option<String> {
    let pkind = PeriodKind::from_str_strict(kind_str).ok()?;
    let resolved = resolve_period(pkind, current_key).ok()?;
    if forward {
        let next = next_period_of(&resolved)?;
        if next.start <= today {
            Some(next.key)
        } else {
            None
        }
    } else {
        prev_period_of(&resolved).map(|p| p.key)
    }
}

pub fn parse_hex_color(hex: &str) -> Color {
    let s = hex.trim().trim_start_matches('#');
    if s.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&s[0..2], 16),
            u8::from_str_radix(&s[2..4], 16),
            u8::from_str_radix(&s[4..6], 16),
        ) {
            return Color::from_rgb_u8(r, g, b);
        }
    }
    Color::from_rgb_u8(100, 116, 139)
}

pub fn start_bridge(ui: &MainWindow, data_dir: PathBuf, cache_dir: PathBuf) -> Sender<WorkerJob> {
    let today = Local::now().date_naive();
    let initial_month_key = format!("{:04}-{:02}", today.year(), today.month());
    let today_str = today.format("%Y-%m-%d").to_string();

    let (tx, rx) = mpsc::channel::<WorkerJob>();
    let _ = GLOBAL_WORKER_TX.set(tx.clone());

    let state = Rc::new(RefCell::new(UiControllerState {
        data_dir: data_dir.clone(),
        cache_dir: cache_dir.clone(),
        onboarding_amount: 0,
        home_kind: "month".to_string(),
        home_key: initial_month_key.clone(),
        stats_kind: "month".to_string(),
        stats_key: initial_month_key,
        hist_limit: 50,
        edit_tx_id: None,
        add_kind: "expense".to_string(),
        add_amount: 0,
        add_category_id: String::new(),
        add_occurred_on: today_str,
        add_note: String::new(),
        last_save_tap: None,
        last_deleted_tx_id: None,
        search_debounce_timer: Timer::default(),
        snackbar_timer: Timer::default(),
        home_transition_timer: Timer::default(),
        stats_transition_timer: Timer::default(),
    }));

    spawn_worker_thread(rx, ui.as_weak(), state.clone());
    wire_ui_callbacks(ui, tx.clone(), state);

    let _ = tx.send(WorkerJob::Bootstrap { data_dir });
    tx
}

fn trigger_snackbar(
    ui: &MainWindow,
    state: &Rc<RefCell<UiControllerState>>,
    message: &str,
    undo_tx_id: Option<String>,
) {
    let mut st = state.borrow_mut();
    st.last_deleted_tx_id = undo_tx_id.clone();
    ui.set_snackbar_message(SharedString::from(message));
    ui.set_snackbar_show_undo(undo_tx_id.is_some());
    ui.set_snackbar_shown(true);

    let timeout = if undo_tx_id.is_some() {
        Duration::from_secs(5)
    } else {
        Duration::from_millis(2600)
    };
    let ui_weak = ui.as_weak();
    let state_weak = Rc::downgrade(state);
    st.snackbar_timer
        .start(TimerMode::SingleShot, timeout, move || {
            if let Some(u) = ui_weak.upgrade() {
                u.set_snackbar_shown(false);
                u.set_snackbar_show_undo(false);
            }
            if let Some(s) = state_weak.upgrade() {
                s.borrow_mut().last_deleted_tx_id = None;
            }
        });
}

fn wire_ui_callbacks(
    ui: &MainWindow,
    worker_tx: Sender<WorkerJob>,
    state: Rc<RefCell<UiControllerState>>,
) {
    // Onboarding callbacks
    {
        let ui_weak = ui.as_weak();
        ui.on_onboarding_next(move || {
            if let Some(u) = ui_weak.upgrade() {
                u.set_onboarding_step(2);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_onboarding_prev(move || {
            if let Some(u) = ui_weak.upgrade() {
                u.set_onboarding_step(1);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        ui.on_onboarding_keypad(move |key| {
            if let Some(u) = ui_weak.upgrade() {
                let mut s = st.borrow_mut();
                s.onboarding_amount = apply_keypad_digit(s.onboarding_amount, key.as_str());
                u.set_onboarding_income_display(SharedString::from(format_rupiah(
                    s.onboarding_amount,
                )));
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let tx = worker_tx.clone();
        ui.on_onboarding_skip(move || {
            if let Some(u) = ui_weak.upgrade() {
                let theme_mode = u.global::<Theme>().get_mode().to_string();
                let _ = tx.send(WorkerJob::FinishOnboarding {
                    initial_income: 0,
                    theme_mode,
                });
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_onboarding_finish(move || {
            if let Some(u) = ui_weak.upgrade() {
                let amount = st.borrow().onboarding_amount;
                let theme_mode = u.global::<Theme>().get_mode().to_string();
                let _ = tx.send(WorkerJob::FinishOnboarding {
                    initial_income: amount,
                    theme_mode,
                });
            }
        });
    }

    // Navigation & Theme
    {
        let ui_weak = ui.as_weak();
        ui.on_switch_tab(move |tab| {
            if let Some(u) = ui_weak.upgrade() {
                u.set_active_tab(tab);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let tx = worker_tx.clone();
        ui.on_set_theme_mode(move |mode| {
            if let Some(u) = ui_weak.upgrade() {
                u.global::<Theme>().set_mode(mode.clone());
                let _ = tx.send(WorkerJob::SetTheme {
                    mode: mode.to_string(),
                });
            }
        });
    }

    // Home Period Navigation (with 0.75s directional slide + fade transition)
    fn period_kind_index(k: &str) -> i32 {
        match k {
            "day" => 0,
            "year" => 2,
            _ => 1,
        }
    }

    fn trigger_home_transition(
        ui: &MainWindow,
        state: &Rc<RefCell<UiControllerState>>,
        dir: i32,
    ) {
        ui.set_home_period_transition_dir(dir);
        ui.set_home_period_transitioning(true);
        let ui_weak = ui.as_weak();
        state.borrow_mut().home_transition_timer.start(
            TimerMode::SingleShot,
            Duration::from_millis(24),
            move || {
                if let Some(u) = ui_weak.upgrade() {
                    u.set_home_period_transitioning(false);
                }
            },
        );
    }

    fn trigger_stats_transition(
        ui: &MainWindow,
        state: &Rc<RefCell<UiControllerState>>,
        dir: i32,
    ) {
        ui.set_stats_period_transition_dir(dir);
        ui.set_stats_period_transitioning(true);
        let ui_weak = ui.as_weak();
        state.borrow_mut().stats_transition_timer.start(
            TimerMode::SingleShot,
            Duration::from_millis(24),
            move || {
                if let Some(u) = ui_weak.upgrade() {
                    u.set_stats_period_transitioning(false);
                }
            },
        );
    }

    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_home_change_period_kind(move |kind| {
            let today = Local::now().date_naive();
            let k = kind.to_string();
            let old_idx = period_kind_index(&st.borrow().home_kind);
            let new_idx = period_kind_index(&k);
            if old_idx == new_idx {
                return;
            }
            let dir = if new_idx >= old_idx { 1 } else { -1 };
            let key = default_period_key_for_kind(&k, today);
            {
                let mut s = st.borrow_mut();
                s.home_kind = k.clone();
                s.home_key = key.clone();
            }
            if let Some(u) = ui_weak.upgrade() {
                u.set_home_period_kind(SharedString::from(&k));
                trigger_home_transition(&u, &st, dir);
            }
            let _ = tx.send(WorkerJob::RefreshHome {
                period_kind: k,
                period_key: key,
            });
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_home_prev_period(move || {
            let today = Local::now().date_naive();
            let (kind, cur_key) = {
                let s = st.borrow();
                (s.home_kind.clone(), s.home_key.clone())
            };
            if let Some(prev_key) = step_period_key(&kind, &cur_key, false, today) {
                st.borrow_mut().home_key = prev_key.clone();
                if let Some(u) = ui_weak.upgrade() {
                    trigger_home_transition(&u, &st, -1);
                }
                let _ = tx.send(WorkerJob::RefreshHome {
                    period_kind: kind,
                    period_key: prev_key,
                });
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_home_next_period(move || {
            let today = Local::now().date_naive();
            let (kind, cur_key) = {
                let s = st.borrow();
                (s.home_kind.clone(), s.home_key.clone())
            };
            if let Some(next_key) = step_period_key(&kind, &cur_key, true, today) {
                st.borrow_mut().home_key = next_key.clone();
                if let Some(u) = ui_weak.upgrade() {
                    trigger_home_transition(&u, &st, 1);
                }
                let _ = tx.send(WorkerJob::RefreshHome {
                    period_kind: kind,
                    period_key: next_key,
                });
            }
        });
    }

    // Add / Edit Transaction Bottom Sheet
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_open_add_transaction(move || {
            let today_str = Local::now().date_naive().format("%Y-%m-%d").to_string();
            {
                let mut s = st.borrow_mut();
                s.edit_tx_id = None;
                s.add_kind = "expense".to_string();
                s.add_amount = 0;
                s.add_category_id.clear();
                s.add_occurred_on = today_str;
                s.add_note.clear();
            }
            if let Some(u) = ui_weak.upgrade() {
                st.borrow().sync_add_form_to_ui(&u);
                u.set_add_sheet_open(true);
            }
            let _ = tx.send(WorkerJob::OpenAddForm {
                edit_tx_id: None,
                default_kind: "expense".to_string(),
            });
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_close_add_transaction(move || {
            if let Some(u) = ui_weak.upgrade() {
                u.set_add_sheet_open(false);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_add_toggle_kind(move |kind| {
            let k = kind.to_string();
            {
                let mut s = st.borrow_mut();
                if s.add_kind == k {
                    return;
                }
                s.add_kind = k.clone();
                s.add_category_id.clear();
            }
            if let Some(u) = ui_weak.upgrade() {
                st.borrow().sync_add_form_to_ui(&u);
            }
            let _ = tx.send(WorkerJob::LoadAddCategories { kind: k });
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        ui.on_add_keypad(move |key| {
            if let Some(u) = ui_weak.upgrade() {
                {
                    let mut s = st.borrow_mut();
                    s.add_amount = apply_keypad_digit(s.add_amount, key.as_str());
                }
                st.borrow().sync_add_form_to_ui(&u);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        ui.on_add_select_category(move |cid| {
            if let Some(u) = ui_weak.upgrade() {
                st.borrow_mut().add_category_id = cid.to_string();
                st.borrow().sync_add_form_to_ui(&u);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        ui.on_add_shift_date(move |delta| {
            if let Some(u) = ui_weak.upgrade() {
                {
                    let mut s = st.borrow_mut();
                    let base = parse_and_validate_date(&s.add_occurred_on)
                        .unwrap_or_else(|_| Local::now().date_naive());
                    if let Some(shifted) = base.checked_add_signed(chrono::Duration::days(delta as i64)) {
                        if (1970..=2100).contains(&shifted.year()) {
                            s.add_occurred_on = shifted.format("%Y-%m-%d").to_string();
                        }
                    }
                }
                st.borrow().sync_add_form_to_ui(&u);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        ui.on_add_set_today(move || {
            if let Some(u) = ui_weak.upgrade() {
                st.borrow_mut().add_occurred_on =
                    Local::now().date_naive().format("%Y-%m-%d").to_string();
                st.borrow().sync_add_form_to_ui(&u);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        ui.on_add_date_edited(move |val| {
            if let Some(u) = ui_weak.upgrade() {
                st.borrow_mut().add_occurred_on = val.to_string();
                st.borrow().sync_add_form_to_ui(&u);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        ui.on_add_note_edited(move |val| {
            if let Some(u) = ui_weak.upgrade() {
                let mut trimmed: String = val.chars().take(140).collect();
                if val.chars().count() > 140 {
                    trimmed = val.chars().take(140).collect();
                }
                st.borrow_mut().add_note = trimmed;
                st.borrow().sync_add_form_to_ui(&u);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_add_save(move || {
            let Some(u) = ui_weak.upgrade() else { return };
            let now = Instant::now();
            let job = {
                let mut s = st.borrow_mut();
                // 800 ms double-tap guard
                if let Some(prev_tap) = s.last_save_tap {
                    if now.duration_since(prev_tap) < Duration::from_millis(800) {
                        return;
                    }
                }
                if validate_amount(s.add_amount).is_err()
                    || s.add_category_id.is_empty()
                    || parse_and_validate_date(&s.add_occurred_on).is_err()
                {
                    return;
                }
                s.last_save_tap = Some(now);
                WorkerJob::SaveTransaction {
                    edit_id: s.edit_tx_id.clone(),
                    kind: s.add_kind.clone(),
                    amount: s.add_amount,
                    category_id: s.add_category_id.clone(),
                    occurred_on: s.add_occurred_on.clone(),
                    note: s.add_note.clone(),
                    refresh_ctx: s.refresh_context(&u),
                }
            };
            let _ = tx.send(job);
        });
    }

    // History Search (250 ms debounce) & Filters
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_history_search_edited(move |_q| {
            st.borrow_mut().hist_limit = 50;
            let ui_w = ui_weak.clone();
            let st_w = Rc::downgrade(&st);
            let tx_c = tx.clone();
            st.borrow_mut().search_debounce_timer.start(
                TimerMode::SingleShot,
                Duration::from_millis(250),
                move || {
                    if let (Some(u), Some(s_rc)) = (ui_w.upgrade(), st_w.upgrade()) {
                        let ctx = s_rc.borrow().refresh_context(&u);
                        let _ = tx_c.send(WorkerJob::RefreshHistory {
                            q: ctx.hist_q,
                            kind: ctx.hist_kind,
                            category_id: ctx.hist_cat,
                            from: ctx.hist_from,
                            to: ctx.hist_to,
                            limit: ctx.hist_limit,
                        });
                    }
                },
            );
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_history_toggle_filters(move || {
            if let Some(u) = ui_weak.upgrade() {
                u.set_history_filters_open(!u.get_history_filters_open());
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_history_set_kind(move |k| {
            if let Some(u) = ui_weak.upgrade() {
                u.set_history_filter_kind(k);
                st.borrow_mut().hist_limit = 50;
                let ctx = st.borrow().refresh_context(&u);
                let _ = tx.send(WorkerJob::RefreshHistory {
                    q: ctx.hist_q,
                    kind: ctx.hist_kind,
                    category_id: ctx.hist_cat,
                    from: ctx.hist_from,
                    to: ctx.hist_to,
                    limit: ctx.hist_limit,
                });
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_history_set_category(move |cid| {
            if let Some(u) = ui_weak.upgrade() {
                u.set_history_filter_category_id(cid);
                st.borrow_mut().hist_limit = 50;
                let ctx = st.borrow().refresh_context(&u);
                let _ = tx.send(WorkerJob::RefreshHistory {
                    q: ctx.hist_q,
                    kind: ctx.hist_kind,
                    category_id: ctx.hist_cat,
                    from: ctx.hist_from,
                    to: ctx.hist_to,
                    limit: ctx.hist_limit,
                });
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_history_set_dates(move |from, to| {
            if let Some(u) = ui_weak.upgrade() {
                let f_ok = from.is_empty() || parse_and_validate_date(from.as_str()).is_ok();
                let t_ok = to.is_empty() || parse_and_validate_date(to.as_str()).is_ok();
                if f_ok && t_ok {
                    st.borrow_mut().hist_limit = 50;
                    let ctx = st.borrow().refresh_context(&u);
                    let _ = tx.send(WorkerJob::RefreshHistory {
                        q: ctx.hist_q,
                        kind: ctx.hist_kind,
                        category_id: ctx.hist_cat,
                        from: ctx.hist_from,
                        to: ctx.hist_to,
                        limit: ctx.hist_limit,
                    });
                }
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_history_reset_filters(move || {
            if let Some(u) = ui_weak.upgrade() {
                u.set_history_search(SharedString::default());
                u.set_history_filter_kind(SharedString::default());
                u.set_history_filter_category_id(SharedString::default());
                u.set_history_filter_from(SharedString::default());
                u.set_history_filter_to(SharedString::default());
                st.borrow_mut().hist_limit = 50;
                let _ = tx.send(WorkerJob::RefreshHistory {
                    q: String::new(),
                    kind: String::new(),
                    category_id: String::new(),
                    from: String::new(),
                    to: String::new(),
                    limit: 50,
                });
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_history_load_more(move || {
            if let Some(u) = ui_weak.upgrade() {
                {
                    let mut s = st.borrow_mut();
                    s.hist_limit += 50;
                }
                let ctx = st.borrow().refresh_context(&u);
                let _ = tx.send(WorkerJob::RefreshHistory {
                    q: ctx.hist_q,
                    kind: ctx.hist_kind,
                    category_id: ctx.hist_cat,
                    from: ctx.hist_from,
                    to: ctx.hist_to,
                    limit: ctx.hist_limit,
                });
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_history_swipe_delete(move |id| {
            if let Some(u) = ui_weak.upgrade() {
                let ctx = st.borrow().refresh_context(&u);
                let _ = tx.send(WorkerJob::DeleteTransaction {
                    id: id.to_string(),
                    refresh_ctx: ctx,
                });
            }
        });
    }

    // Transaction Detail Modal & Edit / Delete / Undo
    {
        let tx = worker_tx.clone();
        ui.on_open_tx_detail(move |id| {
            let _ = tx.send(WorkerJob::OpenTxDetail { id: id.to_string() });
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_close_tx_detail(move || {
            if let Some(u) = ui_weak.upgrade() {
                u.set_detail_open(false);
                u.set_detail_confirm_delete(false);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let tx = worker_tx.clone();
        ui.on_detail_edit(move |id| {
            if let Some(u) = ui_weak.upgrade() {
                u.set_detail_open(false);
                u.set_detail_confirm_delete(false);
            }
            let _ = tx.send(WorkerJob::OpenAddForm {
                edit_tx_id: Some(id.to_string()),
                default_kind: "expense".to_string(),
            });
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_detail_request_delete(move || {
            if let Some(u) = ui_weak.upgrade() {
                u.set_detail_confirm_delete(true);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_detail_cancel_delete(move || {
            if let Some(u) = ui_weak.upgrade() {
                u.set_detail_confirm_delete(false);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_detail_confirm_delete_tx(move |id| {
            if let Some(u) = ui_weak.upgrade() {
                u.set_detail_open(false);
                u.set_detail_confirm_delete(false);
                let ctx = st.borrow().refresh_context(&u);
                let _ = tx.send(WorkerJob::DeleteTransaction {
                    id: id.to_string(),
                    refresh_ctx: ctx,
                });
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_snackbar_undo(move || {
            let Some(u) = ui_weak.upgrade() else { return };
            let undo_id = st.borrow_mut().last_deleted_tx_id.take();
            u.set_snackbar_shown(false);
            u.set_snackbar_show_undo(false);
            if let Some(id) = undo_id {
                let ctx = st.borrow().refresh_context(&u);
                let _ = tx.send(WorkerJob::RestoreTransaction {
                    id,
                    refresh_ctx: ctx,
                });
            }
        });
    }

    // Stats Period Navigation (with 0.75s directional slide + fade transition)
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_stats_change_kind(move |kind| {
            let today = Local::now().date_naive();
            let k = kind.to_string();
            let old_idx = period_kind_index(&st.borrow().stats_kind);
            let new_idx = period_kind_index(&k);
            if old_idx == new_idx {
                return;
            }
            let dir = if new_idx >= old_idx { 1 } else { -1 };
            let key = default_period_key_for_kind(&k, today);
            {
                let mut s = st.borrow_mut();
                s.stats_kind = k.clone();
                s.stats_key = key.clone();
            }
            if let Some(u) = ui_weak.upgrade() {
                u.set_stats_kind(SharedString::from(&k));
                trigger_stats_transition(&u, &st, dir);
            }
            let _ = tx.send(WorkerJob::RefreshStats {
                period_kind: k,
                period_key: key,
            });
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_stats_prev_period(move || {
            let today = Local::now().date_naive();
            let (kind, cur_key) = {
                let s = st.borrow();
                (s.stats_kind.clone(), s.stats_key.clone())
            };
            if let Some(prev_key) = step_period_key(&kind, &cur_key, false, today) {
                st.borrow_mut().stats_key = prev_key.clone();
                if let Some(u) = ui_weak.upgrade() {
                    trigger_stats_transition(&u, &st, -1);
                }
                let _ = tx.send(WorkerJob::RefreshStats {
                    period_kind: kind,
                    period_key: prev_key,
                });
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_stats_next_period(move || {
            let today = Local::now().date_naive();
            let (kind, cur_key) = {
                let s = st.borrow();
                (s.stats_kind.clone(), s.stats_key.clone())
            };
            if let Some(next_key) = step_period_key(&kind, &cur_key, true, today) {
                st.borrow_mut().stats_key = next_key.clone();
                if let Some(u) = ui_weak.upgrade() {
                    trigger_stats_transition(&u, &st, 1);
                }
                let _ = tx.send(WorkerJob::RefreshStats {
                    period_kind: kind,
                    period_key: next_key,
                });
            }
        });
    }

    // Settings & Category Management
    {
        let ui_weak = ui.as_weak();
        let tx = worker_tx.clone();
        ui.on_settings_navigate(move |page| {
            if let Some(u) = ui_weak.upgrade() {
                u.set_settings_subpage(page.clone());
                u.set_settings_replace_step(0);
                u.set_settings_wipe_step(0);
                if page.as_str() == "categories" {
                    let _ = tx.send(WorkerJob::RefreshCategories);
                }
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let tx = worker_tx.clone();
        ui.on_settings_select_cat_tab(move |kind| {
            if let Some(u) = ui_weak.upgrade() {
                u.set_settings_cat_tab(kind);
                u.set_settings_cat_form_open(false);
                let _ = tx.send(WorkerJob::RefreshCategories);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_settings_open_new_cat(move || {
            if let Some(u) = ui_weak.upgrade() {
                u.set_settings_cat_edit_id(SharedString::default());
                u.set_settings_cat_edit_is_system(false);
                u.set_settings_cat_name(SharedString::default());
                u.set_settings_cat_icon(SharedString::from("dots"));
                u.set_settings_cat_color(SharedString::from("#10B981"));
                u.set_settings_cat_form_open(true);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_settings_open_edit_cat(move |cat| {
            if let Some(u) = ui_weak.upgrade() {
                u.set_settings_cat_edit_id(cat.id);
                u.set_settings_cat_edit_is_system(cat.is_system);
                u.set_settings_cat_name(cat.name);
                u.set_settings_cat_icon(cat.icon);
                u.set_settings_cat_color(cat.color_hex);
                u.set_settings_cat_form_open(true);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_settings_close_cat_form(move || {
            if let Some(u) = ui_weak.upgrade() {
                u.set_settings_cat_form_open(false);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_settings_select_cat_icon(move |ic| {
            if let Some(u) = ui_weak.upgrade() {
                u.set_settings_cat_icon(ic);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_settings_select_cat_color(move |col| {
            if let Some(u) = ui_weak.upgrade() {
                u.set_settings_cat_color(col);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_settings_save_cat(move |name| {
            if let Some(u) = ui_weak.upgrade() {
                let edit_id_str = u.get_settings_cat_edit_id().to_string();
                let id = if edit_id_str.is_empty() {
                    None
                } else {
                    Some(edit_id_str)
                };
                let kind = u.get_settings_cat_tab().to_string();
                let icon = u.get_settings_cat_icon().to_string();
                let color_hex = u.get_settings_cat_color().to_string();
                let ctx = st.borrow().refresh_context(&u);
                let _ = tx.send(WorkerJob::UpsertCategory {
                    id,
                    name: name.to_string(),
                    kind,
                    icon,
                    color_hex,
                    refresh_ctx: ctx,
                });
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_settings_toggle_archive_cat(move |id, archived| {
            if let Some(u) = ui_weak.upgrade() {
                let ctx = st.borrow().refresh_context(&u);
                let _ = tx.send(WorkerJob::ArchiveCategory {
                    id: id.to_string(),
                    archived,
                    hard_delete: false,
                    refresh_ctx: ctx,
                });
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_settings_delete_cat(move |id| {
            if let Some(u) = ui_weak.upgrade() {
                let ctx = st.borrow().refresh_context(&u);
                let _ = tx.send(WorkerJob::ArchiveCategory {
                    id: id.to_string(),
                    archived: false,
                    hard_delete: true,
                    refresh_ctx: ctx,
                });
            }
        });
    }

    // Export / Import / Wipe callbacks
    {
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_backup_export_json(move || {
            let s = st.borrow();
            let _ = tx.send(WorkerJob::ExportBackup {
                is_csv: false,
                data_dir: s.data_dir.clone(),
                cache_dir: s.cache_dir.clone(),
            });
        });
    }
    {
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_backup_export_csv(move || {
            let s = st.borrow();
            let _ = tx.send(WorkerJob::ExportBackup {
                is_csv: true,
                data_dir: s.data_dir.clone(),
                cache_dir: s.cache_dir.clone(),
            });
        });
    }
    {
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_backup_import_merge(move || {
            let data_dir = st.borrow().data_dir.clone();
            let _ = tx.send(WorkerJob::RequestImportPicker {
                mode: "merge".to_string(),
                data_dir,
            });
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_backup_advance_replace(move || {
            if let Some(u) = ui_weak.upgrade() {
                let next = (u.get_settings_replace_step() + 1).min(2);
                u.set_settings_replace_step(next);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_backup_cancel_replace(move || {
            if let Some(u) = ui_weak.upgrade() {
                u.set_settings_replace_step(0);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_backup_execute_replace(move || {
            if let Some(u) = ui_weak.upgrade() {
                u.set_settings_replace_step(0);
            }
            let data_dir = st.borrow().data_dir.clone();
            let _ = tx.send(WorkerJob::RequestImportPicker {
                mode: "replace".to_string(),
                data_dir,
            });
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_wipe_advance(move || {
            if let Some(u) = ui_weak.upgrade() {
                let next = (u.get_settings_wipe_step() + 1).min(2);
                u.set_settings_wipe_step(next);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_wipe_cancel(move || {
            if let Some(u) = ui_weak.upgrade() {
                u.set_settings_wipe_step(0);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = state.clone();
        let tx = worker_tx.clone();
        ui.on_wipe_execute(move || {
            if let Some(u) = ui_weak.upgrade() {
                u.set_settings_wipe_step(0);
                let ctx = st.borrow().refresh_context(&u);
                let _ = tx.send(WorkerJob::WipeAllData { refresh_ctx: ctx });
            }
        });
    }
}

// ============================================================================
// Worker Thread: All DB calls run strictly off the UI thread via core::dispatch
// ============================================================================

fn call_core(cmd: &str, payload: Value) -> Result<Value, String> {
    let req = json!({
        "cmd": cmd,
        "payload": payload,
    })
    .to_string();
    let raw = duitku_core::dispatch(&req);
    let parsed: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    if parsed.get("ok").and_then(|v| v.as_bool()) == Some(true) {
        Ok(parsed.get("data").cloned().unwrap_or(Value::Null))
    } else {
        let msg = parsed
            .pointer("/error/message")
            .and_then(|v| v.as_str())
            .unwrap_or("Terjadi kesalahan")
            .to_string();
        Err(msg)
    }
}

#[derive(Clone)]
struct ProjectedCategory {
    id: String,
    name: String,
    kind: String,
    icon: String,
    color_hex: String,
    is_system: bool,
    is_archived: bool,
    tx_count: i32,
}

impl From<Category> for ProjectedCategory {
    fn from(c: Category) -> Self {
        Self {
            id: c.id,
            name: c.name,
            kind: c.kind,
            icon: c.icon,
            color_hex: c.color_hex,
            is_system: c.is_system != 0,
            is_archived: c.is_archived != 0,
            tx_count: c.tx_count as i32,
        }
    }
}

impl ProjectedCategory {
    fn to_slint(&self) -> UiCategory {
        UiCategory {
            id: SharedString::from(&self.id),
            name: SharedString::from(&self.name),
            kind: SharedString::from(&self.kind),
            icon: SharedString::from(&self.icon),
            color_hex: SharedString::from(&self.color_hex),
            tint: parse_hex_color(&self.color_hex),
            is_system: self.is_system,
            is_archived: self.is_archived,
            tx_count: self.tx_count,
        }
    }
}

fn tx_view_to_slint(t: &TransactionView) -> UiTxItem {
    UiTxItem {
        id: SharedString::from(&t.id),
        kind: SharedString::from(&t.kind),
        amount_text: SharedString::from(&t.formatted_amount),
        raw_amount_text: SharedString::from(&t.display_amount),
        category_id: SharedString::from(&t.category_id),
        category_name: SharedString::from(&t.category_name),
        category_icon: SharedString::from(&t.category_icon),
        category_tint: parse_hex_color(&t.category_color_hex),
        occurred_on: SharedString::from(&t.occurred_on),
        occurred_label: SharedString::from(&t.occurred_label),
        is_future: t.is_future,
        note: SharedString::from(&t.note),
    }
}

struct FullRefreshBundle {
    home_summary: SummaryResponse,
    stats_summary: SummaryResponse,
    history: ListTransactionsResponse,
    all_categories: Vec<ProjectedCategory>,
}

fn fetch_full_bundle(ctx: &RefreshContext) -> Result<FullRefreshBundle, String> {
    let home_val = call_core(
        "get_summary",
        json!({ "period": { "kind": ctx.home_kind, "key": ctx.home_key } }),
    )?;
    let home_summary: SummaryResponse =
        serde_json::from_value(home_val).map_err(|e| e.to_string())?;

    let stats_val = call_core(
        "get_summary",
        json!({ "period": { "kind": ctx.stats_kind, "key": ctx.stats_key } }),
    )?;
    let stats_summary: SummaryResponse =
        serde_json::from_value(stats_val).map_err(|e| e.to_string())?;

    let cat_ids: Option<Vec<String>> = if ctx.hist_cat.is_empty() {
        None
    } else {
        Some(vec![ctx.hist_cat.clone()])
    };
    let hist_val = call_core(
        "list_transactions",
        json!({
            "q": if ctx.hist_q.is_empty() { None } else { Some(ctx.hist_q.clone()) },
            "kind": if ctx.hist_kind.is_empty() { None } else { Some(ctx.hist_kind.clone()) },
            "category_ids": cat_ids,
            "from": if ctx.hist_from.is_empty() { None } else { Some(ctx.hist_from.clone()) },
            "to": if ctx.hist_to.is_empty() { None } else { Some(ctx.hist_to.clone()) },
            "limit": ctx.hist_limit,
            "offset": 0
        }),
    )?;
    let history: ListTransactionsResponse =
        serde_json::from_value(hist_val).map_err(|e| e.to_string())?;

    let cats_val = call_core(
        "list_categories",
        json!({ "kind": null, "include_archived": true }),
    )?;
    let raw_cats: Vec<Category> = serde_json::from_value(cats_val).map_err(|e| e.to_string())?;
    let all_categories = raw_cats.into_iter().map(ProjectedCategory::from).collect();

    Ok(FullRefreshBundle {
        home_summary,
        stats_summary,
        history,
        all_categories,
    })
}

fn apply_home_summary_on_ui(ui: &MainWindow, sum: &SummaryResponse) {
    ui.set_home_period_kind(SharedString::from(&sum.period.kind));
    ui.set_home_period_label(SharedString::from(&sum.period.label));
    ui.set_home_can_prev(sum.period.can_prev);
    ui.set_home_can_next(sum.period.can_next);
    ui.set_home_is_current_period(sum.is_current_period);
    ui.set_home_income_text(SharedString::from(format_rupiah(sum.income_total)));
    ui.set_home_expense_text(SharedString::from(format_rupiah(sum.expense_total)));
    ui.set_home_tx_count(sum.tx_count as i32);
    ui.set_home_balance_negative(sum.balance < 0);

    if sum.period.kind == "day" {
        ui.set_home_hero_caption(SharedString::from("Pengeluaran Hari Ini"));
        ui.set_home_hero_value(SharedString::from(format_rupiah(sum.expense_total)));
        if sum.month_avg_per_day > 0 {
            let cmp = if sum.expense_total <= sum.month_avg_per_day {
                format!(
                    "Di bawah rata-rata harian bulan ini ({})",
                    format_rupiah(sum.month_avg_per_day)
                )
            } else {
                format!(
                    "Di atas rata-rata harian bulan ini ({})",
                    format_rupiah(sum.month_avg_per_day)
                )
            };
            ui.set_home_hero_subtext(SharedString::from(cmp));
        } else {
            ui.set_home_hero_subtext(SharedString::default());
        }
        ui.set_home_delta_pct(SharedString::default());
    } else {
        ui.set_home_hero_caption(SharedString::from("Sisa Uang"));
        ui.set_home_hero_value(SharedString::from(format_rupiah(sum.balance)));
        ui.set_home_hero_subtext(SharedString::default());
        let delta_str = match sum.delta_pct {
            Some(d) if d > 0.0 => format!("+{d:.1}% vs lalu"),
            Some(d) => format!("{d:.1}% vs lalu"),
            None => String::new(),
        };
        ui.set_home_delta_pct(SharedString::from(delta_str));
    }

    ui.set_home_avg_per_day(SharedString::from(format_rupiah(sum.avg_per_day)));
    ui.set_home_projected_expense(SharedString::from(format_rupiah(sum.projected_expense)));
    ui.set_home_safe_to_spend(SharedString::from(format_rupiah(sum.safe_to_spend_per_day)));
    ui.set_home_active_days(SharedString::from(format!("{} hari", sum.active_days)));

    let biggest_txt = match sum.biggest_expense {
        Some(ref b) => {
            let title = if b.note.is_empty() {
                &b.category_name
            } else {
                &b.note
            };
            format!("{} · {}", title, format_rupiah(b.amount))
        }
        None => "—".to_string(),
    };
    ui.set_home_biggest_expense(SharedString::from(biggest_txt));

    if sum.period.kind == "year" {
        let monthly_avg = (sum.expense_total + 6) / 12;
        ui.set_home_yearly_avg_month(SharedString::from(format_rupiah(monthly_avg)));
        let max_m = sum
            .year_months_series
            .iter()
            .map(|s| s.expense_total)
            .max()
            .unwrap_or(0)
            .max(1);
        let ym_bars: Vec<UiSeriesBar> = sum
            .year_months_series
            .iter()
            .map(|s| UiSeriesBar {
                key: SharedString::from(&s.key),
                label: SharedString::from(&s.label),
                value_text: SharedString::from(format_rupiah(s.expense_total)),
                delta_text: SharedString::default(),
                ratio: if s.expense_total > 0 {
                    (s.expense_total as f32) / (max_m as f32)
                } else {
                    0.0
                },
                is_highlighted: false,
            })
            .collect();
        ui.set_home_year_months_series(ModelRc::new(VecModel::from(ym_bars)));
    }

    let breakdown: Vec<UiBreakdownItem> = sum
        .categories
        .iter()
        .map(|c| UiBreakdownItem {
            id: SharedString::from(&c.id),
            name: SharedString::from(&c.name),
            icon: SharedString::from(&c.icon),
            tint: parse_hex_color(&c.color_hex),
            total_text: SharedString::from(format_rupiah(c.total)),
            share_pct_text: SharedString::from(format!("{:.0}%", c.share * 100.0)),
            share_ratio: c.share as f32,
            count_text: SharedString::from(format!("({}x)", c.count)),
        })
        .collect();
    ui.set_home_breakdown(ModelRc::new(VecModel::from(breakdown)));

    let recent: Vec<UiTxItem> = sum.recent_transactions.iter().map(tx_view_to_slint).collect();
    ui.set_home_recent_tx(ModelRc::new(VecModel::from(recent)));
}

fn apply_stats_summary_on_ui(ui: &MainWindow, sum: &SummaryResponse) {
    ui.set_stats_kind(SharedString::from(&sum.period.kind));
    ui.set_stats_period_label(SharedString::from(&sum.period.label));
    ui.set_stats_can_prev(sum.period.can_prev);
    ui.set_stats_can_next(sum.period.can_next);
    ui.set_stats_is_current_period(sum.is_current_period);

    let max_val = sum
        .series
        .iter()
        .map(|s| s.expense_total)
        .max()
        .unwrap_or(0);
    let safe_denom = max_val.max(1);

    let total_series_exp: i64 = if sum.period.kind == "day" {
        sum.series.iter().map(|s| s.expense_total).sum()
    } else {
        sum.expense_total
    };

    ui.set_stats_total_expense(SharedString::from(format_rupiah(total_series_exp)));
    ui.set_stats_max_axis(SharedString::from(format_rupiah(max_val)));

    match sum.period.kind.as_str() {
        "day" => {
            ui.set_stats_chart_title(SharedString::from("Pengeluaran Harian Bulan Ini"));
            ui.set_stats_avg_axis(SharedString::from(format!(
                "Rata-rata/hari: {}",
                format_rupiah(sum.month_avg_per_day)
            )));
            let ratio = if max_val > 0 {
                (sum.month_avg_per_day as f32) / (safe_denom as f32)
            } else {
                0.0
            };
            ui.set_stats_avg_line_ratio(ratio);
            ui.set_stats_delta_badge(SharedString::default());
            ui.set_stats_secondary_avg(SharedString::default());
        }
        "month" => {
            ui.set_stats_chart_title(SharedString::from("Pengeluaran 12 Bulan"));
            ui.set_stats_avg_axis(SharedString::from(format!(
                "Rata-rata/hari: {}",
                format_rupiah(sum.avg_per_day)
            )));
            ui.set_stats_avg_line_ratio(0.0);
            let badge = match sum.delta_pct {
                Some(d) if d > 0.0 => format!("+{d:.1}% vs bln lalu"),
                Some(d) => format!("{d:.1}% vs bln lalu"),
                None => String::new(),
            };
            ui.set_stats_delta_badge(SharedString::from(badge));
            ui.set_stats_secondary_avg(SharedString::default());
        }
        _ => {
            ui.set_stats_chart_title(SharedString::from("Pengeluaran Tahunan"));
            let monthly_avg = (sum.expense_total + 6) / 12;
            ui.set_stats_avg_axis(SharedString::from(format!(
                "Rata-rata/bln: {}",
                format_rupiah(monthly_avg)
            )));
            ui.set_stats_avg_line_ratio(0.0);
            ui.set_stats_delta_badge(SharedString::default());
            ui.set_stats_secondary_avg(SharedString::from(format!(
                "Total tahun {}: {} · Rata-rata bulanan: {}",
                sum.period.key,
                format_rupiah(sum.expense_total),
                format_rupiah(monthly_avg)
            )));
        }
    }

    let bars: Vec<UiSeriesBar> = sum
        .series
        .iter()
        .enumerate()
        .map(|(idx, s)| {
            // For daily chart (~30 bars), show sparse readable X labels (1, 5, 10, 15, 20, 25, end)
            let label = if sum.period.kind == "day" {
                let day_num = idx + 1;
                if day_num == 1 || day_num % 5 == 0 || day_num == sum.series.len() {
                    s.label.clone()
                } else {
                    String::new()
                }
            } else {
                s.label.clone()
            };
            UiSeriesBar {
                key: SharedString::from(&s.key),
                label: SharedString::from(label),
                value_text: SharedString::from(format_rupiah(s.expense_total)),
                delta_text: SharedString::from(
                    s.delta_pct
                        .map(|d| format!("{d:+.0}%"))
                        .unwrap_or_default(),
                ),
                ratio: if max_val > 0 && s.expense_total > 0 {
                    (s.expense_total as f32) / (safe_denom as f32)
                } else {
                    0.0
                },
                is_highlighted: s.key == sum.period.key,
            }
        })
        .collect();
    ui.set_stats_bars(ModelRc::new(VecModel::from(bars)));

    match sum.biggest_expense {
        Some(ref b) => {
            ui.set_stats_biggest_title(SharedString::from(format_rupiah(b.amount)));
            let sub = if b.note.is_empty() {
                format!("{} · {}", b.category_name, b.occurred_on)
            } else {
                format!("{} ({}) · {}", b.note, b.category_name, b.occurred_on)
            };
            ui.set_stats_biggest_sub(SharedString::from(sub));
        }
        None => {
            ui.set_stats_biggest_title(SharedString::from("—"));
            ui.set_stats_biggest_sub(SharedString::from("Belum ada pengeluaran di periode ini"));
        }
    }

    match sum.peak_day {
        Some(ref p) => {
            ui.set_stats_peak_day_title(SharedString::from(format_rupiah(p.total)));
            ui.set_stats_peak_day_sub(SharedString::from(&p.label));
        }
        None => {
            ui.set_stats_peak_day_title(SharedString::from("—"));
            ui.set_stats_peak_day_sub(SharedString::from("Belum ada hari belanja"));
        }
    }

    ui.set_stats_active_days(SharedString::from(format!("{} hari", sum.active_days)));
    ui.set_stats_projected(SharedString::from(format_rupiah(sum.projected_expense)));
    ui.set_stats_safe_to_spend(SharedString::from(format_rupiah(sum.safe_to_spend_per_day)));
}

fn apply_history_on_ui(ui: &MainWindow, hist: &ListTransactionsResponse) {
    let mut daily_map = std::collections::HashMap::new();
    for g in &hist.daily_totals {
        let total_txt = if g.expense_total > 0 && g.income_total == 0 {
            format_signed_rupiah("expense", g.expense_total)
        } else if g.income_total > 0 && g.expense_total == 0 {
            format_signed_rupiah("income", g.income_total)
        } else if g.net_total >= 0 {
            format_signed_rupiah("income", g.net_total)
        } else {
            format_signed_rupiah("expense", -g.net_total)
        };
        daily_map.insert(g.occurred_on.clone(), (g.date_label.clone(), total_txt));
    }

    let mut rows: Vec<UiHistoryRow> = Vec::new();
    let mut last_date = String::new();

    for item in &hist.items {
        if item.occurred_on != last_date {
            last_date = item.occurred_on.clone();
            let (d_label, d_total) = daily_map
                .get(&item.occurred_on)
                .cloned()
                .unwrap_or_else(|| (item.occurred_label.clone(), String::new()));
            rows.push(UiHistoryRow {
                is_header: true,
                is_load_more: false,
                header_date: SharedString::from(d_label),
                header_total: SharedString::from(d_total),
                tx: UiTxItem::default(),
            });
        }
        rows.push(UiHistoryRow {
            is_header: false,
            is_load_more: false,
            header_date: SharedString::default(),
            header_total: SharedString::default(),
            tx: tx_view_to_slint(item),
        });
    }

    if hist.has_more {
        rows.push(UiHistoryRow {
            is_header: false,
            is_load_more: true,
            header_date: SharedString::default(),
            header_total: SharedString::default(),
            tx: UiTxItem::default(),
        });
    }

    ui.set_history_total_count(hist.total_count as i32);
    ui.set_history_rows(ModelRc::new(VecModel::from(rows)));
}

fn apply_categories_on_ui(ui: &MainWindow, all_cats: &[ProjectedCategory]) {
    let all_slint: Vec<UiCategory> = all_cats.iter().map(|c| c.to_slint()).collect();
    ui.set_history_all_categories(ModelRc::new(VecModel::from(all_slint)));

    let tab_kind = ui.get_settings_cat_tab().to_string();
    let managed: Vec<UiCategory> = all_cats
        .iter()
        .filter(|c| c.kind == tab_kind)
        .map(|c| c.to_slint())
        .collect();
    ui.set_settings_managed_categories(ModelRc::new(VecModel::from(managed)));
}

fn apply_bundle_on_ui(ui: &MainWindow, bundle: &FullRefreshBundle) {
    apply_home_summary_on_ui(ui, &bundle.home_summary);
    apply_stats_summary_on_ui(ui, &bundle.stats_summary);
    apply_history_on_ui(ui, &bundle.history);
    apply_categories_on_ui(ui, &bundle.all_categories);
}

fn spawn_worker_thread(
    rx: Receiver<WorkerJob>,
    ui_weak: Weak<MainWindow>,
    _state_unused_on_worker: Rc<RefCell<UiControllerState>>,
) {
    // Note: Rc<RefCell<UiControllerState>> is NOT Send; drop reference before spawning thread!
    drop(_state_unused_on_worker);

    let _ = thread::Builder::new()
        .name("duitku-core-worker".to_string())
        .spawn(move || {
            while let Ok(job) = rx.recv() {
                handle_worker_job(job, &ui_weak);
            }
        });
}

thread_local! {
    static UI_STATE_HANDLE: RefCell<Option<Rc<RefCell<UiControllerState>>>> = const { RefCell::new(None) };
}

pub fn register_ui_state_for_event_loop_with(ui: &MainWindow, data_dir: PathBuf, cache_dir: PathBuf) -> Sender<WorkerJob> {
    let today = Local::now().date_naive();
    let initial_month_key = format!("{:04}-{:02}", today.year(), today.month());
    let today_str = today.format("%Y-%m-%d").to_string();

    let (tx, rx) = mpsc::channel::<WorkerJob>();
    let _ = GLOBAL_WORKER_TX.set(tx.clone());

    let state = Rc::new(RefCell::new(UiControllerState {
        data_dir: data_dir.clone(),
        cache_dir,
        onboarding_amount: 0,
        home_kind: "month".to_string(),
        home_key: initial_month_key.clone(),
        stats_kind: "month".to_string(),
        stats_key: initial_month_key,
        hist_limit: 50,
        edit_tx_id: None,
        add_kind: "expense".to_string(),
        add_amount: 0,
        add_category_id: String::new(),
        add_occurred_on: today_str,
        add_note: String::new(),
        last_save_tap: None,
        last_deleted_tx_id: None,
        search_debounce_timer: Timer::default(),
        snackbar_timer: Timer::default(),
        home_transition_timer: Timer::default(),
        stats_transition_timer: Timer::default(),
    }));

    UI_STATE_HANDLE.with(|cell| {
        *cell.borrow_mut() = Some(state.clone());
    });

    let ui_weak = ui.as_weak();
    let _ = thread::Builder::new()
        .name("duitku-core-worker".to_string())
        .spawn(move || {
            while let Ok(job) = rx.recv() {
                handle_worker_job(job, &ui_weak);
            }
        });

    wire_ui_callbacks(ui, tx.clone(), state);
    let _ = tx.send(WorkerJob::Bootstrap { data_dir });
    tx
}

fn post_ui_toast(ui_weak: &Weak<MainWindow>, message: String, undo_id: Option<String>) {
    let ui_w = ui_weak.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(ui) = ui_w.upgrade() {
            UI_STATE_HANDLE.with(|cell| {
                if let Some(ref st) = *cell.borrow() {
                    trigger_snackbar(&ui, st, &message, undo_id);
                } else {
                    ui.set_snackbar_message(SharedString::from(message));
                    ui.set_snackbar_show_undo(undo_id.is_some());
                    ui.set_snackbar_shown(true);
                }
            });
        }
    });
}

fn handle_worker_job(job: WorkerJob, ui_weak: &Weak<MainWindow>) {
    match job {
        WorkerJob::Bootstrap { data_dir } => {
            let init_res = call_core("init", json!({ "data_dir": data_dir.to_string_lossy() }));
            match init_res {
                Ok(init_data) => {
                    let theme_mode = init_data
                        .pointer("/settings/theme")
                        .and_then(|v| v.as_str())
                        .unwrap_or("system")
                        .to_string();
                    let first_run_done = init_data
                        .pointer("/settings/first_run_done")
                        .and_then(|v| v.as_str())
                        .unwrap_or("false")
                        == "true";

                    let today = Local::now().date_naive();
                    let ym = format!("{:04}-{:02}", today.year(), today.month());
                    let ctx = RefreshContext {
                        home_kind: "month".to_string(),
                        home_key: ym.clone(),
                        stats_kind: "month".to_string(),
                        stats_key: ym,
                        hist_q: String::new(),
                        hist_kind: String::new(),
                        hist_cat: String::new(),
                        hist_from: String::new(),
                        hist_to: String::new(),
                        hist_limit: 50,
                    };
                    if let Ok(bundle) = fetch_full_bundle(&ctx) {
                        let ui_w = ui_weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = ui_w.upgrade() {
                                ui.global::<Theme>()
                                    .set_mode(SharedString::from(&theme_mode));
                                ui.set_show_onboarding(!first_run_done);
                                ui.set_onboarding_step(1);
                                apply_bundle_on_ui(&ui, &bundle);
                            }
                        });
                    }
                }
                Err(err) => {
                    log::error!("Core init failed: {err}");
                    post_ui_toast(ui_weak, err, None);
                }
            }
        }
        WorkerJob::SetTheme { mode } => {
            if let Err(err) = call_core("set_setting", json!({ "key": "theme", "value": mode })) {
                post_ui_toast(ui_weak, err, None);
            }
        }
        WorkerJob::FinishOnboarding {
            initial_income,
            theme_mode,
        } => {
            let _ = call_core(
                "set_setting",
                json!({ "key": "theme", "value": theme_mode }),
            );
            if initial_income > 0 {
                if let Ok(cats_val) = call_core(
                    "list_categories",
                    json!({ "kind": "income", "include_archived": false }),
                ) {
                    if let Ok(cats) = serde_json::from_value::<Vec<Category>>(cats_val) {
                        let gaji_cat = cats
                            .iter()
                            .find(|c| c.name.eq_ignore_ascii_case("gaji"))
                            .or_else(|| cats.first());
                        if let Some(cat) = gaji_cat {
                            let today_str =
                                Local::now().date_naive().format("%Y-%m-%d").to_string();
                            let _ = call_core(
                                "add_transaction",
                                json!({
                                    "kind": "income",
                                    "amount": initial_income,
                                    "category_id": cat.id,
                                    "occurred_on": today_str,
                                    "note": "Pemasukan awal bulan"
                                }),
                            );
                        }
                    }
                }
            }
            let _ = call_core(
                "set_setting",
                json!({ "key": "first_run_done", "value": "true" }),
            );

            let today = Local::now().date_naive();
            let ym = format!("{:04}-{:02}", today.year(), today.month());
            let ctx = RefreshContext {
                home_kind: "month".to_string(),
                home_key: ym.clone(),
                stats_kind: "month".to_string(),
                stats_key: ym,
                hist_q: String::new(),
                hist_kind: String::new(),
                hist_cat: String::new(),
                hist_from: String::new(),
                hist_to: String::new(),
                hist_limit: 50,
            };
            if let Ok(bundle) = fetch_full_bundle(&ctx) {
                let ui_w = ui_weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_w.upgrade() {
                        ui.set_show_onboarding(false);
                        apply_bundle_on_ui(&ui, &bundle);
                    }
                });
            }
        }
        WorkerJob::RefreshHome {
            period_kind,
            period_key,
        } => {
            match call_core(
                "get_summary",
                json!({ "period": { "kind": period_kind, "key": period_key } }),
            )
            .and_then(|v| serde_json::from_value::<SummaryResponse>(v).map_err(|e| e.to_string()))
            {
                Ok(sum) => {
                    let ui_w = ui_weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_w.upgrade() {
                            apply_home_summary_on_ui(&ui, &sum);
                        }
                    });
                }
                Err(err) => post_ui_toast(ui_weak, err, None),
            }
        }
        WorkerJob::RefreshStats {
            period_kind,
            period_key,
        } => {
            match call_core(
                "get_summary",
                json!({ "period": { "kind": period_kind, "key": period_key } }),
            )
            .and_then(|v| serde_json::from_value::<SummaryResponse>(v).map_err(|e| e.to_string()))
            {
                Ok(sum) => {
                    let ui_w = ui_weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_w.upgrade() {
                            apply_stats_summary_on_ui(&ui, &sum);
                        }
                    });
                }
                Err(err) => post_ui_toast(ui_weak, err, None),
            }
        }
        WorkerJob::RefreshHistory {
            q,
            kind,
            category_id,
            from,
            to,
            limit,
        } => {
            let cat_ids: Option<Vec<String>> = if category_id.is_empty() {
                None
            } else {
                Some(vec![category_id])
            };
            let res = call_core(
                "list_transactions",
                json!({
                    "q": if q.is_empty() { None } else { Some(q) },
                    "kind": if kind.is_empty() { None } else { Some(kind) },
                    "category_ids": cat_ids,
                    "from": if from.is_empty() { None } else { Some(from) },
                    "to": if to.is_empty() { None } else { Some(to) },
                    "limit": limit,
                    "offset": 0
                }),
            )
            .and_then(|v| {
                serde_json::from_value::<ListTransactionsResponse>(v).map_err(|e| e.to_string())
            });

            match res {
                Ok(hist) => {
                    let ui_w = ui_weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_w.upgrade() {
                            apply_history_on_ui(&ui, &hist);
                        }
                    });
                }
                Err(err) => post_ui_toast(ui_weak, err, None),
            }
        }
        WorkerJob::RefreshCategories => {
            if let Ok(val) = call_core(
                "list_categories",
                json!({ "kind": null, "include_archived": true }),
            ) {
                if let Ok(raw) = serde_json::from_value::<Vec<Category>>(val) {
                    let projected: Vec<ProjectedCategory> =
                        raw.into_iter().map(ProjectedCategory::from).collect();
                    let ui_w = ui_weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_w.upgrade() {
                            apply_categories_on_ui(&ui, &projected);
                        }
                    });
                }
            }
        }
        WorkerJob::OpenAddForm {
            edit_tx_id,
            default_kind,
        } => {
            if let Some(tx_id) = edit_tx_id {
                // Load existing transaction from core list/lookup
                let hist_res = call_core("list_transactions", json!({ "limit": 200, "offset": 0 }))
                    .and_then(|v| {
                        serde_json::from_value::<ListTransactionsResponse>(v)
                            .map_err(|e| e.to_string())
                    });
                if let Ok(hist) = hist_res {
                    if let Some(found) = hist.items.into_iter().find(|i| i.id == tx_id) {
                        let cats_val = call_core(
                            "list_categories",
                            json!({ "kind": found.kind, "include_archived": true }),
                        )
                        .unwrap_or(Value::Array(vec![]));
                        let cats: Vec<ProjectedCategory> =
                            serde_json::from_value::<Vec<Category>>(cats_val)
                                .unwrap_or_default()
                                .into_iter()
                                .filter(|c| c.is_archived == 0 || c.id == found.category_id)
                                .map(ProjectedCategory::from)
                                .collect();

                        let ui_w = ui_weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = ui_w.upgrade() {
                                let slint_cats: Vec<UiCategory> =
                                    cats.iter().map(|c| c.to_slint()).collect();
                                ui.set_add_categories(ModelRc::new(VecModel::from(slint_cats)));
                                UI_STATE_HANDLE.with(|cell| {
                                    if let Some(ref st) = *cell.borrow() {
                                        {
                                            let mut s = st.borrow_mut();
                                            s.edit_tx_id = Some(found.id.clone());
                                            s.add_kind = found.kind.clone();
                                            s.add_amount = found.amount;
                                            s.add_category_id = found.category_id.clone();
                                            s.add_occurred_on = found.occurred_on.clone();
                                            s.add_note = found.note.clone();
                                        }
                                        st.borrow().sync_add_form_to_ui(&ui);
                                    }
                                });
                                ui.set_add_sheet_open(true);
                            }
                        });
                    }
                }
            } else if let Ok(val) = call_core(
                "list_categories",
                json!({ "kind": default_kind, "include_archived": false }),
            ) {
                if let Ok(raw) = serde_json::from_value::<Vec<Category>>(val) {
                    let projected: Vec<ProjectedCategory> =
                        raw.into_iter().map(ProjectedCategory::from).collect();
                    let first_id = projected.first().map(|c| c.id.clone()).unwrap_or_default();
                    let ui_w = ui_weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_w.upgrade() {
                            let slint_cats: Vec<UiCategory> =
                                projected.iter().map(|c| c.to_slint()).collect();
                            ui.set_add_categories(ModelRc::new(VecModel::from(slint_cats)));
                            UI_STATE_HANDLE.with(|cell| {
                                if let Some(ref st) = *cell.borrow() {
                                    if st.borrow().add_category_id.is_empty() {
                                        st.borrow_mut().add_category_id = first_id;
                                    }
                                    st.borrow().sync_add_form_to_ui(&ui);
                                }
                            });
                        }
                    });
                }
            }
        }
        WorkerJob::LoadAddCategories { kind } => {
            if let Ok(val) = call_core(
                "list_categories",
                json!({ "kind": kind, "include_archived": false }),
            ) {
                if let Ok(raw) = serde_json::from_value::<Vec<Category>>(val) {
                    let projected: Vec<ProjectedCategory> =
                        raw.into_iter().map(ProjectedCategory::from).collect();
                    let first_id = projected.first().map(|c| c.id.clone()).unwrap_or_default();
                    let ui_w = ui_weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_w.upgrade() {
                            let slint_cats: Vec<UiCategory> =
                                projected.iter().map(|c| c.to_slint()).collect();
                            ui.set_add_categories(ModelRc::new(VecModel::from(slint_cats)));
                            UI_STATE_HANDLE.with(|cell| {
                                if let Some(ref st) = *cell.borrow() {
                                    st.borrow_mut().add_category_id = first_id;
                                    st.borrow().sync_add_form_to_ui(&ui);
                                }
                            });
                        }
                    });
                }
            }
        }
        WorkerJob::SaveTransaction {
            edit_id,
            kind,
            amount,
            category_id,
            occurred_on,
            note,
            refresh_ctx,
        } => {
            let is_edit = edit_id.is_some();
            let res = match edit_id {
                None => call_core(
                    "add_transaction",
                    json!({
                        "kind": kind,
                        "amount": amount,
                        "category_id": category_id,
                        "occurred_on": occurred_on,
                        "note": note
                    }),
                ),
                Some(id) => call_core(
                    "update_transaction",
                    json!({
                        "id": id,
                        "kind": kind,
                        "amount": amount,
                        "category_id": category_id,
                        "occurred_on": occurred_on,
                        "note": note
                    }),
                ),
            };

            match res {
                Ok(_) => {
                    if let Ok(bundle) = fetch_full_bundle(&refresh_ctx) {
                        let ui_w = ui_weak.clone();
                        let msg = if is_edit {
                            "Transaksi diperbarui".to_string()
                        } else {
                            "Transaksi berhasil disimpan".to_string()
                        };
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = ui_w.upgrade() {
                                ui.set_add_sheet_open(false);
                                apply_bundle_on_ui(&ui, &bundle);
                                UI_STATE_HANDLE.with(|cell| {
                                    if let Some(ref st) = *cell.borrow() {
                                        trigger_snackbar(&ui, st, &msg, None);
                                    }
                                });
                            }
                        });
                    }
                }
                Err(err) => post_ui_toast(ui_weak, err, None),
            }
        }
        WorkerJob::OpenTxDetail { id } => {
            let hist_res = call_core("list_transactions", json!({ "limit": 200, "offset": 0 }))
                .and_then(|v| {
                    serde_json::from_value::<ListTransactionsResponse>(v).map_err(|e| e.to_string())
                });
            if let Ok(hist) = hist_res {
                if let Some(found) = hist.items.into_iter().find(|i| i.id == id) {
                    let ui_w = ui_weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_w.upgrade() {
                            ui.set_detail_tx(tx_view_to_slint(&found));
                            ui.set_detail_confirm_delete(false);
                            ui.set_detail_open(true);
                        }
                    });
                }
            }
        }
        WorkerJob::DeleteTransaction { id, refresh_ctx } => {
            match call_core("delete_transaction", json!({ "id": id.clone() })) {
                Ok(_) => {
                    if let Ok(bundle) = fetch_full_bundle(&refresh_ctx) {
                        let ui_w = ui_weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = ui_w.upgrade() {
                                apply_bundle_on_ui(&ui, &bundle);
                                UI_STATE_HANDLE.with(|cell| {
                                    if let Some(ref st) = *cell.borrow() {
                                        trigger_snackbar(
                                            &ui,
                                            st,
                                            "Transaksi dihapus",
                                            Some(id),
                                        );
                                    }
                                });
                            }
                        });
                    }
                }
                Err(err) => post_ui_toast(ui_weak, err, None),
            }
        }
        WorkerJob::RestoreTransaction { id, refresh_ctx } => {
            match call_core("restore_transaction", json!({ "id": id })) {
                Ok(_) => {
                    if let Ok(bundle) = fetch_full_bundle(&refresh_ctx) {
                        let ui_w = ui_weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = ui_w.upgrade() {
                                apply_bundle_on_ui(&ui, &bundle);
                                UI_STATE_HANDLE.with(|cell| {
                                    if let Some(ref st) = *cell.borrow() {
                                        trigger_snackbar(
                                            &ui,
                                            st,
                                            "Transaksi dipulihkan",
                                            None,
                                        );
                                    }
                                });
                            }
                        });
                    }
                }
                Err(err) => post_ui_toast(ui_weak, err, None),
            }
        }
        WorkerJob::UpsertCategory {
            id,
            name,
            kind,
            icon,
            color_hex,
            refresh_ctx,
        } => {
            match call_core(
                "upsert_category",
                json!({
                    "id": id,
                    "name": name,
                    "kind": kind,
                    "icon": icon,
                    "color_hex": color_hex
                }),
            ) {
                Ok(_) => {
                    if let Ok(bundle) = fetch_full_bundle(&refresh_ctx) {
                        let ui_w = ui_weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = ui_w.upgrade() {
                                ui.set_settings_cat_form_open(false);
                                apply_bundle_on_ui(&ui, &bundle);
                                UI_STATE_HANDLE.with(|cell| {
                                    if let Some(ref st) = *cell.borrow() {
                                        trigger_snackbar(
                                            &ui,
                                            st,
                                            "Kategori disimpan",
                                            None,
                                        );
                                    }
                                });
                            }
                        });
                    }
                }
                Err(err) => post_ui_toast(ui_weak, err, None),
            }
        }
        WorkerJob::ArchiveCategory {
            id,
            archived,
            hard_delete,
            refresh_ctx,
        } => {
            match call_core(
                "archive_category",
                json!({
                    "id": id,
                    "archived": archived,
                    "hard_delete": hard_delete
                }),
            ) {
                Ok(_) => {
                    if let Ok(bundle) = fetch_full_bundle(&refresh_ctx) {
                        let msg = if hard_delete {
                            "Kategori dihapus permanen"
                        } else if archived {
                            "Kategori diarsipkan"
                        } else {
                            "Kategori diaktifkan kembali"
                        };
                        let ui_w = ui_weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = ui_w.upgrade() {
                                apply_bundle_on_ui(&ui, &bundle);
                                UI_STATE_HANDLE.with(|cell| {
                                    if let Some(ref st) = *cell.borrow() {
                                        trigger_snackbar(&ui, st, msg, None);
                                    }
                                });
                            }
                        });
                    }
                }
                Err(err) => post_ui_toast(ui_weak, err, None),
            }
        }
        WorkerJob::ExportBackup {
            is_csv,
            data_dir,
            cache_dir,
        } => {
            let stamp = Local::now().format("%Y%m%d-%H%M").to_string();
            let default_name = if is_csv {
                format!("duitku-transactions-{stamp}.csv")
            } else {
                format!("duitku-backup-{stamp}.json")
            };
            let cmd = if is_csv { "export_csv" } else { "export_json" };

            #[cfg(target_os = "android")]
            {
                let _ = data_dir;
                let _ = std::fs::create_dir_all(&cache_dir);
                let staged = cache_dir.join(&default_name);
                let staged_str = staged.to_string_lossy().to_string();
                match call_core(cmd, json!({ "to_path": staged_str, "from": null, "to": null })) {
                    Ok(_) => {
                        let mime = if is_csv { "text/csv" } else { "application/json" };
                        if let Err(e) =
                            crate::android_saf::launch_saf_export(&default_name, mime, &staged_str)
                        {
                            post_ui_toast(ui_weak, format!("Gagal membuka SAF: {e}"), None);
                        }
                    }
                    Err(err) => post_ui_toast(ui_weak, err, None),
                }
            }

            #[cfg(not(target_os = "android"))]
            {
                let _ = cache_dir;
                let exports_dir = data_dir.join("exports");
                let _ = std::fs::create_dir_all(&exports_dir);
                let out_path = exports_dir.join(&default_name);
                let out_str = out_path.to_string_lossy().to_string();
                match call_core(cmd, json!({ "to_path": out_str, "from": null, "to": null })) {
                    Ok(_) => {
                        if !is_csv {
                            let _ = std::fs::copy(&out_path, exports_dir.join("latest-backup.json"));
                        }
                        post_ui_toast(
                            ui_weak,
                            format!("Diekspor ke {default_name}"),
                            None,
                        );
                    }
                    Err(err) => post_ui_toast(ui_weak, err, None),
                }
            }
        }
        WorkerJob::RequestImportPicker { mode, data_dir } => {
            #[cfg(target_os = "android")]
            {
                let _ = data_dir;
                if let Err(e) = crate::android_saf::launch_saf_import(&mode) {
                    post_ui_toast(ui_weak, format!("Gagal membuka pemilih file: {e}"), None);
                }
            }

            #[cfg(not(target_os = "android"))]
            {
                let candidate = data_dir.join("exports").join("latest-backup.json");
                if !candidate.exists() {
                    post_ui_toast(
                        ui_weak,
                        "Tidak ada file exports/latest-backup.json untuk diimpor".to_string(),
                        None,
                    );
                    return;
                }
                let today = Local::now().date_naive();
                let ym = format!("{:04}-{:02}", today.year(), today.month());
                let ctx = RefreshContext {
                    home_kind: "month".to_string(),
                    home_key: ym.clone(),
                    stats_kind: "month".to_string(),
                    stats_key: ym,
                    hist_q: String::new(),
                    hist_kind: String::new(),
                    hist_cat: String::new(),
                    hist_from: String::new(),
                    hist_to: String::new(),
                    hist_limit: 50,
                };
                handle_worker_job(
                    WorkerJob::ImportFromPath {
                        from_path: candidate.to_string_lossy().to_string(),
                        mode,
                        cleanup_after: false,
                        refresh_ctx: ctx,
                    },
                    ui_weak,
                );
            }
        }
        WorkerJob::ImportFromPath {
            from_path,
            mode,
            cleanup_after,
            refresh_ctx,
        } => {
            let res = call_core(
                "import_json",
                json!({ "from_path": from_path, "mode": mode }),
            );
            if cleanup_after {
                let _ = std::fs::remove_file(&from_path);
            }
            match res {
                Ok(_) => {
                    if let Ok(bundle) = fetch_full_bundle(&refresh_ctx) {
                        let ui_w = ui_weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = ui_w.upgrade() {
                                apply_bundle_on_ui(&ui, &bundle);
                                UI_STATE_HANDLE.with(|cell| {
                                    if let Some(ref st) = *cell.borrow() {
                                        trigger_snackbar(
                                            &ui,
                                            st,
                                            "Backup JSON berhasil diimpor",
                                            None,
                                        );
                                    }
                                });
                            }
                        });
                    }
                }
                Err(err) => post_ui_toast(ui_weak, err, None),
            }
        }
        WorkerJob::WipeAllData { refresh_ctx } => {
            match call_core("wipe_data", json!({ "confirm": true })) {
                Ok(_) => {
                    if let Ok(bundle) = fetch_full_bundle(&refresh_ctx) {
                        let ui_w = ui_weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = ui_w.upgrade() {
                                ui.global::<Theme>().set_mode(SharedString::from("system"));
                                ui.set_settings_subpage(SharedString::from("root"));
                                ui.set_active_tab(0);
                                ui.set_onboarding_step(1);
                                ui.set_onboarding_income_display(SharedString::from("Rp0"));
                                ui.set_show_onboarding(true);
                                apply_bundle_on_ui(&ui, &bundle);
                                UI_STATE_HANDLE.with(|cell| {
                                    if let Some(ref st) = *cell.borrow() {
                                        st.borrow_mut().onboarding_amount = 0;
                                        trigger_snackbar(
                                            &ui,
                                            st,
                                            "Semua data berhasil dihapus",
                                            None,
                                        );
                                    }
                                });
                            }
                        });
                    }
                }
                Err(err) => post_ui_toast(ui_weak, err, None),
            }
        }
    }
}
