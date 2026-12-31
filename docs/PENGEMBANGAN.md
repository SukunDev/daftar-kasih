# Catatan pengembangan

Daftar Kasih: TUI (Rust, ratatui) untuk pendaftaran online pasien lama di
pendaftaran.rsusebeningkasih.com.

## Pakai

```
cp config.example.toml config.toml   # opsional, profil bisa dibuat dari TUI
cargo run --release                   # -c <path> untuk config lain
```

Alur: buka sesi → validasi tanggal → cek poli → cari dokter + jam → cek penjamin →
`findPasien` (retry) → layar periksa data → Enter → popup tanggal & jam (`y` lanjut, `n` ubah) → simpan.

## Status

- Mode simpan aktif (`SIMPAN_ENABLED = true` di `src/flow.rs`), tapi aplikasi selalu mulai
  dalam mode uji coba (`dry_run`). Untuk mendaftar sungguhan ubah **Mode** ke "Kirim ke RS".
- Pengiriman ke server RS asli belum pernah dicoba dari aplikasi ini.
- `findPasien` untuk BPJS sering HTTP 500 (API BPJS di sisi RS gagal); di-retry
  sesuai `[retry]` di config.

## Hasil simpan

Response `booking/simpan` berupa HTML kartu booking (contoh tersamar:
`tests/fixtures/simpan_sukses.html`). `parse_booking` mengambil kode booking, nomor
antrian, isi QR (`@<KODE>`), dan detail kartu; tanpa kode booking hasilnya dianggap gagal.
QR digambar lokal di layar Hasil (`src/qr.rs`). Server tidak memberi PDF, jadi kartu booking
PDF dibuat sendiri (`src/pdf.rs`).

## Riwayat & arsip

Disimpan di `logs/` di sebelah `config.toml` (berisi data pasien: di-gitignore, izin file 0600):

- `riwayat.log`: jalannya tiap proses; `grep SIMPAN logs/riwayat.log` untuk melihat semua
  kode booking dan nomor antrian.
- `simpan/<waktu>_request.txt`: data yang dikirim, ditulis sebelum request.
- `simpan/<waktu>_response.html`: respons mentah server, ditulis sebelum diparsing. Bila
  parsing gagal, kode booking dicari di sini.
- `uji-coba/CONTOH.pdf`: kartu contoh dari uji coba terakhir.
- `simpan/<waktu>_cek.txt`: hasil cek ke RS bila hasil kirim tidak jelas.
- `simpan/<waktu>_<KODE>.pdf`: Kartu Tanda Booking siap cetak.

Bila log tidak bisa ditulis, pendaftaran tidak dikirim.

## Struktur

| File | Isi |
|---|---|
| `src/api.rs` | HTTP client (cookie sesi, header browser), satu method per endpoint |
| `src/flow.rs` | langkah pendaftaran, event ke UI, `submit` + saklar `SIMPAN_ENABLED` |
| `src/parse.rs` | parser `<option>`, window tanggal, `findPasien`, jam dokter, input tanggal |
| `src/qr.rs` | render QR booking jadi teks terminal |
| `src/journal.rs` | riwayat.log dan arsip pengiriman |
| `src/pdf.rs` | Kartu Tanda Booking PDF |
| `src/config.rs` | load config, simpan profil (toml_edit, komentar tetap) |
| `src/tui/` | state (`app.rs`), editor profil (`editor.rs`), render (`ui.rs`) |

## Penanganan error

| Keadaan | Penanganan |
|---|---|
| Kode booking tidak terbaca, HTTP 500, koneksi putus | respons mentah diarsipkan, lalu status dicek ke RS lewat `findPasien` (`pastikan`): sudah masuk / belum masuk / tidak diketahui |
| Aplikasi mati saat mengirim | dicek ke RS saat dibuka lagi (`cek_gantung`) |
| Data yang sama pernah dikirim | peringatan di popup (`Journal::pernah_kirim`) |
| Data diperiksa lebih dari 10 menit lalu | harus diperiksa ulang sebelum dikirim |
| Ctrl+C saat mengirim | perlu dua kali |
| Task latar panic | `App::proses_terputus`, layar tidak menggantung |
| Halaman error dengan HTTP 200 | `parse_options_checked`, bukan "tidak ada jadwal" |
| Sesi kedaluwarsa / hari berganti | sesi dan window diperbarui di awal tiap proses |
| Tanggal lahir pasien beda dengan profil | ditolak (`cek_pasien`) |
| Rujukan lebih dari satu | dipilih dengan ←→ di layar periksa data |
| Mati saat menulis config | tulis ke file sementara lalu rename |

## Rilis

`git tag v0.1.0 && git push origin v0.1.0`: GitHub Actions menguji, membangun Linux dan
Windows, lalu membuat Release berisi kedua arsip.

Saat menguji, jangan memakai mode "Kirim ke RS": itu membuat pendaftaran sungguhan.
