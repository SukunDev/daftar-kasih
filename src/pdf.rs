use anyhow::{Result, anyhow};
use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref, Str};

use crate::parse::Booking;
use crate::qr;

const W: f32 = 595.0; // A4, satuan pt
const H: f32 = 842.0;
const KIRI: f32 = 40.0;
const KANAN: f32 = W - 40.0;
const ATAS: f32 = H - 40.0;
const QR_SIZE: f32 = 150.0;
const LABEL_X: f32 = KIRI + QR_SIZE + 30.0;
const NILAI_X: f32 = LABEL_X + 105.0;

const ALUR: [&str; 4] = [
    "Kunjungi Anjungan Cetak Mandiri di RSU Sebening Kasih.",
    "Masukkan Kode Booking berupa 6 digit huruf yang didapat saat melakukan booking.",
    "Setelah data muncul, klik tombol cetak, maka akan tercetak Tiket dan Label.",
    "Untuk bantuan, silakan hubungi bagian informasi.",
];

/// Kartu Tanda Booking satu halaman A4, isinya mengikuti kartu di web RS.
/// `contoh` memberi tanda besar supaya kartu uji coba tidak dikira bukti asli.
pub fn kartu(b: &Booking, contoh: bool) -> Result<Vec<u8>> {
    let (n, gelap) = qr::modules(&b.qr).ok_or_else(|| anyhow!("QR gagal dibuat"))?;
    let mut c = Content::new();

    teks(&mut c, "F2", 11.0, KIRI + 15.0, ATAS - 24.0, "RSU SEBENING KASIH");
    teks(&mut c, "F2", 22.0, KIRI + 15.0, ATAS - 50.0, "Kartu Tanda Booking");
    let garis_atas = ATAS - 66.0;

    // Data booking di kanan QR. Baris utama tetap ada walau tabel respons tidak terbaca.
    let mut rows = b.rows.clone();
    for (i, (k, v)) in [("No. Antrian", &b.antrian), ("No. Booking", &b.kode)].into_iter().enumerate() {
        if !rows.iter().any(|(l, _)| l == k) {
            rows.insert(i.min(rows.len()), (k.into(), v.clone()));
        }
    }
    let mut y = garis_atas - 28.0;
    for (k, v) in &rows {
        let utama = k == "No. Antrian" || k == "No. Booking";
        let (font, size) = if utama { ("F2", 16.0) } else { ("F1", 11.0) };
        teks(&mut c, "F1", 11.0, LABEL_X, y, k);
        teks(&mut c, "F1", 11.0, NILAI_X - 8.0, y, ":");
        for baris in bungkus(v, size, KANAN - 12.0 - NILAI_X) {
            teks(&mut c, font, size, NILAI_X, y, &baris);
            y -= size + 4.0;
        }
        y -= 5.0;
    }

    // QR: modul gelap sebagai kotak hitam di atas kertas putih.
    let (qx, qy) = (KIRI + 15.0, garis_atas - 15.0);
    let m = QR_SIZE / n as f32;
    for (i, _) in gelap.iter().enumerate().filter(|(_, g)| **g) {
        let (kol, bar) = ((i % n) as f32, (i / n) as f32);
        c.rect(qx + kol * m, qy - (bar + 1.0) * m, m, m);
    }
    c.fill_nonzero();

    let garis_alur = y.min(qy - QR_SIZE - 10.0);
    y = garis_alur - 20.0;
    teks(&mut c, "F2", 10.0, KIRI + 15.0, y, "Alur di bawah ini khusus untuk pendaftar online melalui Web");
    for (i, a) in ALUR.iter().enumerate() {
        y -= 16.0;
        teks(&mut c, "F1", 10.0, KIRI + 15.0, y, &format!("{}. {a}", i + 1));
    }
    let bawah = y - 16.0;

    c.set_stroke_rgb(0.01, 0.70, 0.37);
    c.rect(KIRI, bawah, KANAN - KIRI, ATAS - bawah);
    for g in [garis_atas, garis_alur] {
        c.move_to(KIRI, g).line_to(KANAN, g);
    }
    c.stroke();
    if contoh {
        c.set_fill_rgb(0.8, 0.0, 0.0);
        teks(&mut c, "F2", 24.0, KIRI, bawah - 36.0, "CONTOH - BUKAN BOOKING ASLI");
    }

    let [katalog, pages, page, isi, f1, f2] = [1, 2, 3, 4, 5, 6].map(Ref::new);
    let mut pdf = Pdf::new();
    pdf.catalog(katalog).pages(pages);
    pdf.pages(pages).kids([page]).count(1);
    let mut p = pdf.page(page);
    p.media_box(Rect::new(0.0, 0.0, W, H)).parent(pages).contents(isi);
    p.resources().fonts().pair(Name(b"F1"), f1).pair(Name(b"F2"), f2);
    p.finish();
    for (id, nama) in [(f1, &b"Helvetica"[..]), (f2, &b"Helvetica-Bold"[..])] {
        pdf.type1_font(id).base_font(Name(nama)).encoding_predefined(Name(b"WinAnsiEncoding"));
    }
    pdf.stream(isi, &c.finish());
    Ok(pdf.finish())
}

fn teks(c: &mut Content, font: &str, size: f32, x: f32, y: f32, s: &str) {
    // Font bawaan PDF hanya mengenal Latin-1; karakter lain jadi '?'.
    let bytes: Vec<u8> = s
        .chars()
        .map(|ch| match ch as u32 {
            n @ (0x20..=0x7e | 0xa0..=0xff) => n as u8,
            _ => b'?',
        })
        .collect();
    c.begin_text();
    c.set_font(Name(font.as_bytes()), size).next_line(x, y).show(Str(&bytes));
    c.end_text();
}

/// Pecah teks per kata supaya muat di `lebar` (perkiraan lebar huruf Helvetica, dilebihkan).
fn bungkus(s: &str, size: f32, lebar: f32) -> Vec<String> {
    let ukur = |s: &str| {
        s.chars()
            .map(|c| match c {
                'm' | 'w' | 'M' | 'W' => 0.95,
                'A'..='Z' => 0.75,
                ' ' | '.' | ',' | '-' | '/' | 'i' | 'l' | 'j' | 't' => 0.33,
                _ => 0.6,
            } * size)
            .sum::<f32>()
    };
    let mut out = vec![String::new()];
    for kata in s.split_whitespace() {
        let last = out.last_mut().unwrap();
        if last.is_empty() {
            last.push_str(kata);
        } else if ukur(last) + ukur(kata) + 0.33 * size <= lebar {
            last.push(' ');
            last.push_str(kata);
        } else {
            out.push(kata.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_long_values() {
        assert_eq!(bungkus("PENYAKIT DALAM", 11.0, 220.0), ["PENYAKIT DALAM"]);
        let v = bungkus("dr. Nama Dokter Yang Sangat Panjang Sekali, Sp.PD, K-GEH, FINASIM", 11.0, 220.0);
        assert!(v.len() > 1);
        assert_eq!(v.join(" "), "dr. Nama Dokter Yang Sangat Panjang Sekali, Sp.PD, K-GEH, FINASIM");
        assert_eq!(bungkus("", 11.0, 220.0), [""]);
    }

    #[test]
    fn kartu_without_rows_still_has_kode() {
        let b = Booking { kode: "ABCDEF".into(), antrian: "14".into(), qr: "@ABCDEF".into(), rows: vec![] };
        let has = |pdf: &[u8], s: &str| pdf.windows(s.len()).any(|w| w == s.as_bytes());
        let pdf = kartu(&b, false).unwrap();
        assert!(pdf.starts_with(b"%PDF-") && has(&pdf, "(ABCDEF)") && has(&pdf, "(14)"));
        assert!(!has(&pdf, "BUKAN BOOKING ASLI"));
        assert!(has(&kartu(&b, true).unwrap(), "BUKAN BOOKING ASLI"));
    }
}
