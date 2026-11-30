use std::path::PathBuf;

fn main() {
    let data_dir = std::env::var("DUITKU_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(".duitku-data")
        });

    if let Err(err) = duitku_app::run_desktop_app(data_dir) {
        eprintln!("Gagal menjalankan HM(Habit and Money) Tracker: {err}");
        std::process::exit(1);
    }
}
