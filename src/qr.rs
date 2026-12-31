use qrcode::{Color, QrCode};

/// Margin putih di sekeliling QR (standar: 4 modul) supaya bisa di-scan.
const QUIET: usize = 4;

/// (lebar sisi, modul gelap per baris) tanpa margin.
pub fn modules(data: &str) -> Option<(usize, Vec<bool>)> {
    let code = QrCode::new(data).ok()?;
    Some((code.width(), code.to_colors().into_iter().map(|c| c == Color::Dark).collect()))
}

/// Render QR jadi teks setengah-blok: satu karakter = 1×2 modul. Modul terang digambar
/// sebagai blok, jadi harus ditampilkan putih di atas hitam (lihat `is_qr_line`).
pub fn render(data: &str) -> Option<String> {
    let (n, dark) = modules(data)?;
    let light = |x: usize, y: usize| {
        let inside = (QUIET..QUIET + n).contains(&x) && (QUIET..QUIET + n).contains(&y);
        !inside || !dark[(y - QUIET) * n + (x - QUIET)]
    };
    let size = n + QUIET * 2;
    let lines: Vec<String> = (0..size)
        .step_by(2)
        .map(|y| {
            (0..size)
                .map(|x| match (light(x, y), light(x, y + 1)) {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    (false, false) => ' ',
                })
                .collect()
        })
        .collect();
    Some(lines.join("\n"))
}

/// Baris hasil `render`: perlu warna putih-di-atas-hitam apa pun tema terminalnya.
pub fn is_qr_line(line: &str) -> bool {
    line.starts_with('█') && line.chars().all(|c| matches!(c, '█' | '▀' | '▄' | ' '))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_square_with_quiet_zone() {
        let q = render("@ABCDEF").unwrap();
        let lines: Vec<&str> = q.lines().collect();
        // Versi 1 (21 modul) + margin 8 = 29 kolom, 15 baris.
        assert_eq!(lines.len(), 15);
        assert!(lines.iter().all(|l| l.chars().count() == 29 && is_qr_line(l)), "{q}");
        assert!(lines[0].chars().all(|c| c == '█'));
        assert!(!is_qr_line("") && !is_qr_line("No. RM : 1"));
    }
}
