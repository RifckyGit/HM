slint::include_modules!();

pub mod bridge;

use std::path::PathBuf;

use slint::ComponentHandle;

/// Shared desktop/host application runner.
pub fn run_desktop_app(data_dir: PathBuf) -> Result<(), slint::PlatformError> {
    let cache_dir = data_dir.join("cache");
    let ui = MainWindow::new()?;
    let _worker = bridge::register_ui_state_for_event_loop_with(&ui, data_dir, cache_dir);
    ui.run()
}

#[cfg(target_os = "android")]
pub mod android_saf {
    use std::sync::OnceLock;

    use chrono::{Datelike, Local};
    use jni::objects::{JClass, JObject, JString, JValue};
    use jni::sys::{jboolean, jfloat};
    use jni::{JNIEnv, JavaVM};
    use slint::{ComponentHandle, SharedString, Weak};

    use crate::bridge::{
        send_global_worker_job, show_snackbar_from_any_thread, RefreshContext, WorkerJob,
    };
    use crate::{MainWindow, Theme};

    struct AndroidGlobalHandles {
        app: slint::android::AndroidApp,
        ui_weak: Weak<MainWindow>,
    }

    // AndroidApp and Weak<MainWindow> are both Send + Sync
    static ANDROID_HANDLES: OnceLock<AndroidGlobalHandles> = OnceLock::new();

    pub fn set_android_handles(app: slint::android::AndroidApp, ui_weak: Weak<MainWindow>) {
        let _ = ANDROID_HANDLES.set(AndroidGlobalHandles { app, ui_weak });
    }

    pub fn apply_initial_safe_insets(ui: &MainWindow) {
        let mut top_dp: f32 = 48.0;
        let mut bottom_dp: f32 = 0.0;

        if let Some(handles) = ANDROID_HANDLES.get() {
            unsafe {
                if let Ok(vm) = JavaVM::from_raw(handles.app.vm_as_ptr() as *mut _) {
                    if let Ok(mut env) = vm.attach_current_thread() {
                        let activity = JObject::from_raw(handles.app.activity_as_ptr() as *mut _);
                        if let Ok(val) = env.call_method(&activity, "getSafeTopDp", "()F", &[]) {
                            if let Ok(v) = val.f() {
                                top_dp = v.max(40.0);
                            }
                        }
                        if let Ok(val) = env.call_method(&activity, "getSafeBottomDp", "()F", &[]) {
                            if let Ok(v) = val.f() {
                                bottom_dp = v.max(0.0);
                            }
                        }
                        // Do not drop borrowed activity global ref wrapper improperly; leak local JObject wrapper
                        std::mem::forget(activity);
                    }
                }
            }
        }

        ui.global::<Theme>().set_safe_top(top_dp);
        ui.global::<Theme>().set_safe_bottom(bottom_dp);
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_id_duitku_app_MainActivity_nativeOnSafeAreaChanged(
        _env: JNIEnv<'_>,
        _cls: JClass<'_>,
        top_dp: jfloat,
        bottom_dp: jfloat,
    ) {
        let top = top_dp.max(40.0);
        let bottom = bottom_dp.max(0.0);
        if let Some(handles) = ANDROID_HANDLES.get() {
            let ui_w = handles.ui_weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ui.global::<Theme>().set_safe_top(top);
                    ui.global::<Theme>().set_safe_bottom(bottom);
                }
            });
        }
    }

    pub fn launch_saf_export(
        default_name: &str,
        mime_type: &str,
        staged_path: &str,
    ) -> Result<(), String> {
        let handles = ANDROID_HANDLES
            .get()
            .ok_or_else(|| "Android handles belum siap".to_string())?;
        unsafe {
            let vm = JavaVM::from_raw(handles.app.vm_as_ptr() as *mut _)
                .map_err(|e| e.to_string())?;
            let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
            let activity = JObject::from_raw(handles.app.activity_as_ptr() as *mut _);

            let j_name = env.new_string(default_name).map_err(|e| e.to_string())?;
            let j_mime = env.new_string(mime_type).map_err(|e| e.to_string())?;
            let j_path = env.new_string(staged_path).map_err(|e| e.to_string())?;

            let res = env.call_method(
                &activity,
                "openSafExport",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V",
                &[
                    JValue::Object(&j_name),
                    JValue::Object(&j_mime),
                    JValue::Object(&j_path),
                ],
            );
            std::mem::forget(activity);
            res.map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn launch_saf_import(mode: &str) -> Result<(), String> {
        let handles = ANDROID_HANDLES
            .get()
            .ok_or_else(|| "Android handles belum siap".to_string())?;
        unsafe {
            let vm = JavaVM::from_raw(handles.app.vm_as_ptr() as *mut _)
                .map_err(|e| e.to_string())?;
            let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
            let activity = JObject::from_raw(handles.app.activity_as_ptr() as *mut _);

            let j_mode = env.new_string(mode).map_err(|e| e.to_string())?;
            let res = env.call_method(
                &activity,
                "openSafImport",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&j_mode)],
            );
            std::mem::forget(activity);
            res.map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_id_duitku_app_MainActivity_nativeOnSafExportComplete(
        mut env: JNIEnv<'_>,
        _cls: JClass<'_>,
        _ok: jboolean,
        message: JString<'_>,
    ) {
        let msg: String = env
            .get_string(&message)
            .map(|s| s.into())
            .unwrap_or_else(|_| "Ekspor selesai".to_string());
        if let Some(handles) = ANDROID_HANDLES.get() {
            let ui_w = handles.ui_weak.clone();
            show_snackbar_from_any_thread(ui_w.clone(), msg.clone(), None);
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ui.set_snackbar_message(SharedString::from(msg));
                    ui.set_snackbar_shown(true);
                }
            });
        }
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_id_duitku_app_MainActivity_nativeOnSafImportPicked(
        mut env: JNIEnv<'_>,
        _cls: JClass<'_>,
        staged_path: JString<'_>,
        mode: JString<'_>,
    ) {
        let Ok(path_js) = env.get_string(&staged_path) else {
            return;
        };
        let Ok(mode_js) = env.get_string(&mode) else {
            return;
        };
        let path_str: String = path_js.into();
        let mode_str: String = mode_js.into();

        let today = Local::now().date_naive();
        let ym = format!("{:04}-{:02}", today.year(), today.month());
        send_global_worker_job(WorkerJob::ImportFromPath {
            from_path: path_str,
            mode: mode_str,
            cleanup_after: true,
            refresh_ctx: RefreshContext {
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
            },
        });
    }
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    let log_level = if cfg!(debug_assertions) {
        log::LevelFilter::Debug
    } else {
        log::LevelFilter::Warn
    };
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log_level)
            .with_tag("HMTracker"),
    );

    let data_dir = app
        .internal_data_path()
        .unwrap_or_else(|| PathBuf::from("/data/data/id.duitku.app/files"));
    let cache_dir = data_dir.join("cache");

    if let Err(err) = slint::android::init(app.clone()) {
        log::error!("Failed to initialize Slint Android backend: {err}");
        return;
    }

    match MainWindow::new() {
        Ok(ui) => {
            android_saf::set_android_handles(app, ui.as_weak());
            android_saf::apply_initial_safe_insets(&ui);
            let _worker = bridge::register_ui_state_for_event_loop_with(&ui, data_dir, cache_dir);
            if let Err(err) = ui.run() {
                log::error!("Slint event loop exited with error: {err}");
            }
        }
        Err(err) => {
            log::error!("Failed to instantiate MainWindow: {err}");
        }
    }
}
