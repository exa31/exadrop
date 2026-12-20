# Panduan Mode Online / Tunnel — ExaDrop

Secara bawaan, **ExaDrop** bekerja **100% offline-first** di jaringan Wi-Fi MikroTik lokal. Namun, jika sewaktu-waktu Anda ingin pelanggan bisa mengirim file dari luar toko (menggunakan paket data, dari rumah, atau lewat link WhatsApp), Anda bisa mengaktifkan **Mode Online / Tunnel** langsung dari Dashboard Kasir.

---

## Cara Kerja Keamanan (Default Aman)

Saat ExaDrop diakses oleh klien **non-loopback** (baik dari Wi-Fi/LAN lokal maupun internet melalui tunnel):

- **Diizinkan untuk pelanggan:** Halaman upload pelanggan (`/`), aset statis (`/assets/*`), config publik (`/api/v1/print-queue/config`), dan endpoint upload (`POST /api/v1/print-queue/uploads`).
- **Diblokir otomatis (`403 LOCAL_ACCESS_ONLY`):** Dashboard Kasir (`/dashboard`, `/kasir`, `/admin`), Poster QR (`/poster-qr`), daftar antrian (`/jobs`), preview/download file (`/files`), pembersihan (`/cleanup`), pengaturan tunnel (`/tunnel`), Setup MikroTik (`/mikrotik`), dan stream realtime (`/realtime/sse`).
- **Selalu terkunci di PC Kasir (`127.0.0.1`):** Setup MikroTik (`/api/v1/mikrotik/*`) dan aksi sistem operasi (**Buka Folder** & **Tampilkan di Explorer/Finder**) tidak pernah dapat dipicu dari Wi-Fi/LAN maupun internet, meskipun PIN jarak jauh aktif.
- **Bebas Upload tanpa Kode:** Pelanggan cukup membuka link/QR lalu langsung kirim file tanpa perlu memasukkan kode akses.
- **Anti-Spam:** Rate limiter otomatis (`20 upload / 10 menit` per IP) tetap aktif untuk mencegah spam.
- **PIN Dashboard Jarak Jauh (Opsional):** Jika pemilik toko ingin memantau dashboard dari luar, isi **PIN Dashboard Jarak Jauh** di modal Mode Online / Tunnel.

---

## Pilihan Mode Tunnel

Buka aplikasi **ExaDrop** -> klik tombol **Mode Online: Mati** di header kanan atas.

### 1. Cloudflare Quick Tunnel (Paling Mudah — Gratis & Tanpa Akun)
1. Pilih mode **Cloudflare Quick Tunnel (Gratis, tanpa akun)**.
2. Jika status `cloudflared belum terpasang`, klik **Download cloudflared** (binary resmi Cloudflare otomatis diunduh ke folder data aplikasi).
3. Klik **Simpan Pengaturan** -> klik **Aktifkan Online**.
4. Dalam beberapa detik, URL `https://<acak>.trycloudflare.com` dan **QR Online** akan muncul otomatis!

> **Catatan:** URL Quick Tunnel berubah setiap kali tunnel di-restart. Cocok untuk pemakaian cepat/sementara.

### 2. Cloudflare Named Tunnel (Domain Sendiri — URL Permanen)
1. Buat Tunnel di **Cloudflare Zero Trust Dashboard -> Networks -> Tunnels**.
2. Arahkan Public Hostname (misal `print.tokoku.com`) ke layanan **`http://127.0.0.1:8080`**.
3. Salin **Tunnel Token** (`eyJ...`).
4. Di ExaDrop, pilih mode **Cloudflare Named Tunnel**, paste token, isi URL `https://print.tokoku.com`, centang **Aktifkan otomatis saat ExaDrop dibuka**, lalu klik **Simpan Pengaturan** -> **Aktifkan Online**.

### 3. Custom / External Tunnel (ngrok, Tailscale Funnel, atau VPS)
Jika Anda sudah menjalankan ngrok/Tailscale Funnel/reverse proxy sendiri menuju port `8080`:
1. Pilih mode **Custom / External URL**.
2. Masukkan URL publik (misal `https://toko.ngrok-free.app`).
3. Klik **Simpan Pengaturan** -> **Aktifkan Online**.
4. QR Code Online & proteksi keamanan otomatis aktif.

---

## QR Code Offline

Di sebelah kanan modal **Mode Online / Tunnel**, ExaDrop membuat **QR Code SVG secara 100% offline** (tanpa API eksternal):
- **QR LAN:** Untuk dicetak/ditempel di meja kasir agar pelanggan Wi-Fi toko tinggal scan.
- **QR Online:** Untuk dibagikan ke WhatsApp / media sosial agar pelanggan bisa kirim file dari mana saja saat tunnel aktif.
