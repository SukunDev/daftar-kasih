use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use chrono::NaiveDate;
use tokio::sync::mpsc::UnboundedSender;

use crate::api::Api;
use crate::config::{Profile, Retry};
use crate::journal::Journal;
use crate::parse::{self, FindPasien, Opt};
use crate::pdf;
use crate::qr;

/// Saklar utama pengiriman ke `booking/simpan`. Bila `false`, semua run diperlakukan
/// sebagai dry-run dan request simpan tidak pernah dibuat.
pub const SIMPAN_ENABLED: bool = true;

pub const STEPS: [&str; 6] = [
    "Buka halaman & sesi",
    "Validasi tanggal",
    "Cek poli",
    "Cari dokter",
    "Cek penjamin",
    "Cari data pasien",
];
pub const STEP_SESSION: usize = 0;
const STEP_DATE: usize = 1;
const STEP_POLI: usize = 2;
const STEP_DOKTER: usize = 3;
const STEP_PENJAMIN: usize = 4;
const STEP_PASIEN: usize = 5;

#[derive(Debug, Clone)]
pub enum StepStatus {
    Pending,
    /// Keterangan singkat, mis. "percobaan 2/5".
    Running(String),
    Ok(String),
    Fail,
}

#[derive(Debug)]
pub enum Event {
    Step(usize, StepStatus),
    Log(String),
    Session(Option<(NaiveDate, NaiveDate)>),
    /// Daftar poli & penjamin untuk editor profil.
    Options { polis: Vec<Opt>, penjamins: Vec<Opt> },
    /// Jadwal dokter untuk (idbagian, tglreg) — dipakai memilih jam di form utama.
    /// `None` = gagal dimuat.
    Dokters { idbagian: String, tglreg: String, list: Option<Vec<Opt>> },
    SessionFailed(String),
    Ready(Box<Prepared>),
    Failed(String),
    Done { ok: bool, text: String, pdf: Option<PathBuf> },
}

/// Data siap kirim + ringkasan untuk layar konfirmasi.
#[derive(Debug, Clone, Default)]
pub struct Prepared {
    pub summary: Vec<(&'static str, String)>,
    /// Field `booking/simpan`, urutan sama dengan serialize form di browser.
    pub payload: Vec<(String, String)>,
    /// Semua rujukan pasien; yang dipakai ada di `rujukan_idx`.
    pub rujukan: Vec<Opt>,
    pub rujukan_idx: usize,
}

impl Prepared {
    /// Ganti rujukan (berputar) di data kirim dan ringkasan.
    pub fn geser_rujukan(&mut self, delta: i64) {
        let n = self.rujukan.len() as i64;
        if n < 2 {
            return;
        }
        self.rujukan_idx = (self.rujukan_idx as i64 + delta).rem_euclid(n) as usize;
        let value = self.rujukan[self.rujukan_idx].value.clone();
        let label = label_rujukan(&self.rujukan, self.rujukan_idx);
        if let Some(f) = self.payload.iter_mut().find(|(k, _)| k == "norujukan") {
            f.1 = value;
        }
        if let Some(f) = self.summary.iter_mut().find(|(k, _)| *k == "No. Rujukan") {
            f.1 = label;
        }
    }
}

fn label_rujukan(r: &[Opt], i: usize) -> String {
    match r.get(i) {
        None => "-".into(),
        Some(o) if r.len() > 1 => format!("‹ {} ›  {} dari {}, ganti dengan ←→", o.label, i + 1, r.len()),
        Some(o) => o.label.clone(),
    }
}

type Tx = UnboundedSender<Event>;

fn step(tx: &Tx, i: usize, s: StepStatus) {
    let _ = tx.send(Event::Step(i, s));
}

pub async fn open_session(api: Api, tx: Tx) {
    step(&tx, STEP_SESSION, StepStatus::Running(String::new()));
    match api.home().await {
        Ok(home) => {
            let window = parse::parse_window(&home);
            let detail = match window {
                Some((s, e)) => format!("window {} s/d {}", s.format(parse::DATE_FMT), e.format(parse::DATE_FMT)),
                None => "window tanggal tidak terbaca".into(),
            };
            step(&tx, STEP_SESSION, StepStatus::Ok(detail));
            let _ = tx.send(Event::Session(window));
            // Tanpa daftar ini profil tidak bisa dibuat, jadi dicoba beberapa kali.
            for n in 1..=3 {
                let (poli, penjamin) = tokio::join!(api.get_poli(), api.get_penjamin());
                let hasil = poli
                    .and_then(|h| parse::parse_options_checked(&h))
                    .and_then(|a| Ok((a, parse::parse_options_checked(&penjamin?)?)));
                match hasil {
                    Ok((polis, penjamins)) => {
                        let _ = tx.send(Event::Options { polis, penjamins });
                        break;
                    }
                    Err(e) => {
                        let _ = tx.send(Event::Log(format!("gagal memuat daftar poli/penjamin ({n}/3): {e:#}")));
                        tokio::time::sleep(Duration::from_secs(2)).await;
                    }
                }
            }
        }
        Err(e) => {
            step(&tx, STEP_SESSION, StepStatus::Fail);
            let _ = tx.send(Event::SessionFailed(format!("{e:#}")));
        }
    }
}

/// Ambil jadwal dokter satu poli pada satu tanggal.
pub async fn load_dokters(api: Api, idbagian: String, tglreg: String, tx: Tx) {
    let res = api.get_dokter(&idbagian, &tglreg).await.and_then(|h| parse::parse_options_checked(&h));
    let list = match res {
        Ok(v) => Some(v),
        Err(e) => {
            let _ = tx.send(Event::Log(format!("gagal memuat jadwal {tglreg}: {e:#}")));
            None
        }
    };
    let _ = tx.send(Event::Dokters { idbagian, tglreg, list });
}

pub fn validate_date(tglreg: &str, window: Option<(NaiveDate, NaiveDate)>) -> Result<NaiveDate> {
    let d = parse::parse_date(tglreg).ok_or_else(|| anyhow!("format tanggal harus dd-mm-yyyy"))?;
    if let Some((s, e)) = window
        && (d < s || d > e)
    {
        bail!(
            "{} di luar window pendaftaran ({} s/d {})",
            d.format(parse::DATE_FMT),
            s.format(parse::DATE_FMT),
            e.format(parse::DATE_FMT)
        );
    }
    Ok(d)
}

/// Langkah 1–5 di flow.txt sampai sebelum `booking/simpan`.
pub async fn prepare(
    api: Api,
    profile: Profile,
    jam: String,
    retry: Retry,
    tglreg: String,
    window: Option<(NaiveDate, NaiveDate)>,
    tx: Tx,
) {
    let mut current = STEP_SESSION;
    let res = run_prepare(&api, &profile, &jam, &retry, &tglreg, window, &tx, &mut current).await;
    match res {
        Ok(p) => {
            let _ = tx.send(Event::Ready(Box::new(p)));
        }
        Err(e) => {
            step(&tx, current, StepStatus::Fail);
            let _ = tx.send(Event::Failed(format!("{e:#}")));
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_prepare(
    api: &Api,
    p: &Profile,
    jam: &str,
    retry: &Retry,
    tglreg: &str,
    window: Option<(NaiveDate, NaiveDate)>,
    tx: &Tx,
    current: &mut usize,
) -> Result<Prepared> {
    let mut begin = |i: usize| {
        *current = i;
        step(tx, i, StepStatus::Running(String::new()));
    };

    // Sesi dan window diperbarui tiap proses: aplikasi bisa dibiarkan terbuka sampai sesi
    // kedaluwarsa atau hari berganti.
    begin(STEP_SESSION);
    let window = parse::parse_window(&api.home().await?).or(window);
    step(tx, STEP_SESSION, StepStatus::Ok("terhubung".into()));

    begin(STEP_DATE);
    let date = validate_date(tglreg, window)?;
    step(tx, STEP_DATE, StepStatus::Ok(format!("{} ({})", tglreg, hari(date))));

    begin(STEP_POLI);
    let polis = parse::parse_options_checked(&api.get_poli().await?)?;
    let poli = find_value(&polis, &p.idbagian).ok_or_else(|| {
        anyhow!("idbagian '{}' tidak ada. Poli tersedia: {}", p.idbagian, list(&polis))
    })?;
    step(tx, STEP_POLI, StepStatus::Ok(poli.label.clone()));

    begin(STEP_DOKTER);
    let dokters = parse::parse_options_checked(&api.get_dokter(&p.idbagian, tglreg).await?)?;
    let needle = p.dokter.to_lowercase();
    let by_name: Vec<&Opt> = dokters
        .iter()
        .filter(|o| parse::dokter_name(&o.label).to_lowercase().contains(&needle))
        .collect();
    let jam = parse::normalize_jam(jam).ok_or_else(|| anyhow!("jam dokter belum dipilih"))?;
    let matches: Vec<&Opt> = by_name
        .iter()
        .copied()
        .filter(|o| parse::dokter_jam(&o.label).is_some_and(|(s, _)| s == jam))
        .collect();
    let dokter = match matches.as_slice() {
        [] if dokters.is_empty() => bail!(
            "tidak ada dokter {} pada {tglreg} (kuota habis / tidak ada jadwal)",
            poli.label
        ),
        [] if !by_name.is_empty() => bail!(
            "dokter '{}' tidak praktik jam {} pada {tglreg}. Jadwal tersedia: {}",
            p.dokter,
            jam,
            by_name.iter().map(|o| o.label.as_str()).collect::<Vec<_>>().join("; ")
        ),
        [] => bail!(
            "dokter '{}' tidak ada pada {tglreg} (kuota habis / tidak praktik). Tersedia: {}",
            p.dokter,
            list(&dokters)
        ),
        [one] => (*one).clone(),
        many => bail!(
            "'{}' jam {jam} cocok dengan {} jadwal, pilih dokter yang lebih spesifik di profil: {}",
            p.dokter,
            many.len(),
            many.iter().map(|o| o.label.as_str()).collect::<Vec<_>>().join("; ")
        ),
    };
    step(tx, STEP_DOKTER, StepStatus::Ok(format!("{} [idjadwal {}]", dokter.label, dokter.value)));

    begin(STEP_PENJAMIN);
    let penjamins = parse::parse_options_checked(&api.get_option_penjamin(&dokter.value).await?)?;
    let penjamin = find_value(&penjamins, &p.idpenjamin).ok_or_else(|| {
        anyhow!("penjamin '{}' tidak tersedia untuk dokter ini. Tersedia: {}", p.idpenjamin, list(&penjamins))
    })?;
    step(tx, STEP_PENJAMIN, StepStatus::Ok(penjamin.label.clone()));

    begin(STEP_PASIEN);
    let attempts = retry.attempts.clamp(1, 20);
    let mut found = None;
    for n in 1..=attempts {
        let outcome = match api.find_pasien(&p.idpenjamin, &p.key, &p.tanggallahir, tglreg).await {
            Ok(body) => parse::parse_find_pasien(&body),
            Err(e) => Err(format!("{e:#}")),
        };
        match outcome {
            Ok(r) => {
                found = Some(r);
                break;
            }
            Err(e) => {
                let _ = tx.send(Event::Log(format!("findPasien percobaan {n}/{attempts}: {e}")));
                if n < attempts {
                    let ket = format!("server BPJS/RS belum menjawab, percobaan {}/{attempts}", n + 1);
                    step(tx, STEP_PASIEN, StepStatus::Running(ket));
                    tokio::time::sleep(Duration::from_millis(retry.delay_ms)).await;
                }
            }
        }
    }
    let pasien = match found {
        None => bail!(
            "Data pasien belum bisa diambil setelah {attempts} percobaan. Server BPJS/RS sedang bermasalah, coba lagi beberapa saat."
        ),
        Some(FindPasien::AlreadyRegistered(m)) => bail!("Sudah terdaftar: {m}"),
        Some(FindPasien::NotFound(m)) => bail!("Data pasien tidak ditemukan: {m}"),
        Some(FindPasien::Found(x)) => x,
    };
    cek_pasien(&pasien, &p.tanggallahir)?;
    let is_bpjs = p.idpenjamin == "2";
    let rujukan = pasien.rujukan.first();
    if is_bpjs && rujukan.is_none() {
        bail!("pasien BPJS tapi tidak ada No. Rujukan aktif");
    }
    step(tx, STEP_PASIEN, StepStatus::Ok(format!("{} (RM {})", pasien.namapasien, pasien.nopasien)));

    let tanggallahir = if pasien.tanggallahir.is_empty() {
        p.tanggallahir.clone()
    } else {
        pasien.tanggallahir.clone()
    };
    let notelp = p.notelp.clone().unwrap_or(pasien.notelp.clone());

    let mut payload: Vec<(String, String)> = vec![
        ("tglreg".into(), tglreg.into()),
        ("idbagian".into(), p.idbagian.clone()),
        ("idjadwal".into(), dokter.value.clone()),
        ("idpenjamin".into(), p.idpenjamin.clone()),
        ("tanggallahir".into(), tanggallahir),
    ];
    // <select id="norujukan"> tanpa option tidak ikut ter-serialize oleh jQuery.
    if let Some(r) = rujukan {
        payload.push(("norujukan".into(), r.value.clone()));
    }
    payload.extend([
        ("nokartu".into(), pasien.nokartu.clone()),
        ("nopasien".into(), pasien.nopasien.clone()),
        ("namapasien".into(), pasien.namapasien.clone()),
        ("nik".into(), pasien.nik.clone()),
        ("jeniskelamin".into(), pasien.jeniskelamin.clone()),
        ("alamat".into(), pasien.alamat.clone()),
        ("notelp".into(), notelp.clone()),
    ]);

    let jk = match pasien.jeniskelamin.as_str() {
        "L" => "Laki-laki",
        "P" => "Perempuan",
        o => o,
    };
    let summary = vec![
        ("Tgl. Pelayanan", format!("{tglreg} ({})", hari(date))),
        ("Poli Tujuan", poli.label.clone()),
        ("Dokter", dokter.label.clone()),
        ("Penjamin", penjamin.label.clone()),
        ("No. RM", pasien.nopasien.clone()),
        ("Nama Pasien", pasien.namapasien.clone()),
        ("Jenis Kelamin", jk.to_string()),
        ("No. Penjamin", pasien.nokartu.clone()),
        ("No. Rujukan", label_rujukan(&pasien.rujukan, 0)),
        ("NIK", pasien.nik.clone()),
        ("Alamat", pasien.alamat.clone()),
        ("No. Telepon", notelp),
    ];
    Ok(Prepared { summary, payload, rujukan: pasien.rujukan, rujukan_idx: 0 })
}

/// Tolak data pasien yang tidak lengkap atau milik orang lain (mis. No. RM salah ketik).
fn cek_pasien(p: &parse::Pasien, lahir_profil: &str) -> Result<()> {
    if p.nopasien.is_empty() || p.namapasien.is_empty() {
        bail!("Data pasien dari RS tidak lengkap (No. RM atau nama kosong). Hubungi RS.");
    }
    if let (Some(a), Some(b)) = (parse::parse_date(&p.tanggallahir), parse::parse_date(lahir_profil))
        && a != b
    {
        bail!(
            "Tanggal lahir pasien yang ditemukan ({}) berbeda dengan profil ({lahir_profil}). Periksa nomor di profil.",
            p.tanggallahir
        );
    }
    Ok(())
}

/// Kirim ke `booking/simpan`, atau hanya tampilkan payload bila dry-run.
pub async fn submit(api: Api, journal: Journal, prepared: Prepared, dry_run: bool, tx: Tx) {
    if dry_run || !SIMPAN_ENABLED {
        journal.log("INFO", "DRY-RUN selesai, booking/simpan tidak dipanggil");
        let body = prepared
            .payload
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("\n");
        let _ = tx.send(Event::Done {
            ok: true,
            text: format!(
                "UJI COBA selesai: pendaftaran TIDAK dikirim ke RS{}.\nUbah Mode ke \"Kirim ke RS\" untuk mendaftar sungguhan.\n\nData yang akan dikirim:\n{body}",
                if SIMPAN_ENABLED { "" } else { " (mode simpan dinonaktifkan)" }
            ),
            pdf: None,
        });
        return;
    }
    let (ok, text, pdf) = send_simpan(&api, &journal, &prepared.payload).await;
    let _ = tx.send(Event::Done { ok, text, pdf });
}

/// Kirim pendaftaran dengan jejak lengkap di disk: data dicatat sebelum request, respons
/// mentah disimpan sebelum diparsing. Hasilnya (sukses, teks layar Hasil, kartu PDF).
async fn send_simpan(
    api: &Api,
    journal: &Journal,
    payload: &[(String, String)],
) -> (bool, String, Option<PathBuf>) {
    const CEK: &str = "Pendaftaran mungkin sudah masuk. Cek dulu ke RS sebelum mengirim ulang.";
    let arsip = match journal.begin_simpan(payload) {
        Ok(a) => a,
        Err(e) => return (false, format!("Pendaftaran TIDAK dikirim karena log tidak bisa ditulis: {e:#}"), None),
    };
    let res = match api.simpan(payload).await {
        Ok(r) => r,
        Err(e) => {
            journal.log("ERROR", &format!("SIMPAN tanpa respons: {e:#}"));
            return (false, format!("{e:#}\n\n{CEK}\nData terkirim: {}", arsip.request.display()), None);
        }
    };
    let saved = arsip.save_response(&res.body);
    let html = String::from_utf8_lossy(&res.body);
    let catatan = match &saved {
        Ok(()) => format!("Respons mentah: {}", arsip.response.display()),
        // Arsip gagal: tampilkan HTML utuh supaya kodenya tetap bisa dicari.
        Err(e) => format!("PERINGATAN: respons gagal diarsipkan ({e:#}). Isi mentah:\n{html}"),
    };
    let masalah = res.error.unwrap_or_default();

    let Some(b) = parse::parse_booking(&html) else {
        journal.log("ERROR", &format!("SIMPAN kode booking tidak terbaca. {masalah}\n{catatan}"));
        let text = parse::strip_html(&html);
        let text = if text.is_empty() { "(respons kosong)" } else { &text };
        return (
            false,
            format!(
                "Kode booking tidak ditemukan di respons server. {masalah}\n{CEK}\n{catatan}\n\nRespons:\n{text}"
            ),
            None,
        );
    };
    let detail: String = b.rows.iter().map(|(k, v)| format!("{k}: {v}\n")).collect();
    journal.log(
        "INFO",
        &format!("SIMPAN BERHASIL kode={} antrian={}\n{masalah}\n{detail}\n{catatan}", b.kode, b.antrian),
    );
    // Pendaftaran sudah berhasil; gagal membuat PDF cukup jadi peringatan.
    let (kartu, file) = match pdf::kartu(&b).and_then(|data| arsip.save_pdf(&b.kode, &data)) {
        Ok(p) => {
            journal.log("INFO", &format!("Kartu PDF: {}", p.display()));
            (format!("Kartu PDF: {}", p.display()), Some(p))
        }
        Err(e) => {
            journal.log("ERROR", &format!("Kartu PDF gagal dibuat: {e:#}"));
            (format!("Kartu PDF gagal dibuat: {e:#}"), None)
        }
    };
    let gambar = qr::render(&b.qr).unwrap_or_else(|| format!("(QR gagal dibuat, isi: {})", b.qr));
    let rows: String = b.rows.iter().map(|(k, v)| format!("{k:<16}: {v}\n")).collect();
    (
        true,
        format!(
            "PENDAFTARAN BERHASIL · Kode booking {} · No. antrian {}\n{kartu}\n{gambar}\n\n{rows}\n{catatan}",
            b.kode, b.antrian,
        ),
        file,
    )
}

fn find_value<'a>(opts: &'a [Opt], value: &str) -> Option<&'a Opt> {
    opts.iter().find(|o| o.value == value)
}

fn list(opts: &[Opt]) -> String {
    if opts.is_empty() {
        return "(kosong)".into();
    }
    opts.iter().map(|o| format!("{} [{}]", o.label, o.value)).collect::<Vec<_>>().join("; ")
}

pub fn hari(d: NaiveDate) -> &'static str {
    use chrono::Datelike;
    ["Senin", "Selasa", "Rabu", "Kamis", "Jumat", "Sabtu", "Minggu"]
        [d.weekday().num_days_from_monday() as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUKSES: &str = include_str!("../tests/fixtures/simpan_sukses.html");

    /// Server tiruan di localhost: balas satu request dengan `raw`, kembalikan request-nya.
    async fn mock(raw: String) -> (Api, tokio::task::JoinHandle<String>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = Api::new(&format!("http://{}", l.local_addr().unwrap())).unwrap();
        let h = tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut got = String::new();
            let mut buf = [0; 4096];
            while !got.contains("notelp=08") {
                let n = s.read(&mut buf).await.unwrap();
                assert!(n > 0, "request terputus: {got}");
                got.push_str(&String::from_utf8_lossy(&buf[..n]));
            }
            s.write_all(raw.as_bytes()).await.unwrap();
            got
        });
        (api, h)
    }

    fn http(status: &str, len: usize, body: &str) -> String {
        format!("HTTP/1.1 {status}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{body}")
    }

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("sk-log-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// Kirim ke server tiruan; hasil: (ok, teks, isi riwayat.log, respons terarsip).
    async fn kirim(name: &str, raw: String) -> (bool, String, String, String) {
        let dir = tmp(name);
        let journal = Journal::new(dir.clone());
        let (api, h) = mock(raw).await;
        let payload = vec![("nopasien".into(), "100001".into()), ("notelp".into(), "08".to_string())];
        let (ok, text, _) = send_simpan(&api, &journal, &payload).await;
        assert!(h.await.unwrap().starts_with("POST /booking/simpan"));
        let log = std::fs::read_to_string(journal.log_path()).unwrap();
        let mut arsip = String::new();
        for f in std::fs::read_dir(dir.join("simpan")).unwrap() {
            let p = f.unwrap().path();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(p.metadata().unwrap().permissions().mode() & 0o777, 0o600);
            }
            let isi = String::from_utf8_lossy(&std::fs::read(&p).unwrap()).into_owned();
            if p.to_string_lossy().ends_with("_request.txt") {
                assert_eq!(isi, "nopasien=100001\nnotelp=08\n");
            } else if p.extension().is_some_and(|e| e == "pdf") {
                assert!(p.to_string_lossy().ends_with("_ABCDEF.pdf") && isi.starts_with("%PDF-"));
            } else {
                arsip = isi;
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
        (ok, text, log, arsip)
    }

    #[tokio::test]
    async fn simpan_success_is_logged_with_qr() {
        let (ok, text, log, arsip) = kirim("ok", http("200 OK", SUKSES.len(), SUKSES)).await;
        assert!(ok, "{text}");
        assert!(text.contains("Kode booking ABCDEF · No. antrian 14"), "{text}");
        assert_eq!(text.lines().filter(|l| qr::is_qr_line(l)).count(), 15, "{text}");
        assert!(log.contains("SIMPAN BERHASIL kode=ABCDEF antrian=14"), "{log}");
        assert!(text.contains("_ABCDEF.pdf") && log.contains("_ABCDEF.pdf"), "{text}\n{log}");
        assert_eq!(arsip, SUKSES);
    }

    #[tokio::test]
    async fn simpan_unparseable_keeps_raw_response() {
        let body = "<div data-x='rahasia'>Format baru, nomor <b>ZZ-99</b></div>";
        let (ok, text, log, arsip) = kirim("aneh", http("200 OK", body.len(), body)).await;
        assert!(!ok);
        assert!(text.contains("ZZ-99") && text.contains("Cek dulu") && text.contains("_response.html"), "{text}");
        assert!(log.contains("ERROR") && log.contains("_response.html"), "{log}");
        assert_eq!(arsip, body);
    }

    #[tokio::test]
    async fn simpan_http_error_keeps_body() {
        let body = "<p>Message: gagal, ref QX12</p>";
        let (ok, text, log, arsip) =
            kirim("500", http("500 Internal Server Error", body.len(), body)).await;
        assert!(!ok);
        assert!(text.contains("HTTP 500") && text.contains("QX12"), "{text}");
        assert!(log.contains("HTTP 500"), "{log}");
        assert_eq!(arsip, body);
    }

    #[tokio::test]
    async fn simpan_cut_connection_keeps_partial_body() {
        // Server menjanjikan 9999 byte lalu putus setelah kode booking terkirim.
        let part = &SUKSES[..SUKSES.find("No. RM").unwrap()];
        let (ok, text, log, arsip) = kirim("putus", http("200 OK", 9999, part)).await;
        assert!(ok, "{text}");
        assert!(log.contains("kode=ABCDEF") && log.contains("respons terputus"), "{log}");
        assert_eq!(arsip, part);
    }

    #[test]
    fn patient_sanity_checks() {
        let p = parse::Pasien {
            nopasien: "1".into(),
            namapasien: "A".into(),
            tanggallahir: "01-01-1970".into(),
            ..Default::default()
        };
        assert!(cek_pasien(&p, "01-01-1970").is_ok());
        assert!(cek_pasien(&p, "02-01-1970").is_err());
        assert!(cek_pasien(&parse::Pasien { namapasien: "".into(), ..p.clone() }, "01-01-1970").is_err());
        assert!(cek_pasien(&parse::Pasien { tanggallahir: "".into(), ..p }, "01-01-1970").is_ok());
    }

    #[test]
    fn choosing_rujukan_changes_payload() {
        let opt = |v: &str| Opt { value: v.into(), label: v.into() };
        let mut p = Prepared {
            summary: vec![("No. Rujukan", "R1".into())],
            payload: vec![("norujukan".into(), "R1".into())],
            rujukan: vec![opt("R1"), opt("R2")],
            rujukan_idx: 0,
        };
        p.geser_rujukan(1);
        assert_eq!(p.payload[0].1, "R2");
        assert!(p.summary[0].1.contains("R2") && p.summary[0].1.contains("2 dari 2"));
        p.geser_rujukan(1);
        assert_eq!(p.payload[0].1, "R1");
    }

    #[tokio::test]
    async fn repeat_submission_is_detected() {
        let dir = tmp("ulang");
        let j = Journal::new(dir.clone());
        let data = |tgl: &str| -> Vec<(String, String)> {
            [("tglreg", tgl), ("idbagian", "62"), ("nopasien", "1"), ("notelp", "08")]
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .to_vec()
        };
        assert_eq!(j.pernah_kirim(&data("04-01-2027")), None);
        j.begin_simpan(&data("04-01-2027")).unwrap(); // tanpa respons: hasil tidak jelas
        assert!(!j.pernah_kirim(&data("04-01-2027")).unwrap().berhasil);
        assert_eq!(j.pernah_kirim(&data("05-01-2027")), None);
        tokio::time::sleep(Duration::from_millis(5)).await;
        let a = j.begin_simpan(&data("04-01-2027")).unwrap();
        a.save_response(SUKSES.as_bytes()).unwrap();
        assert!(j.pernah_kirim(&data("04-01-2027")).unwrap().berhasil);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn dry_run_never_sends() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let api = Api::new(&format!("http://{}", l.local_addr().unwrap())).unwrap();
        let dir = tmp("dry");
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let p = Prepared { summary: vec![], payload: vec![("nopasien".into(), "100001".into())], ..Default::default() };
        submit(api, Journal::new(dir.clone()), p, true, tx).await;
        let Some(Event::Done { ok: true, text, .. }) = rx.recv().await else { panic!() };
        assert!(text.contains("TIDAK dikirim") && text.contains("nopasien=100001"), "{text}");
        assert!(l.accept().is_err(), "dry-run tidak boleh membuat koneksi");
        assert!(!dir.join("simpan").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn simpan_not_sent_when_log_unwritable() {
        let file = tmp("blok");
        std::fs::write(&file, "").unwrap(); // file, bukan folder
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let api = Api::new(&format!("http://{}", l.local_addr().unwrap())).unwrap();
        let (ok, text, _) = send_simpan(&api, &Journal::new(file.clone()), &[]).await;
        assert!(!ok && text.contains("TIDAK dikirim"), "{text}");
        assert!(l.accept().is_err(), "request tidak boleh dibuat");
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn date_validation() {
        let w = Some((
            NaiveDate::from_ymd_opt(2026, 11, 29).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 5).unwrap(),
        ));
        assert!(validate_date("30-11-2026", w).is_ok());
        assert!(validate_date("10-12-2026", w).is_err());
        assert!(validate_date("2026-11-30", w).is_err());
        assert!(validate_date("10-12-2026", None).is_ok());
        assert_eq!(hari(NaiveDate::from_ymd_opt(2026, 11, 30).unwrap()), "Senin");
    }
}
