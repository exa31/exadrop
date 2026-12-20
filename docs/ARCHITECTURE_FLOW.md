# Arsitektur & Alur Lengkap ExaDrop (`v0.5.0`)

Dokumen ini menjelaskan secara menyeluruh bagaimana **ExaDrop** bekerja dari ujung ke ujung: mulai dari HP pelanggan terhubung ke Wi-Fi, file diunggah dan disimpan, keamanan/isolasi antar jaringan, hingga mekanisme **Multi-PC** dan **Pindah Server 1 Klik** berbasis `print.lokal`.

---

## 1. Gambaran Besar Arsitektur

```mermaid
flowchart TD
    HP["HP Pelanggan (Wi-Fi PRINT-EXADROP)"] -->|"DNS: print.lokal & HTTP :8080"| MT["Router MikroTik (Virtual AP wlan-exadrop)"]
    HP4G["HP Pelanggan (Paket Data 4G/5G)"] -.->|"HTTPS via Cloudflare Tunnel (Opsional)"| SRV
    MT -->|"Hanya izinkan TCP :8080 ke IP Server"| SRV["PC Kasir Utama (ExaDrop Desktop / Axum :8080)"]
    MT -.->|"DROP Internet & LAN Lain"| X["Internet / Printer / PC Lain"]
    SRV --> DB["SQLite Embedded (exadrop.db)"]
    SRV --> FS["Folder Lokal (uploads/YYYY-MM-DD/Q01_...)"]
    SRV -->|"Loopback 127.0.0.1:8080/dashboard"| UI1["Dashboard Kasir Utama (Tauri WebView)"]
    PC2["PC Kasir Tambahan (Chrome/Edge)"] -->|"UDP Broadcast :45871 (Auto-Discover)"| SRV
    PC2 -->|"HTTP :8080/dashboard + PIN Kasir"| SRV
```

**Prinsip Utama:**
- **100% Offline-first:** Tidak butuh internet, database eksternal, maupun CDN luar. Semua aset HTML/CSS/JS/SVG/QR di-embed di dalam binary Rust.
- **File tidak pernah numpang di MikroTik:** MikroTik hanya bertindak sebagai gerbang Wi-Fi, DHCP, DNS lokal (`print.lokal`), dan firewall isolasi. Semua file langsung mengalir ke PC Kasir Utama.
- **Zero-config saat pindah server:** Portal HTML (`hotspot-exadrop/login.html` & `rlogin.html`) mengarah ke `http://print.lokal:8080/`, bukan ke IP angka — sehingga mengganti PC server aktif **tidak perlu upload ulang HTML via FTP**.

---

## 2. Alur Lengkap Upload File Pelanggan

```mermaid
sequenceDiagram
    participant HP as HP Pelanggan
    participant MT as MikroTik (wlan-exadrop)
    participant AX as ExaDrop Server (:8080)
    participant DB as SQLite + Disk
    participant UI as Dashboard Kasir

    HP->>MT: Konek Wi-Fi PRINT-EXADROP (tanpa password)
    MT-->>HP: Beri IP DHCP 192.168.201.x + DNS 192.168.201.1
    MT-->>HP: Popup Captive Portal (hotspot-exadrop/login.html)
    Note over HP,MT: Redirect ke http://print.lokal:8080/
    HP->>MT: Query DNS print.lokal
    MT-->>HP: Jawab IP Server Aktif (mis. 192.168.2.13)
    HP->>AX: GET / (halaman upload mobile-first)
    AX-->>HP: Form upload (tanpa login, tanpa kode akses)
    HP->>AX: POST /api/v1/print-queue/uploads (multipart/form-data)
    AX->>DB: Stream ke .tmp/<uuid>/ + validasi ukuran & sanitasi nama
    AX->>DB: Pindah ke uploads/YYYY-MM-DD/Q01_<id>/<file>
    AX->>DB: Transaksi SQLite (INSERT job + files + nomor antrian #01)
    AX-->>HP: 201 Created + Kode Antrian #01
    AX-->>UI: SSE event job_created
    UI->>UI: Bunyi ding-dong + Toast + Kartu Antrian Baru
```

### Detail Tahapan di Backend
1. **Validasi & Rate Limit:** `UploadRateLimiter` membatasi maks `20 upload / 10 menit` per IP asli (mendukung `CF-Connecting-IP` bila lewat tunnel).
2. **Staging Aman:** File di-stream per chunk ke `<storage_dir>/.tmp/<upload_uuid>/` agar RAM tidak meledak meski ada banyak upload paralel.
3. **Sanitasi Nama File (`sanitize_filename` di `src/modules/print_queue/storage.rs`):** Menghapus path traversal (`../`), karakter terlarang Windows (`< > : " | ? *`), nama device reserved (`CON`, `NUL`, dll.), serta memblokir preview inline pada `SVG/HTML/XML` demi mencegah XSS di origin kasir.
4. **Nomor Antrian Harian Anti-Bentrok:** Dilindungi `queue_lock: tokio::sync::Mutex<()>` + transaksi SQLite WAL mode sehingga dua HP yang mengirim bersamaan tetap mendapat nomor unik berurutan (`#01`, `#02`, ...).
5. **Auto-Cleanup Privasi:** Background task berjalan tiap 30 menit menghapus antrian berstatus `completed` yang umurnya melebihi `24 jam` (file fisik di disk ikut dihapus).

---

## 3. Peta Lokasi File & Database di PC Kasir

| Mode Aplikasi | Database SQLite | Folder File Upload |
| --- | --- | --- |
| **macOS Desktop (`ExaDrop.app`)** | `~/Library/Application Support/com.exa31.exadrop/exadrop.db` | `~/Library/Application Support/com.exa31.exadrop/uploads/` |
| **Windows Desktop (`.exe` / `.msi`)** | `%APPDATA%\com.exa31.exadrop\exadrop.db` | `%APPDATA%\com.exa31.exadrop\uploads\` |
| **CLI Server (`exadrop-server`)** | `./data/exadrop.db` (env `DATABASE_URL`) | `./data/uploads/` (env `STORAGE_DIR`) |

Struktur folder upload:
```text
uploads/
├── .tmp/                         # Staging sementara (otomatis dibersihkan)
└── 2026-12-20/                   # Dikelompokkan per tanggal
    ├── Q01_a1b2c3d4/             # Kode antrian + 8 karakter UUID
    │   ├── 9f8e7d6c_tugas.pdf
    │   └── 1a2b3c4d_ktp.jpg
    └── Q02_e5f6a7b8/
        └── 3c4d5e6f_foto.png
```

---

## 4. Arsitektur Isolasi Keamanan (3 Lapisan)

ExaDrop dirancang agar **pelanggan di Wi-Fi maupun internet tidak pernah bisa mengintip file pelanggan lain atau menyentuh pengaturan router**.

| Rute / Endpoint | Pelanggan Wi-Fi / LAN / Tunnel (Tanpa PIN) | PC Kasir Tambahan (Dengan PIN Cookie) | PC Kasir Utama (`127.0.0.1` / `::1`) |
| --- | --- | --- | --- |
| `GET /` & `/assets/*` | Diizinkan (`200`) | Diizinkan (`200`) | Diizinkan (`200`) |
| `GET /api/v1/print-queue/config` | Diizinkan (`200`) | Diizinkan (`200`) | Diizinkan (`200`) |
| `POST /api/v1/print-queue/uploads` | Diizinkan (`201`, rate-limited) | Diizinkan (`201`) | Diizinkan (`201`) |
| `POST /api/v1/tunnel/unlock` | Diizinkan (rate-limited) | Diizinkan | Diizinkan |
| `/dashboard`, `/kasir`, `/admin`, `/poster-qr` | **Diblokir (`403` / `401` jika PIN aktif)** | Diizinkan (`200`) | Diizinkan (`200`) |
| `/api/v1/print-queue/jobs*`, `/files*`, `/cleanup*`, `/realtime/sse`, `/tunnel/*` | **Diblokir (`403`)** | Diizinkan (`200`) | Diizinkan (`200`) |
| `/api/v1/print-queue/jobs/:id/open-folder` & `/files/:id/reveal` | **Diblokir (`403`)** | **Diblokir (`403`)** | Diizinkan (`200`) |
| `/api/v1/mikrotik/*` & `/api/v1/peers/discover` | **Diblokir (`403`)** | **Diblokir (`403`)** | Diizinkan (`200`) |

### Isolasi di Level Router MikroTik (Virtual AP `wlan-exadrop`)
1. **Walled Garden IP ter-scope ke `server=hotspot-exadrop`** — pelanggan Wi-Fi voucher utama (`wlan1`) tidak ikut terpengaruh.
2. **Client Isolation (`default-forwarding=no`)** — antar HP di `PRINT-EXADROP` tidak bisa saling ping/akses.
3. **Firewall `chain=forward`:** Rule #1 `accept` hanya ke `<IP-Server>:<PORT>`, Rule #2 `drop` semua trafik lain (blokir internet & blokir perangkat LAN lain seperti printer atau PC admin).
4. **Firewall `chain=input`:** Memblokir akses ke port manajemen router (`21, 22, 23, 2006, 3108, 8291, 8728, 8729`) dari `wlan-exadrop`.

---

## 5. Di Mana IP Server Disimpan & Flow Pindah Server 1 Klik

### Di Aplikasi ExaDrop
**Tidak ada IP yang di-hardcode di aplikasi.** Setiap kali ExaDrop dibuka, aplikasi otomatis mendeteksi IP LAN aktif milik PC tersebut melalui fungsi `detect_local_ipv4()` (`src/modules/print_queue/storage.rs`).

### Di Router MikroTik
Hanya ada **3 titik dinamis** yang menyimpan IP server aktif (bisa dipindahkan dalam ~1 detik lewat RouterOS API tanpa FTP):

1. **DNS Static** (`/ip dns static`, comment `ExaDrop Portal Alias`): `print.lokal → <IP-Server-Aktif>`
2. **Walled Garden IP** (`/ip hotspot walled-garden ip`, comment `ExaDrop Print Server`): `dst-address=<IP-Server-Aktif>` `dst-port=8080` `server=hotspot-exadrop`
3. **Firewall Isolasi** (`/ip firewall filter`, chain `forward`, action `accept`, comment `ExaDrop Virtual Print`): `dst-address=<IP-Server-Aktif>` `dst-port=8080`

> **Kenapa file HTML tidak perlu disentuh lagi?**
> Karena sejak **`v0.5.0`**, `hotspot-exadrop/login.html` dan `rlogin.html` berisi redirect ke **`http://print.lokal:8080/`** (domain lokal), bukan ke alamat IP angka.

### Flow Pindah Server 1 Klik (`POST /api/v1/mikrotik/switch-server`)
1. Buka **ExaDrop** di PC baru (mis. `PC-B`).
2. Klik tombol **Multi-PC / Pindah** di header → pilih tab **Jadikan PC Ini Server Aktif**.
3. Klik **Scan MikroTik di LAN** → masukkan username/password router → klik **Pindahkan Server MikroTik ke PC Ini (1 Klik)**.
4. ExaDrop otomatis memperbarui **DNS Static**, **Walled Garden IP**, dan **Firewall Allow** ke IP `PC-B` (plus opsi **DHCP Static Lease**) dalam ~1 detik.
5. HP pelanggan yang konek ke `PRINT-EXADROP` otomatis langsung terhubung ke `PC-B` tanpa ganti Wi-Fi dan tanpa tahu servernya pindah!

---

## 6. Flow Multi-PC (1 Server Utama + Banyak PC Kasir Tambahan)

```mermaid
flowchart LR
    PC2["PC Kasir Tambahan"] -->|"1. UDP Broadcast :45871\nEXADROP_DISCOVER_V1"| LAN["LAN / Wi-Fi Toko"]
    LAN --> PC1["PC Server Utama (:8080)"]
    PC1 -->|"2. Reply JSON EXADROP_SERVER_V1\n(shop_name, host, port, has_remote_pin)"| PC2
    PC2 -->|"3. Buka http://<IP-PC1>:8080/dashboard"| PC1
    PC1 -->|"4. Verifikasi PIN Kasir -> Cookie HttpOnly"| PC2
```

### Kapan Pakai Multi-PC vs Kapan Pakai Pindah Server 1 Klik?

| Kebutuhan Operasional | Gunakan Mode | Kelebihan |
| --- | --- | --- |
| **2–5 PC kerja bareng setiap hari** | **Gabung ke PC Server Lain (Multi-PC + PIN)** | Semua antrian menyatu di 1 layar realtime, semua PC berbunyi *ding-dong!*, tidak perlu utak-atik MikroTik. |
| **PC utama mati / ganti laptop sementara** | **Jadikan PC Ini Server Aktif (1 Klik)** | MikroTik langsung pindah ke PC cadangan dalam ~1 detik tanpa FTP. File baru masuk langsung ke PC cadangan. |

> **Catatan:** Pada mode **Multi-PC**, tombol **Buka Folder / Explorer** hanya bekerja di PC Server Utama (demi keamanan OS). Dari PC Kasir Tambahan, kasir menggunakan tombol **Preview → Cetak** atau **Download**.

---

## 7. Flow Mode Online / Tunnel (Pelanggan Pakai Paket Data)

Untuk pelanggan yang enggan pindah Wi-Fi dan memilih menggunakan kuota seluler (4G/5G):
1. Buka **Mode Online / Tunnel** di Dashboard Kasir.
2. Pilih **Cloudflare Quick Tunnel** (gratis tanpa akun), **Named Tunnel** (domain sendiri), atau **Custom URL** (ngrok/Tailscale).
3. Klik **Aktifkan Online** → ExaDrop membuat **QR Code SVG secara offline** (bisa dicetak lewat `/poster-qr`).
4. Pelanggan scan QR dari HP dengan paket data → trafik masuk ke Cloudflare → diteruskan ke `http://127.0.0.1:8080/` dengan header `CF-Connecting-IP`.
5. Guard keamanan ExaDrop otomatis membedakan permintaan publik tersebut:
   - Upload pelanggan tetap **diizinkan & bebas kode akses** (dilindungi rate limiter).
   - Dashboard Kasir & Setup MikroTik tetap **terkunci ketat**.

---

## Referensi File Kode Utama

- **MikroTik API, Virtual AP & Switch Server:** [service.rs](file:///Users/macbookair/projects/mikrotik/upload-file/src/modules/mikrotik/service.rs), [handler.rs](file:///Users/macbookair/projects/mikrotik/upload-file/src/modules/mikrotik/handler.rs), [dto.rs](file:///Users/macbookair/projects/mikrotik/upload-file/src/modules/mikrotik/dto.rs)
- **UDP LAN Peer Discovery (Multi-PC):** [mod.rs](file:///Users/macbookair/projects/mikrotik/upload-file/src/modules/peers/mod.rs)
- **Security Guard (Loopback / PIN / Rate Limit):** [mod.rs](file:///Users/macbookair/projects/mikrotik/upload-file/src/pkg/security/mod.rs), [handler.rs](file:///Users/macbookair/projects/mikrotik/upload-file/src/modules/print_queue/handler.rs), [mod.rs](file:///Users/macbookair/projects/mikrotik/upload-file/src/modules/web/mod.rs)
- **Storage, Sanitasi & Deteksi IP:** [storage.rs](file:///Users/macbookair/projects/mikrotik/upload-file/src/modules/print_queue/storage.rs), [config/mod.rs](file:///Users/macbookair/projects/mikrotik/upload-file/src/config/mod.rs)
