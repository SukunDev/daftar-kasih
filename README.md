# Daftar Kasih

Aplikasi terminal gratis untuk pendaftaran online pasien lama RSU Sebening Kasih.

Bukan aplikasi resmi RS dan tidak berafiliasi dengan RS.
Kirim sungguhan belum pernah diuji ke server RS; aplikasi bawaan dalam mode Uji coba.

![Form pendaftaran](docs/form.png)

## Unduh

Ambil versi terbaru di [halaman rilis](https://github.com/SukunDev/daftar-kasih/releases/latest).

**Windows 64-bit**
1. Unduh `daftar-kasih-windows-x64.zip`, lalu klik kanan dan pilih **Extract All**.
2. Buka folder hasil ekstrak, lalu klik dua kali `daftar-kasih.exe`.
3. Jika SmartScreen muncul, pilih **More info** lalu **Run anyway**.

**Linux 64-bit**
1. Unduh `daftar-kasih-linux-x64.tar.gz`.
2. Jalankan `tar xzf daftar-kasih-linux-x64.tar.gz`.
3. Jalankan `cd daftar-kasih`, lalu `./daftar-kasih`.

Jalankan selalu dari folder yang sama; profil dan riwayat tersimpan di sana.

## Cara pakai

1. Siapkan nomor BPJS 13 digit, NIK 16 digit, atau No. RM; tanggal lahir; poli; dan dokter. Pasien BPJS perlu rujukan aktif. Aplikasi hanya untuk pasien lama.
2. Pertama kali dibuka, isi profil: nama, poli, dokter, penjamin, nomor pasien, dan tanggal lahir (angka saja, misalnya `01011970`). Telepon boleh kosong.
3. Pilih profil, lalu tanggal dan jam praktik jika perlu.
4. Untuk pendaftaran sungguhan, ubah mode dari **Uji coba** ke **Kirim ke RS**. Periksa data yang tampil sebelum melanjutkan.
5. Setelah berhasil, catat kode booking. Di RS, masukkan kode 6 huruf di Anjungan Cetak Mandiri untuk mencetak tiket.

![Hasil pendaftaran](docs/hasil.png)

## Kalau bermasalah

- “Dokter tidak praktik”: pilih tanggal yang memiliki jam praktik.
- Data pasien tidak bisa diambil: server BPJS atau RS mungkin bermasalah.
- Gagal saat mengirim: jangan langsung kirim ulang; cek `logs/simpan` dan tanyakan ke RS.
- Lupa kode booking: cek PDF di `logs/simpan` atau `logs/riwayat.log`.

Privasi: data disimpan di komputer sendiri dan dikirim ke situs pendaftaran RS; jangan bagikan folder aplikasi karena berisi data pasien.

Detail teknis: [docs/PENGEMBANGAN.md](docs/PENGEMBANGAN.md).