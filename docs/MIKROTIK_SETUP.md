# Panduan Integrasi MikroTik Hotspot — ExaDrop

ExaDrop berjalan 100% di jaringan lokal (LAN) tanpa internet. Supaya pelanggan yang terhubung ke Wi-Fi MikroTik langsung diarahkan ke halaman upload ExaDrop **tanpa login dan tanpa kuota**, ikuti langkah berikut.

> **Ingin memahami seluruh alur sistem, Multi-PC, dan cara Pindah Server 1 Klik?**
> Baca dokumentasi lengkap berdiagram di **[docs/ARCHITECTURE_FLOW.md](ARCHITECTURE_FLOW.md)**.

> **Cara Paling Mudah (Auto-Setup Langsung dari Aplikasi):**
> Mulai **ExaDrop v0.3.0**, Anda **tidak perlu membuka Winbox atau mengetik perintah manual**!
> 1. Buka aplikasi **ExaDrop** -> klik tombol **Setup MikroTik** di header kanan atas.
> 2. Klik **Scan MikroTik di LAN** -> pilih IP router Anda (port API `8728`).
> 3. Masukkan username & password RouterOS (hanya dipakai saat itu, tidak disimpan) -> klik **Hubungkan & Cek Router**.
> 4. Pilih IP PC kasir (bisa klik cepat dari daftar DHCP Lease aktif), centang opsi yang diinginkan:
>    - **Walled Garden IP** (aman — tidak menghapus/mengubah rule QRIS atau layanan lain).
>    - **DNS Static** (misal `print.lokal`).
>    - **DHCP Static Lease** (agar IP PC kasir tidak berubah).
>    - **Opsi 2 (Rekomendasi — Virtual Wi-Fi Print Terpisah `wlan-exadrop`)**: membuat SSID khusus print (misal `PRINT-EXADROP`, subnet terpisah `192.168.201.0/24`, tanpa internet & terisolasi dari perangkat LAN lain) lengkap dengan folder portal terpisah `hotspot-exadrop/` (`login.html` & `rlogin.html`), sehingga **Wi-Fi voucher/trial/QRIS yang sudah ada 100% tidak tersentuh**! Tersedia pula tombol **Hapus Virtual Wi-Fi Print** untuk rollback 1-klik.
>    - **Opsi 1 (Hotspot Eksisting)**: menambahkan tombol **"Upload File Print"** ke `hotspot/login.html` via FTP (dengan backup otomatis `login.html.exadrop.bak` & tombol Restore).
> 5. Klik **Terapkan ke MikroTik Sekarang**.
>
> Gunakan langkah manual di bawah hanya jika port API `8728` / FTP `21` dinonaktifkan di router.

---

## 1. Tetapkan IP Statis pada PC Kasir

Agar alamat server tidak berubah saat PC kasir di-restart:

1. Buka **Winbox** -> **IP** -> **DHCP Server** -> tab **Leases**.
2. Cari nama komputer PC kasir.
3. Klik kanan -> **Make Static** (atau tetapkan IP manual, misalnya `192.168.88.10`).

---

## 2. Izinkan Port Firewall di PC Kasir

Pastikan port TCP **`8080`** diizinkan untuk jaringan lokal (Private/LAN):

- **Windows:** Windows Defender Firewall -> Inbound Rules -> New Rule -> Port -> TCP `8080` -> Allow the connection (Private).
- **macOS:** System Settings -> Network -> Firewall -> izinkan aplikasi **ExaDrop** menerima koneksi masuk.

---

## 3. Tambahkan Walled Garden IP di MikroTik

Buka **New Terminal** di Winbox, lalu jalankan (ganti `192.168.88.10` dengan IP PC kasir Anda):

```routeros
/ip hotspot walled-garden ip add action=accept disabled=no dst-address=192.168.88.10 comment="ExaDrop Print Server"
```

---

## 4. Alias Domain Lokal (Opsional tapi Direkomendasikan)

Agar pelanggan mudah mengetik alamat di Chrome / Safari bila mini-browser Captive Portal membatasi akses file picker:

```routeros
/ip dns static add name=print.lokal address=192.168.88.10 comment="ExaDrop Portal Alias"
```

Untuk menampilkan `http://print.lokal:8080` di banner fallback ExaDrop, atur variabel environment `PUBLIC_HOST_HINT=http://print.lokal:8080`.

---

## 5. Redirect Otomatis dari `hotspot/login.html`

1. Ambil file [`mikrotik/login.html`](../mikrotik/login.html) dari repositori ini.
2. Ganti `192.168.88.10:8080` dengan IP & port PC kasir Anda.
3. Di Winbox, buka menu **Files** lalu upload file tersebut ke `hotspot/login.html` (menimpa file login bawaan Hotspot).

---

## Troubleshooting

| Masalah | Solusi |
| --- | --- |
| Halaman upload tidak terbuka di HP | Pastikan PC kasir & HP berada di segmen LAN/Hotspot yang sama, firewall port `8080` terbuka, dan IP sudah terdaftar di Walled Garden IP. |
| Tombol pilih file tidak merespons di layar login Wi-Fi | Beberapa mini-browser Captive Portal memblokir file picker. Minta pelanggan menekan banner **"Ketuk di sini"** lalu buka alamat lokal di Chrome / Safari. |
| Alamat IP di banner ExaDrop bukan IP Wi-Fi toko | Isi env `PUBLIC_HOST_HINT=http://192.168.88.10:8080` dengan IP interface LAN toko. |
| Suara notifikasi belum berbunyi | Browser/WebView mewajibkan 1 klik pertama di dashboard. Klik tombol **Tes Suara** sekali saat toko mulai buka. |
