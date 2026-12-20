<p align="center">
  <img src="assets/logo.png" alt="ExaDrop Logo" width="128" />
</p>

<h1 align="center">ExaDrop</h1>

<p align="center">
  <strong>Offline-first LAN Print &amp; Captive Portal Upload Desktop App</strong><br/>
  Tauri v2 &bull; Rust Axum &bull; Embedded SQLite &bull; Realtime SSE &bull; MikroTik Ready
</p>

<p align="center">
  <a href="https://github.com/exa31/exadrop/releases"><img alt="GitHub Releases" src="https://img.shields.io/github/v/release/exa31/exadrop?color=1d4ed8&label=Download" /></a>
  <a href="https://github.com/exa31/exadrop/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/exa31/exadrop/actions/workflows/ci.yml/badge.svg" /></a>
</p>

---

**ExaDrop** memungkinkan pelanggan layanan fotokopi & print mengirim file langsung dari HP ke PC kasir melalui Wi-Fi MikroTik lokal — **tanpa internet, tanpa kuota, tanpa login, dan tanpa install aplikasi di HP pelanggan**.

## Cara Kerja

1. **PC Kasir** menjalankan aplikasi desktop **ExaDrop** (`.dmg` di macOS / `.msi` atau `-setup.exe` di Windows).
   - Server Axum + database SQLite tertanam otomatis berjalan di dalam aplikasi.
   - Tidak perlu install PostgreSQL, Redis, atau setup server manual.
   - Jendela aplikasi langsung menampilkan **Dashboard Kasir** secara realtime.
2. **HP Pelanggan** terhubung ke Wi-Fi MikroTik toko:
   - Otomatis diarahkan ke halaman upload mobile-first ExaDrop (`http://<IP-PC-KASIR>:8080/`).
   - Pilih foto atau dokumen -> kirim -> file langsung masuk ke Dashboard Kasir dengan bunyi notifikasi *ding-dong!* dan kode antrian (misal `#01`, `#04`).

---

## Download Aplikasi (macOS & Windows)

Buka halaman **[GitHub Releases](https://github.com/exa31/exadrop/releases)**:

- **macOS (Apple Silicon & Intel Universal):** Unduh `ExaDrop_*.dmg`, buka, lalu seret ke `Applications`.
  - Jika muncul peringatan Gatekeeper karena build open-source belum di-notarize Apple, jalankan sekali di Terminal:
    ```bash
    xattr -cr /Applications/ExaDrop.app
    ```
- **Windows (x64):** Unduh `ExaDrop_*-setup.exe` (NSIS) atau `ExaDrop_*.msi`, lalu jalankan installer.

> **Info Privasi & Data:** Pada mode aplikasi desktop, database SQLite (`exadrop.db`) dan file upload pelanggan (`uploads/`) disimpan secara rapi di folder data aplikasi OS (terpisah per tanggal & nomor antrian).

---

## Fitur Utama

### Halaman Pelanggan (`/` — Mobile-First)
- Tanpa login, tanpa aplikasi tambahan, 100% offline (0 CDN, 0 font online).
- Input opsional **Nama / Keterangan** (contoh: `Budi - 2 lembar`).
- **3 Tombol Pilih File Terpisah**:
  1. **Pilih Foto / Gambar** (`accept="image/*"`, multi-file) -> Galeri / Kamera HP.
  2. **Pilih Dokumen (PDF / Word / Excel)** (multi-file) -> File Manager / Dokumen.
  3. **Semua File / Lainnya** (tanpa filter `accept`) -> cadangan jika file tidak muncul.
- Tips lokasi file WhatsApp (`Dokumen / Download` atau `WhatsApp Documents`).
- Banner fallback untuk mini-browser Captive Portal + tombol salin alamat lokal.
- Preview daftar file terpilih (thumbnail gambar + badge tipe dokumen + ukuran + tombol hapus), progress bar upload real-time, dan layar sukses dengan nomor antrian besar.

### Dashboard Kasir (`/dashboard`, `/kasir`, `/admin`)
- **Realtime SSE** (`/api/v1/realtime/sse`) — antrian baru langsung muncul tanpa refresh.
- **Notifikasi Suara (*ding-dong!*)** berbasis Web Audio API (tanpa file audio eksternal) + tombol toggle & **Tes Suara** + toast notifikasi visual.
- **Mode Online / Tunnel (Opsional)** — aktifkan **Cloudflare Quick Tunnel** (gratis tanpa akun), **Named Tunnel** (domain sendiri), atau **Custom URL** (ngrok/Tailscale) lengkap dengan **QR Code SVG offline**, bebas upload tanpa kode akses, rate limiting, dan PIN Dashboard Jarak Jauh opsional.
- **Isolasi Total Dashboard Kasir** — Dashboard Kasir (`/dashboard`), daftar antrian, Setup MikroTik, dan pengaturan tunnel **terkunci ketat hanya di PC kasir (`127.0.0.1`)**. Pelanggan dari Wi-Fi maupun tunnel hanya bisa membuka halaman upload (`/`), kecuali pemilik toko sengaja mengaktifkan PIN jarak jauh.
- Filter status (`Semua`, `Menunggu`, `Diproses`, `Selesai`) & pencarian cepat (`<search>`).
- Aksi per file: **Preview** (lightbox gambar/PDF + tombol cetak), **Download**, dan **Explorer** (Finder / Windows Explorer / `xdg-open`).
- Aksi per antrian: **Buka Folder**, **Proses**, **Tandai Selesai**, **Buka Lagi**, **Hapus**.
- **Auto-Cleanup Privasi**: Tombol **Bersihkan File Selesai**, **Hapus File Lama**, serta background job otomatis tiap 30 menit (default >24 jam).
- **Auto-Setup MikroTik Langsung dari Aplikasi** — scan router MikroTik di LAN, konek via RouterOS API, dan pilih **Opsi 2 (Rekomendasi): Virtual Wi-Fi Print AP (`wlan-exadrop`)** terpisah tanpa internet (tidak mengganggu Wi-Fi voucher/QRIS + rollback 1-klik) atau **Opsi 1** (suntik tombol ke `hotspot/login.html` via FTP dengan backup otomatis).
- **Cetak Poster QR Meja Kasir (`/poster-qr`)** — layout siap cetak A5/A6 untuk QR Wi-Fi Lokal maupun QR Paket Data (Online Tunnel).

---

## Integrasi MikroTik (Ringkas)

```routeros
/ip hotspot walled-garden ip add action=accept disabled=no dst-address=192.168.88.10 comment="ExaDrop Print Server"
/ip dns static add name=print.lokal address=192.168.88.10 comment="ExaDrop Portal Alias"
```
Lalu upload [`mikrotik/login.html`](mikrotik/login.html) ke `hotspot/login.html` di Winbox.

Panduan lengkap langkah demi langkah tersedia di **[docs/MIKROTIK_SETUP.md](docs/MIKROTIK_SETUP.md)**.

---

## Pengembangan & Pengujian

```bash
make check          # Format, clippy (-D warnings), dan semua unit/integration test workspace
make run            # Jalankan server CLI standalone di http://0.0.0.0:8080
make desktop-dev    # Jalankan desktop app Tauri secara dev mode
make desktop-build  # Build installer desktop (.dmg / .msi / .exe)
```

## Dokumentasi Lengkap

- **[Arsitektur & Flow Lengkap (Wajib Baca)](docs/ARCHITECTURE_FLOW.md)** — Diagram lengkap alur upload, lokasi file/database, isolasi 3 lapis, Multi-PC Auto-Discovery, dan Pindah Server 1 Klik (`print.lokal`).
- **[Panduan Integrasi MikroTik](docs/MIKROTIK_SETUP.md)** — DHCP Static Lease, Firewall port `8080`, Walled Garden IP, Static DNS, `hotspot/login.html`.
- **[Panduan Mode Online / Tunnel](docs/ONLINE_TUNNEL.md)** — Cloudflare Quick Tunnel, Named Tunnel domain sendiri, ngrok/Tailscale Funnel, QR Code offline, dan isolasi keamanan.
- **[Panduan Pengembangan](docs/DEVELOPMENT.md)** — Arsitektur workspace, migrasi SQLite reversible, unit/integration tests, dan alur rilis CI/CD.

## Lisensi

[MIT](LICENSE)
