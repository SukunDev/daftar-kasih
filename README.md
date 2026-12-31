# Daftar Kasih

Daftar Kasih adalah aplikasi terminal gratis untuk pendaftaran online **pasien lama RSU Sebening Kasih**.

Aplikasi ini bukan aplikasi resmi rumah sakit dan tidak berafiliasi dengan RSU Sebening Kasih. Aplikasi menggunakan layanan web pendaftaran yang sama: [pendaftaran.rsusebeningkasih.com](https://pendaftaran.rsusebeningkasih.com).

> **Catatan:** Pengiriman pendaftaran sungguhan dari aplikasi ini belum pernah diuji ke server rumah sakit. Aplikasi selalu mulai dalam mode **Uji coba**, jadi tidak ada yang dikirim sampai Anda mengubah mode.

Contoh tampilannya:

```text
 Daftar Kasih   RSU Sebening Kasih · ibu   UJI COBA

▶ Tanggal        ‹ 04-01-2027 ›  Senin
  Jam praktik    ‹ 18:30 - 21:00 ›
  Mode           ‹ Uji coba ›  tidak ada yang dikirim ke RS

Jadwal dr. Contoh, Sp.PD
    Jum 01    Sab 02    Min 03    Sen 04    Sel 05    Rab 06    Kam 07
      -         -         -       18:30     18:30    06:00+1      -
```

## Siapkan sebelum mulai

Anda perlu menyiapkan:

- Nomor BPJS 13 digit, NIK 16 digit, atau nomor rekam medis.
- Tanggal lahir.
- Nama poli dan dokter.
- Rujukan yang masih aktif jika pasien menggunakan BPJS.

Aplikasi ini hanya untuk pasien lama. Pasien baru belum bisa menggunakannya.

## Unduh dan jalankan

Aplikasi tersedia untuk Windows 64-bit dan Linux 64-bit. Unduh versi terbaru dari [halaman rilis Daftar Kasih](https://github.com/SukunDev/daftar-kasih/releases/latest).

### Windows

1. Unduh `daftar-kasih-windows-x64.zip`.
2. Klik kanan file ZIP, lalu pilih **Extract All**.
3. Buka folder hasil ekstrak.
4. Klik dua kali `daftar-kasih.exe`.
5. Jika Windows menampilkan peringatan SmartScreen, pilih **More info**, lalu **Run anyway**.

### Linux

1. Unduh `daftar-kasih-linux-x64.tar.gz`.
2. Buka terminal di folder tempat file unduhan berada.
3. Jalankan perintah berikut satu per satu:

   ```text
   tar xzf daftar-kasih-linux-x64.tar.gz
   cd daftar-kasih
   ./daftar-kasih
   ```

Selalu jalankan aplikasi dari folder yang sama. Profil dan riwayat pendaftaran disimpan di folder tersebut.

## Isi profil pertama

Saat pertama dibuka, aplikasi menampilkan formulir profil.

1. Isi nama profil. Contohnya, `ibu`.
2. Pilih poli, dokter, dan penjamin: BPJS Kesehatan atau Umum / Cash.
3. Isi nomor pasien dan tanggal lahir. Tanggal lahir ditulis dengan angka saja, misalnya `01011970`.
4. Isi nomor telepon jika ada. Kolom ini boleh dikosongkan.
5. Tekan **Enter** untuk menyimpan.

Gunakan panah kiri dan kanan atau huruf awal untuk memilih poli, dokter, dan penjamin. Anda bisa membuat beberapa profil, misalnya satu untuk setiap anggota keluarga.

## Langkah pendaftaran

1. Pilih profil. Aplikasi akan memilih tanggal praktik terdekat dan menampilkan jadwal dokter selama sepekan. Pilih tanggal dan jam jika perlu.
2. Pindah ke pilihan **Mode**, lalu ubah **Uji coba** menjadi **Kirim ke RS**. Label merah **KIRIM ASLI** akan muncul.
3. Tekan **Enter**. Aplikasi memeriksa jadwal dan data pasien. Baca layar **Periksa Data**.
4. Tekan **Enter**, lalu ketik `y` untuk mengirim. Aplikasi ini tidak bisa membatalkan pendaftaran yang sudah dikirim.
5. Jika berhasil, aplikasi menampilkan kode booking, nomor antrean, QR, dan kartu PDF. Tekan `o` untuk membuka PDF.

Saat tiba di rumah sakit, buka **Anjungan Cetak Mandiri**, masukkan kode booking 6 huruf, lalu cetak tiket.

## Tombol yang digunakan

- Panah atas dan bawah: pindah pilihan.
- Panah kiri dan kanan: mengubah pilihan.
- `Enter`: lanjut.
- `Esc`: kembali.
- `n`: buat profil baru.
- `e`: edit profil.
- `r`: muat ulang jadwal atau coba lagi.
- `o`: buka PDF.
- `q`: keluar.

## Jika mengalami masalah

- **“Dokter tidak praktik”**: jadwal tidak tersedia atau kuota habis. Pilih tanggal yang memiliki jam praktik.
- **Data pasien belum bisa diambil**: server BPJS atau rumah sakit mungkin sedang bermasalah. Tekan `r` untuk mencoba lagi.
- **Pasien BPJS tidak memiliki nomor rujukan aktif**: urus rujukan terlebih dahulu.
- **“Sudah terdaftar”**: pasien sudah memiliki pendaftaran pada tanggal tersebut.
- **Pengiriman gagal atau kode booking tidak terbaca**: jangan langsung mengirim ulang karena pendaftaran mungkin sudah masuk. Buka `logs/simpan` dan tanyakan ke rumah sakit.
- **Lupa kode booking**: cari PDF di `logs/simpan` atau lihat `logs/riwayat.log`.

## Privasi

Data disimpan di komputer Anda dan dikirim ke situs pendaftaran rumah sakit. Folder aplikasi berisi NIK dan nomor BPJS. Jangan bagikan folder tersebut.

## Untuk pengembang

Detail teknis tersedia di [docs/PENGEMBANGAN.md](docs/PENGEMBANGAN.md).
