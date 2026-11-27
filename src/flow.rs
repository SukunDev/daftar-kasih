use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use chrono::NaiveDate;
use tokio::sync::mpsc::UnboundedSender;

use crate::api::Api;
use crate::config::{Profile, Retry};
use crate::parse::{self, FindPasien, Opt};

/// Saklar utama pengiriman ke `booking/simpan`. Selama `false`, semua run diperlakukan
/// sebagai dry-run dan request simpan tidak pernah dibuat.
pub const SIMPAN_ENABLED: bool = false;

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
    Running,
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
    Dokters { idbagian: String, tglreg: String, list: Vec<Opt> },
    /// Nama dokter unik satu poli, dikumpulkan dari seluruh tanggal window (editor profil).
    DokterNames { idbagian: String, list: Vec<String> },
    SessionFailed(String),
    Ready(Box<Prepared>),
    Failed(String),
    Done { ok: bool, text: String },
}

/// Data siap kirim + ringkasan untuk layar konfirmasi.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub summary: Vec<(&'static str, String)>,
    /// Field `booking/simpan`, urutan sama dengan serialize form di browser.
    pub payload: Vec<(String, String)>,
}

type Tx = UnboundedSender<Event>;

fn step(tx: &Tx, i: usize, s: StepStatus) {
    let _ = tx.send(Event::Step(i, s));
}

pub async fn open_session(api: Api, tx: Tx) {
    step(&tx, STEP_SESSION, StepStatus::Running);
    match api.home().await {
        Ok(home) => {
            let window = parse::parse_window(&home);
            let detail = match window {
                Some((s, e)) => format!("window {} s/d {}", s.format(parse::DATE_FMT), e.format(parse::DATE_FMT)),
                None => "window tanggal tidak terbaca".into(),
            };
            step(&tx, STEP_SESSION, StepStatus::Ok(detail));
            let _ = tx.send(Event::Session(window));
            let (poli, penjamin) = tokio::join!(api.get_poli(), api.get_penjamin());
            match (poli, penjamin) {
                (Ok(a), Ok(b)) => {
                    let _ = tx.send(Event::Options {
                        polis: parse::parse_options(&a),
                        penjamins: parse::parse_options(&b),
                    });
                }
                (Err(e), _) | (_, Err(e)) => {
                    let _ = tx.send(Event::Log(format!("gagal memuat daftar poli/penjamin: {e:#}")));
                }
            }
        }
        Err(e) => {
            step(&tx, STEP_SESSION, StepStatus::Fail);
            let _ = tx.send(Event::SessionFailed(format!("{e:#}")));
        }
    }
}

/// Kumpulkan nama dokter (tanpa jam) satu poli dari beberapa tanggal sekaligus.
pub async fn load_dokter_names(api: Api, idbagian: String, dates: Vec<String>, tx: Tx) {
    let mut set = tokio::task::JoinSet::new();
    for d in dates {
        let (api, id) = (api.clone(), idbagian.clone());
        set.spawn(async move { api.get_dokter(&id, &d).await });
    }
    let mut names = std::collections::BTreeSet::new();
    while let Some(res) = set.join_next().await {
        match res {
            Ok(Ok(html)) => {
                names.extend(parse::parse_options(&html).iter().map(|o| parse::dokter_name(&o.label)));
            }
            Ok(Err(e)) => {
                let _ = tx.send(Event::Log(format!("gagal memuat dokter: {e:#}")));
            }
            Err(_) => {}
        }
    }
    let _ = tx.send(Event::DokterNames { idbagian, list: names.into_iter().collect() });
}

/// Ambil jadwal dokter satu poli pada satu tanggal.
pub async fn load_dokters(api: Api, idbagian: String, tglreg: String, tx: Tx) {
    let list = match api.get_dokter(&idbagian, &tglreg).await {
        Ok(html) => parse::parse_options(&html),
        Err(e) => {
            let _ = tx.send(Event::Log(format!("gagal memuat dokter: {e:#}")));
            Vec::new()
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
    let mut current = STEP_DATE;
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
        step(tx, i, StepStatus::Running);
    };

    begin(STEP_DATE);
    let date = validate_date(tglreg, window)?;
    step(tx, STEP_DATE, StepStatus::Ok(format!("{} ({})", tglreg, hari(date))));

    begin(STEP_POLI);
    let polis = parse::parse_options(&api.get_poli().await?);
    let poli = find_value(&polis, &p.idbagian).ok_or_else(|| {
        anyhow!("idbagian '{}' tidak ada. Poli tersedia: {}", p.idbagian, list(&polis))
    })?;
    step(tx, STEP_POLI, StepStatus::Ok(poli.label.clone()));

    begin(STEP_DOKTER);
    let dokters = parse::parse_options(&api.get_dokter(&p.idbagian, tglreg).await?);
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
    let penjamins = parse::parse_options(&api.get_option_penjamin(&dokter.value).await?);
    let penjamin = find_value(&penjamins, &p.idpenjamin).ok_or_else(|| {
        anyhow!("penjamin '{}' tidak tersedia untuk dokter ini. Tersedia: {}", p.idpenjamin, list(&penjamins))
    })?;
    step(tx, STEP_PENJAMIN, StepStatus::Ok(penjamin.label.clone()));

    begin(STEP_PASIEN);
    let attempts = retry.attempts.max(1);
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
                    tokio::time::sleep(Duration::from_millis(retry.delay_ms)).await;
                }
            }
        }
    }
    let pasien = match found {
        None => bail!("findPasien gagal setelah {attempts} percobaan (server/BPJS error)"),
        Some(FindPasien::AlreadyRegistered(m)) => bail!("Sudah terdaftar: {m}"),
        Some(FindPasien::NotFound(m)) => bail!("Data pasien tidak ditemukan: {m}"),
        Some(FindPasien::Found(x)) => x,
    };
    let is_bpjs = p.idpenjamin == "2";
    let rujukan = pasien.rujukan.first();
    if is_bpjs && rujukan.is_none() {
        bail!("pasien BPJS tapi tidak ada No. Rujukan aktif");
    }
    if pasien.rujukan.len() > 1 {
        let _ = tx.send(Event::Log(format!(
            "{} rujukan ditemukan, dipakai yang pertama",
            pasien.rujukan.len()
        )));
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
        ("No. Rujukan", rujukan.map(|r| r.label.clone()).unwrap_or("-".into())),
        ("NIK", pasien.nik.clone()),
        ("Alamat", pasien.alamat.clone()),
        ("No. Telepon", notelp),
    ];
    Ok(Prepared { summary, payload })
}

/// Kirim ke `booking/simpan`, atau hanya tampilkan payload bila dry-run.
pub async fn submit(api: Api, prepared: Prepared, dry_run: bool, tx: Tx) {
    if dry_run || !SIMPAN_ENABLED {
        let body = prepared
            .payload
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("\n");
        let _ = tx.send(Event::Done {
            ok: true,
            text: format!(
                "DRY-RUN: booking/simpan TIDAK dipanggil{}.\nPayload yang akan dikirim:\n\n{body}",
                if SIMPAN_ENABLED { "" } else { " (mode simpan dinonaktifkan)" }
            ),
        });
        return;
    }
    let ev = match api.simpan(&prepared.payload).await {
        Ok(html) => {
            let text = parse::strip_html(&html);
            Event::Done {
                ok: true,
                text: if text.is_empty() { "(respons kosong)".into() } else { text },
            }
        }
        Err(e) => Event::Done { ok: false, text: format!("{e:#}") },
    };
    let _ = tx.send(ev);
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
