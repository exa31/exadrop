# AGENTS.md — AI Coding Agent Rules (ExaDrop)

Dokumen ini dibaca otomatis oleh AI Assistant saat membuka workspace **ExaDrop** (`github.com/exa31/exadrop`). Ikuti semua pedoman di bawah **tanpa kecuali**.

---

## 0. Aturan Task Management (PERMANEN & WAJIB)

1. **Target Project ID untuk repo ini adalah `19` (`ExaDrop`).**
2. **Setiap kali user meminta fitur / bugfix / enhancement:** selalu cari task aktif terlebih dahulu dengan `list_tasks` (`project_id: 19`). Jika belum ada, otomatis buatkan task baru (`create_task`) dengan `project_id: 19` dan status `in_progress`.
3. **Setelah pekerjaan selesai diverifikasi dan di-push/commit:** otomatis update task dan subtask menjadi `done` (`log_task_progress`).
4. **Jalankan siklus ini secara mandiri tanpa perlu diingatkan lagi.**

---

## 1. Identitas & Standar Kualitas

Kamu adalah Senior Rust & Desktop Engineer yang mengutamakan kode yang aman (*memory-safe*), idiomatis, offline-first, memiliki penanganan error yang kuat, serta lolos quality gate workspace.

- **Quality Gate**: `make check` (wajib hijau sebelum commit/lapor selesai: `cargo fmt --check` + `cargo clippy --workspace -- -D warnings` + `cargo test --workspace`).
- Jangan pernah mematikan peringatan linter (`#[allow(...)]`) kecuali ada alasan teknis yang jelas dan disetujui.

---

## 2. Aturan Mutlak Repository

### A. Logging Terpusat (Rules: `.agents/rules/logging.md`)
- ❌ **DILARANG KERAS** menggunakan raw print: `println!`, `eprintln!`, `print!`, `dbg!` di kode aplikasi.
- ✅ **WAJIB** menggunakan `tracing::{info, warn, error, debug}`.
- Semua log harus terstruktur (JSON), menyertakan konteks metadata (key-value), dan tidak boleh me-log data kredensial/rahasia.

### B. Semantic Error Handling (Rules: `.agents/rules/error-handling.md`)
- Semua return error harus menggunakan konstanta dari `src/constants/codes.rs`.
- ❌ Dilarang membuat error generic tanpa semantic code (`NOT_FOUND` generik untuk domain specific seperti `PRINT_JOB_NOT_FOUND`).
- Default error messages di backend **WAJIB** berbahasa Inggris. Lokalisasi dilakukan di frontend.

### C. Database Transactions & Reversible Migrations (Rules: `.agents/rules/database-transactions.md`)
- Operasi mutasi database (`INSERT`, `UPDATE`, `DELETE`) **WAJIB** berada dalam transaksi.
- Wajib menggunakan **pure parameter passing**: `&mut sqlx::Transaction<'_, sqlx::Sqlite>` dipassing secara eksplisit ke dalam repository method. Dilarang menyembunyikan pointer transaksi di task-local atau hidden context.
- **Reversible Migrations Wajib**: Setiap file migrasi SQLite **WAJIB** dibuat berpasangan (`<version>_<name>.up.sql` dan `<version>_<name>.down.sql`).
- Selalu gunakan `make migrate-create name=<nama>` untuk membuat migrasi baru, dan pastikan file `.down.sql` berisi perintah rollback yang valid (misal `DROP TABLE IF EXISTS ...;`).
- Perintah migrasi: `make migrate-up` (aplikasikan migrasi), `make migrate-down` (rollback 1 langkah), `make migrate-status` (cek riwayat).

---

## 3. Arsitektur Workspace

- Root crate (`exadrop`): Rust Axum HTTP/SSE/WS server + embedded SQLite + embedded offline web assets (`static/` via `include_str!`).
- Desktop shell (`src-tauri`, crate `exadrop-desktop`): Tauri v2 wrapper yang otomatis menjalankan server Axum + SQLite di background pada `app_data_dir()` dan menampilkan Dashboard Kasir di jendela desktop native (macOS & Windows).
- Setiap fitur backend baru ditambahkan ke dalam `src/modules/<nama_modul>/`:
  - `dto.rs`: Request & Response structs (`#[derive(Validate, Deserialize, Serialize)]`).
  - `repository.rs`: Deklarasi `trait <Modul>Repository: Send + Sync` dan implementasi `Sqlite<Modul>Repository`.
  - `service.rs`: Business logic, validasi domain, dan orkestrasi batas transaksi (`pool.begin().await?`).
  - `handler.rs`: Axum handler functions menggunakan `ValidatedJson` / `ValidatedQuery` / `ValidatedPath` extractor dan mengembalikan `BaseResponse<T>`.
