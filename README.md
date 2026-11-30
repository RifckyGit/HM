# HM Tracker 

**HM tracker** adalah aplikasi Android pencatat keuangan pribadi berbasis **Rust + Slint + SQLite** yang dirancang sepenuhnya **offline-first**, cepat, minimalis, dan privat.

- **100% Privat & Offline**: Tanpa adanya akun, login, OTP, cloud sync, iklan, analitik, atau izin `INTERNET` pada `AndroidManifest.xml`.
- **Cepat**: Alur pencatatan dirancang ≤ 4 ketukan dari layar utama (`FAB +` → ketik nominal → pilih kategori → `Simpan`).
- **Kebenaran Data**: Nominal disimpan sebagai integer Rupiah (`i64`) tanpa desimal, tanggal transaksi disimpan sebagai `YYYY-MM-DD`, audit timestamp dalam epoch milliseconds UTC, dan seluruh agregasi keuangan dihitung langsung di SQLite (dengan `deleted_at IS NULL`).

---

## Struktur Repositori

```text
duitku/
├─ Cargo.toml
├─ crates/
│  ├─ core/
│  │  ├─ src/lib.rs               # Pintu tunggal `pub fn dispatch(request_json: &str) -> String`
│  │  ├─ src/db.rs                # SQLite WAL, foreign_keys=ON, migrasi, seed, purge >30 hari
│  │  ├─ src/models.rs            # DTO request/response, backup JSON & CSV
│  │  ├─ src/money.rs             # Format & parser Rupiah (i64)
│  │  ├─ src/period.rs            # Boundary harian/bulanan/tahunan & rumus bisnis
│  │  ├─ src/repo/                # Repository SQL murni (tanpa agregasi loop di memori)
│  │  ├─ src/service/             # Validasi domain, transaksi atomik import/export/wipe
│  │  └─ migrations/001_init.sql  # Skema tabel & partial index
│  └─ app/
│     ├─ src/lib.rs               # Entry point Android (`android_main`), JNI SAF & desktop runner
│     ├─ src/main.rs              # Runner aplikasi di host desktop
│     ├─ src/bridge.rs            # Worker thread non-blocking -> `slint::invoke_from_event_loop`
│     └─ ui/                      # Komponen UI Slint + ikon SVG
│        ├─ app.slint
│        ├─ theme.slint
│        ├─ components.slint
│        ├─ onboarding.slint
│        ├─ home.slint
│        ├─ add.slint
│        ├─ history.slint
│        ├─ stats.slint
│        ├─ settings.slint
│        └─ assets/icons/*.svg
└─ android/                       # Proyek Gradle Android (`minSdk 26`, `targetSdk 36`, SAF)
```

---

## Prasyarat Lingkungan

1. **Rust Toolchain** (Rust stable + `cargo`):
   ```bash
   rustup target add aarch64-linux-android
   cargo install cargo-ndk
   ```
2. **Java & Gradle**:
   - JDK 17 atau JDK 21 (`JAVA_HOME` terpasang)
   - Gradle 8.7+ (atau gunakan `./gradlew` wrapper di `android/`)
3. **Android SDK & NDK** (untuk build APK):
   - `platforms;android-36` (`minSdk = 26`, `targetSdk = 36`)
   - `ndk;30.0.16248370` (atau setara, pastikan `ANDROID_HOME` dan `ANDROID_NDK_ROOT` mengarah ke lokasi SDK/NDK)

---

## 1. Build & Jalankan Test Core (Tanpa Android)

Seluruh logika bisnis, aturan periode, migrasi SQLite, soft-delete/restore, serta export/import dapat diuji langsung di host:

```bash
# Build crate core
cargo build -p duitku-core --release

# Jalankan seluruh unit test & integration test
cargo test -p duitku-core
```

---

## 2. Build & Jalankan UI App di Host Desktop

UI Slint beserta worker-thread bridge dapat dibuild dan dijalankan secara lokal di host:

```bash
# Build crate app (bin + lib)
cargo build -p duitku-app

# Jalankan UI desktop (database lokal otomatis dibuat di ./.duitku-data/duitku.db)
cargo run -p duitku-app
```

---

## 3. Build APK Debug Android

Task Gradle `assembleDebug` secara otomatis menjalankan `cargo-ndk` untuk mengompilasi pustaka native `libduitku_app.so` (`arm64-v8a`) ke `android/app/src/main/jniLibs/` sebelum memaketkan APK.

```bash
export ANDROID_HOME=/opt/android-sdk
export ANDROID_NDK_ROOT="$ANDROID_HOME/ndk/30.0.16248370"

# Opsi A: Satu perintah lewat Gradle (otomatis memanggil cargo-ndk)
cd android
./gradlew assembleDebug
```

Atau bila ingin menjalankan langkah kompilasi native Rust secara manual terlebih dahulu:

```bash
# Opsi B: Build .so manual lalu paketkan APK
cargo ndk -t arm64-v8a -o android/app/src/main/jniLibs build -p duitku-app --lib
cd android && ./gradlew assembleDebug
```

File APK hasil build tersedia di:
```text
android/app/build/outputs/apk/debug/app-debug.apk
```

### Verifikasi Tidak Ada Permission `INTERNET`

Anda dapat memverifikasi manifest APK yang dihasilkan menggunakan `aapt2`:

```bash
$ANDROID_HOME/build-tools/35.0.0/aapt2 dump permissions android/app/build/outputs/apk/debug/app-debug.apk
```
Output hanya menampilkan `package: id.duitku.app` tanpa `uses-permission: name='android.permission.INTERNET'`.

---

## Kontrak Core API (`duitku_core::dispatch`)

Core mengekspos satu pintu JSON sinkron yang dipanggil oleh worker thread:

```rust
pub fn dispatch(request_json: &str) -> String;
```

Daftar perintah (`cmd`) yang didukung:
- `init`
- `add_transaction`
- `update_transaction`
- `delete_transaction`
- `restore_transaction`
- `list_transactions`
- `get_summary`
- `list_categories`
- `upsert_category`
- `archive_category`
- `get_settings`
- `set_setting`
- `export_json`
- `export_csv`
- `import_json` (`merge` | `replace`)
- `wipe_data`
