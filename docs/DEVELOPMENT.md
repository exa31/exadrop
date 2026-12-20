# Panduan Pengembangan — ExaDrop

## Struktur Cargo Workspace

```text
exadrop/
├── Cargo.toml               # Workspace root & crate `exadrop` (Axum + SQLite + web assets)
├── src/
│   ├── main.rs              # Standalone CLI server (`exadrop-server`)
│   ├── lib.rs               # Router builder, auto-port fallback, background auto-cleanup
│   ├── bin/migrate.rs       # CLI migrasi SQLite reversible (`up`/`down`/`status`/`create`)
│   ├── config/              # AppConfig (env + desktop `app_data_dir`)
│   ├── constants/           # Semantic error/response codes
│   ├── database/            # Embedded SQLite pool (WAL + foreign keys)
│   ├── modules/
│   │   ├── print_queue/     # DTO, repository, service, handler, storage & sanitization
│   │   ├── realtime/        # SSE & WebSocket endpoints
│   │   └── web/             # Embedded static assets (`include_str!`)
│   └── pkg/                 # Error mapping, JSON tracing, response envelope, validation
├── static/                  # 100% offline HTML/CSS/JS + inline SVG logo
├── src-tauri/               # Crate `exadrop-desktop` (Tauri v2 wrapper untuk macOS & Windows)
├── migrations/              # Pasangan migrasi SQLite `.up.sql` & `.down.sql`
├── tests/                   # Unit & integration test suite
├── assets/logo.png          # Logo brand ExaDrop (1024x1024 RGBA)
├── mikrotik/login.html      # Template redirect Hotspot MikroTik
└── .github/workflows/       # CI (`ci.yml`) & Mac/Windows Release (`release.yml`)
```

---

## Perintah Pengembangan

```bash
# Cek kualitas penuh (fmt + clippy -D warnings + seluruh test workspace)
make check

# Jalankan standalone HTTP server di localhost:8080 (tanpa Tauri)
make run

# Jalankan aplikasi desktop Tauri secara dev mode
make desktop-dev

# Build installer desktop Tauri lokal
make desktop-build

# Kelola migrasi SQLite
make migrate-up
make migrate-down
make migrate-status
make migrate-create name=tambah_kolom_contoh
```

---

## Pengujian (Unit & Integration Tests)

- **`tests/unit_storage_test.rs`**: sanitasi nama file (path traversal, karakter ilegal Windows, reserved names, Unicode, nama panjang), klasifikasi kategori file, proteksi XSS inline preview (SVG/HTML/JS), `Content-Disposition`, dan isolasi/pembersihan direktori `StorageManager`.
- **`tests/unit_core_test.rs`**: `AppConfig::for_desktop`, semantic `AppError` JSON responses, `BaseResponse` & `PaginatedResponse`, extractor validasi (`ValidatedJson`, `ValidatedQuery`, `ValidatedPath`, `ValidatedForm`), fan-out `RealtimeHub`, dan fallback port `bind_server_listener`.
- **`tests/print_queue_integration_test.rs`**: migrasi reversible SQLite (`up -> down -> up`), validasi aset 100% offline (tanpa URL `https://`), redirect Captive Portal probes, validasi multipart (kosong, terlalu besar, terlalu banyak), upload konkuren (`#01..#05` unik berurutan), dan lifecycle lengkap job + cleanup fisik.

---

## Rilis Versi Baru (CI/CD GitHub Releases)

Workflow `.github/workflows/release.yml` otomatis membangun:
- **macOS Universal (`.dmg`)** — Apple Silicon & Intel
- **Windows x64 (`.msi` & `-setup.exe`)**

Untuk membuat rilis baru:

```bash
git tag -a v0.2.0 -m "ExaDrop v0.2.0"
git push origin v0.2.0
```
