# Panduan Integrasi MikroTik Hotspot — ExaDrop

ExaDrop berjalan 100% di jaringan lokal (LAN) tanpa internet. Supaya pelanggan yang terhubung ke Wi-Fi MikroTik langsung diarahkan ke halaman upload ExaDrop **tanpa login dan tanpa kuota**, ikuti langkah berikut.

> **Tip:** Di dalam aplikasi desktop **ExaDrop**, klik tombol **Panduan MikroTik** untuk melihat perintah yang sudah terisi otomatis dengan IP lokal PC kasir Anda.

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
