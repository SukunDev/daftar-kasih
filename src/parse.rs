use std::sync::LazyLock;

use chrono::NaiveDate;
use regex::Regex;
use serde_json::Value;

pub const DATE_FMT: &str = "%d-%m-%Y";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opt {
    pub value: String,
    pub label: String,
}

static OPTION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<option\b[^>]*?\bvalue\s*=\s*['"]([^'"]*)['"][^>]*>(.*?)</option>"#).unwrap()
});
static TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<[^>]*>").unwrap());
static ANCHOR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<a\b.*?</a>").unwrap());
static BR_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>|</p>|</div>|</h\d>|</li>").unwrap());

/// Ambil semua `<option>` yang value-nya tidak kosong.
pub fn parse_options(html: &str) -> Vec<Opt> {
    OPTION_RE
        .captures_iter(html)
        .filter_map(|c| {
            let value = c[1].trim().to_string();
            (!value.is_empty()).then(|| Opt { value, label: strip_html(&c[2]) })
        })
        .collect()
}

/// Window tanggal pendaftaran dari konfigurasi datepicker `#tglreg` di halaman utama.
pub fn parse_window(home: &str) -> Option<(NaiveDate, NaiveDate)> {
    let get = |key: &str| {
        let re = Regex::new(&format!(r#"{key}\s*:\s*["'](\d{{2}}-\d{{2}}-\d{{4}})["']"#)).ok()?;
        NaiveDate::parse_from_str(&re.captures(home)?[1], DATE_FMT).ok()
    };
    Some((get("startDate")?, get("endDate")?))
}

/// "dr. X, Sp.PD (18:00:00 - 20:00:00)" -> "dr. X, Sp.PD" (jam praktik dibuang).
pub fn dokter_name(label: &str) -> String {
    match label.rfind(" (") {
        Some(i) if label.ends_with(')') => label[..i].trim().to_string(),
        _ => label.trim().to_string(),
    }
}

static JAM_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\((\d{1,2})[:.](\d{2})(?::\d{2})?\s*-\s*(\d{1,2})[:.](\d{2})").unwrap());

/// Jam praktik dari label dokter: "(16:50:00 - 19:50:00)" -> ("16:50", "19:50").
pub fn dokter_jam(label: &str) -> Option<(String, String)> {
    let c = JAM_RE.captures(label)?;
    let hm = |h: &str, m: &str| format!("{:02}:{m}", h.parse::<u8>().unwrap_or(0));
    Some((hm(&c[1], &c[2]), hm(&c[3], &c[4])))
}

/// Normalisasi input jam ("7:30", "07.30", "07:30:00") jadi "07:30"; `None` bila tidak valid.
pub fn normalize_jam(s: &str) -> Option<String> {
    let s = s.trim().replace('.', ":");
    let mut it = s.split(':');
    let h: u8 = it.next()?.parse().ok()?;
    let m: u8 = it.next()?.parse().ok()?;
    (h < 24 && m < 60).then(|| format!("{h:02}:{m:02}"))
}

/// Input tanggal yang terformat otomatis jadi `dd-mm-yyyy` saat diketik.
/// Hanya angka yang dipakai; tanda `-` disisipkan sendiri.
pub fn date_input_push(s: &mut String, c: char) {
    if !c.is_ascii_digit() {
        return;
    }
    let mut digits: String = s.chars().filter(char::is_ascii_digit).collect();
    if digits.len() >= 8 {
        return;
    }
    digits.push(c);
    *s = format_date_digits(&digits);
}

/// Hapus satu angka terakhir (tanda `-` ikut hilang bila perlu).
pub fn date_input_pop(s: &mut String) {
    let mut digits: String = s.chars().filter(char::is_ascii_digit).collect();
    digits.pop();
    *s = format_date_digits(&digits);
}

fn format_date_digits(d: &str) -> String {
    let mut out = String::with_capacity(10);
    for (i, c) in d.chars().enumerate() {
        if i == 2 || i == 4 {
            out.push('-');
        }
        out.push(c);
    }
    out
}

pub fn parse_date(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s.trim(), DATE_FMT).ok()
}

/// Ubah HTML jadi teks biasa: tag dibuang, `<br>`/blok jadi baris baru, entity umum di-decode.
pub fn strip_html(html: &str) -> String {
    let s = BR_RE.replace_all(html, "\n");
    let s = TAG_RE.replace_all(&s, "");
    let s = s
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    s.lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Hasil `booking/findPasien`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FindPasien {
    Found(Pasien),
    /// code 203: biasanya "sudah mendaftar di poli X pada tanggal tersebut".
    AlreadyRegistered(String),
    NotFound(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pasien {
    pub rujukan: Vec<Opt>,
    pub nokartu: String,
    pub nopasien: String,
    pub namapasien: String,
    pub nik: String,
    pub notelp: String,
    pub alamat: String,
    pub tanggallahir: String,
    pub jeniskelamin: String,
}

/// `Err` berarti respons bukan JSON (mis. halaman error PHP saat API BPJS gagal) → layak di-retry.
pub fn parse_find_pasien(body: &str) -> Result<FindPasien, String> {
    let v: Value = serde_json::from_str(body.trim()).map_err(|_| {
        let text = strip_html(body);
        let msg = text
            .lines()
            .find(|l| l.starts_with("Message:"))
            .unwrap_or_else(|| text.lines().next().unwrap_or("respons kosong"));
        format!("respons server bukan JSON: {}", truncate(msg, 160))
    })?;
    let s = |k: &str| match v.get(k) {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    let code = s("code");
    let message = strip_html(&s("message"));
    if code == "203" {
        // Pesan berisi tombol link WhatsApp; teks tombolnya tidak berguna di terminal.
        let msg = strip_html(&ANCHOR_RE.replace_all(&s("message"), ""));
        return Ok(FindPasien::AlreadyRegistered(msg));
    }
    let status = matches!(v.get("status"), Some(Value::Bool(true)))
        || matches!(v.get("status"), Some(Value::Number(n)) if n.as_i64() == Some(1));
    if code != "200" || !status {
        let msg = if message.is_empty() { format!("code {code}") } else { message };
        return Ok(FindPasien::NotFound(msg));
    }
    Ok(FindPasien::Found(Pasien {
        rujukan: parse_options(&s("norujukan")),
        nokartu: s("nokartu"),
        nopasien: s("nopasien"),
        namapasien: s("namapasien"),
        nik: s("nik"),
        notelp: s("notelp"),
        alamat: s("alamat"),
        tanggallahir: s("tanggallahir"),
        jeniskelamin: s("jeniskelamin"),
    }))
}

pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOKTER: &str = "<option value=''> Pilih Dokter </option><option value='2514'> dr. Akhmad Ulil Albab, Sp.PD, MARS (14:30:00 - 17:00:00) </option><option value='2385'> dr. Theofilus Ardy Pradhana, Sp.PD (18:00:00 - 20:00:00) </option>\n";
    const PENJAMIN: &str = "<option value=''>Pilih Group Penjamin</option><option value='2'> BPJS Kesehatan </option><option value='1'> Umum / Cash </option></select>";

    #[test]
    fn options_skip_placeholder_and_trim() {
        let d = parse_options(DOKTER);
        assert_eq!(d.len(), 2);
        assert_eq!(d[1].value, "2385");
        assert_eq!(d[1].label, "dr. Theofilus Ardy Pradhana, Sp.PD (18:00:00 - 20:00:00)");
        let p = parse_options(PENJAMIN);
        assert_eq!(p, vec![
            Opt { value: "2".into(), label: "BPJS Kesehatan".into() },
            Opt { value: "1".into(), label: "Umum / Cash".into() },
        ]);
        assert!(parse_options("<option value=''> Pilih Dokter </option>").is_empty());
    }

    #[test]
    fn window_from_home() {
        let home = r#"$('#tglreg').datepicker({
            format: "dd-mm-yyyy",
            startDate: "29-11-2026",
            endDate: "05-12-2026",
        });"#;
        let (s, e) = parse_window(home).unwrap();
        assert_eq!(s, NaiveDate::from_ymd_opt(2026, 11, 29).unwrap());
        assert_eq!(e, NaiveDate::from_ymd_opt(2026, 12, 5).unwrap());
    }

    #[test]
    fn find_pasien_already_registered() {
        let body = r#"{"code":203,"message":"Pasien dengan nomor <b>100001<\/b> sudah mendaftar di poli <b>PENYAKIT DALAM<\/b> pada tanggal tersebut. Bila ada pertanyaan bisa hubungi WhatsApp dibawah ini.<br><br> <a href='x'>Pendaftaran Online<\/a>"}"#;
        match parse_find_pasien(body).unwrap() {
            FindPasien::AlreadyRegistered(m) => {
                assert!(m.starts_with("Pasien dengan nomor 100001 sudah mendaftar di poli PENYAKIT DALAM"));
                assert!(!m.contains('<'));
                assert!(!m.contains("Pendaftaran Online"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn find_pasien_found() {
        let body = r#"{"code":"200","status":true,"norujukan":"<option value='0000U0000000P000001'>0000U0000000P000001<\/option>","nokartu":"0001234567890","nopasien":"100001","namapasien":"PASIEN CONTOH","nik":"3300000101700001","notelp":"081200000000","alamat":"JL CONTOH 1\/2","tanggallahir":"01-01-1970","jeniskelamin":"P"}"#;
        let FindPasien::Found(p) = parse_find_pasien(body).unwrap() else { panic!() };
        assert_eq!(p.rujukan[0].value, "0000U0000000P000001");
        assert_eq!(p.nopasien, "100001");
        assert_eq!(p.alamat, "JL CONTOH 1/2");
        assert_eq!(p.jeniskelamin, "P");
    }

    #[test]
    fn find_pasien_not_found() {
        let body = r#"{"code":404,"status":false,"message":"Data pasien tidak ditemukan"}"#;
        assert_eq!(
            parse_find_pasien(body).unwrap(),
            FindPasien::NotFound("Data pasien tidak ditemukan".into())
        );
    }

    #[test]
    fn find_pasien_php_error_is_retryable() {
        let body = "\n<div style=\"border:1px solid #990000\">\n<h4>An uncaught Exception was encountered</h4>\n<p>Type: Exception</p>\n<p>Message: Unable to parse response as JSON</p>\n</div>";
        let err = parse_find_pasien(body).unwrap_err();
        assert!(err.contains("Message: Unable to parse response as JSON"), "{err}");
    }

    #[test]
    fn dokter_name_strips_schedule() {
        assert_eq!(
            dokter_name("dr. Theofilus Ardy Pradhana, Sp.PD (18:00:00 - 20:00:00)"),
            "dr. Theofilus Ardy Pradhana, Sp.PD"
        );
        assert_eq!(dokter_name("dr. A"), "dr. A");
    }

    #[test]
    fn jam_parsing() {
        assert_eq!(
            dokter_jam("dr. Eko Sugihanto, Sp. PD (05:30:00 - 07:00:00)"),
            Some(("05:30".into(), "07:00".into()))
        );
        assert_eq!(dokter_jam("dr. A"), None);
        assert_eq!(normalize_jam("7.30").as_deref(), Some("07:30"));
        assert_eq!(normalize_jam("16:50:00").as_deref(), Some("16:50"));
        assert_eq!(normalize_jam("25:00"), None);
        assert_eq!(normalize_jam("abc"), None);
    }

    #[test]
    fn date_input_autoformat() {
        let mut s = String::new();
        for c in "01011970".chars() {
            date_input_push(&mut s, c);
        }
        assert_eq!(s, "01-01-1970");
        date_input_push(&mut s, '5'); // sudah penuh
        assert_eq!(s, "01-01-1970");
        let mut t = String::new();
        for c in "2-6x0".chars() {
            date_input_push(&mut t, c); // selain angka diabaikan
        }
        assert_eq!(t, "26-0");
        date_input_pop(&mut t);
        assert_eq!(t, "26");
        date_input_pop(&mut t);
        assert_eq!(t, "2");
        // Nilai lama yang sudah terformat tetap bisa dilanjutkan/dihapus.
        let mut u = "30-11-2026".to_string();
        date_input_pop(&mut u);
        assert_eq!(u, "30-11-202");
        date_input_pop(&mut u);
        date_input_pop(&mut u);
        date_input_pop(&mut u);
        assert_eq!(u, "30-11");
    }

    #[test]
    fn strip_html_entities_and_breaks() {
        assert_eq!(strip_html("<b>A&amp;B</b><br>  baris   dua "), "A&B\nbaris dua");
    }
}
