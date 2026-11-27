# sebening-kasih-auto-daftar

CLI + TUI (Rust, ratatui) untuk pendaftaran online pasien lama di
pendaftaran.rsusebeningkasih.com.

## Pakai

```
cp config.example.toml config.toml   # opsional, profil bisa dibuat dari TUI
cargo run --release                   # -c <path> untuk config lain
```

Form utama: **Profil**, **Tgl. Pelayanan** (ketik angka / ←→, dibatasi window H-7),
**Jam dokter** (jadwal dokter profil pada tanggal itu), **Mode**.
`n` tambah profil, `e` ubah profil, Enter mulai, `q` keluar.

Alur: buka sesi → validasi tanggal → cek poli → cari dokter + jam → cek penjamin →
`findPasien` (retry) → layar konfirmasi → Enter → popup `y/n` → simpan.

## Status

- Mode simpan **dinonaktifkan**: `SIMPAN_ENABLED = false` di `src/flow.rs`.
  Semua run berhenti sebagai dry-run dan menampilkan payload `booking/simpan`.
- `findPasien` untuk BPJS sering HTTP 500 (API BPJS di sisi RS gagal); di-retry
  sesuai `[retry]` di config.

## Berikutnya: fitur simpan

Response `booking/simpan` berupa HTML (dulu ditaruh di `#response` oleh
`form-wizard.min.js`). Perlu dipetakan isinya: nomor booking/antrian, QR code,
PDF bukti pendaftaran, dan detail lain, lalu ditampilkan/diunduh dari layar Hasil.
Belum pernah ada contoh response sukses yang dilihat.

## Struktur

| File | Isi |
|---|---|
| `src/api.rs` | HTTP client (cookie sesi, header browser), satu method per endpoint |
| `src/flow.rs` | langkah pendaftaran, event ke UI, `submit` + saklar `SIMPAN_ENABLED` |
| `src/parse.rs` | parser `<option>`, window tanggal, `findPasien`, jam dokter, input tanggal |
| `src/config.rs` | load config, simpan profil (toml_edit, komentar tetap) |
| `src/tui/` | state (`app.rs`), editor profil (`editor.rs`), render (`ui.rs`) |
