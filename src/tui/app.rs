use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::time::Instant;

use chrono::{Duration, Local, NaiveDate};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use tokio::sync::mpsc::UnboundedSender;

use crate::api::Api;
use super::editor::{self, EField, Editor};
use crate::config::{self, Profile, Retry};
use crate::journal::{Journal, PernahKirim};
use crate::flow::{self, Event, Prepared, STEPS, StepStatus};
use crate::parse::{self, DATE_FMT, Opt};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Form,
    Editor,
    Running,
    Confirm,
    Submitting,
    Result,
}

/// Jadwal satu poli pada satu tanggal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Jadwal {
    Memuat,
    Ada(Vec<Opt>),
    Gagal,
}

/// Field pada form awal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Profile,
    Date,
    Jam,
    Mode,
}

impl Field {
    pub const ALL: [Field; 4] = [Field::Profile, Field::Date, Field::Jam, Field::Mode];

    fn index(self) -> usize {
        Self::ALL.iter().position(|f| *f == self).unwrap()
    }
}

pub struct App {
    pub screen: Screen,
    pub field: Field,
    pub dry_run: bool,
    pub profiles: Vec<(String, Profile)>,
    pub profile_idx: usize,
    pub input: String,
    pub input_err: Option<String>,
    pub window: Option<(NaiveDate, NaiveDate)>,
    pub session_ready: bool,
    pub steps: Vec<StepStatus>,
    pub logs: Vec<String>,
    pub prepared: Option<Prepared>,
    /// Popup "Yakin kirim?" di layar konfirmasi.
    pub ask_submit: bool,
    /// Pengiriman sebelumnya untuk data yang sama (diperiksa saat popup dibuka).
    pub pernah: Option<PernahKirim>,
    prepared_at: Option<Instant>,
    /// Ctrl+C sudah ditekan sekali saat pengiriman berjalan.
    ask_abort: bool,
    pub result: Option<(bool, String)>,
    pub scroll: u16,
    /// Batas scroll layar Hasil, dihitung saat render.
    pub max_scroll: Cell<u16>,
    /// Gagal sebelum pengiriman, jadi aman diulang dengan `r`.
    pub can_retry: bool,
    pub pdf: Option<PathBuf>,
    /// Penghitung frame untuk animasi.
    pub tick: usize,
    pub run_started: Option<Instant>,
    pub quit: bool,
    pub editor: Option<Editor>,
    pub polis: Vec<Opt>,
    pub penjamins: Vec<Opt>,
    /// Jadwal per (idbagian, tanggal) selama window pendaftaran.
    pub jadwal: HashMap<(String, String), Jadwal>,
    /// Tanggal sudah dipilih user; jangan digeser otomatis ke hari praktik.
    tgl_manual: bool,
    /// Jam mulai praktik yang dipilih di form ("HH:MM"), kosong = belum ada.
    pub jam: String,
    pub notice: Option<String>,
    /// Kabar pengiriman lama yang terputus; tetap tampil selama aplikasi terbuka.
    pub kabar: Vec<String>,
    gantung_dicek: bool,
    pub config_path: PathBuf,
    /// Task `prepare` yang sedang jalan, supaya bisa dibatalkan saat kembali ke form.
    task: Option<tokio::task::JoinHandle<()>>,
    api: Api,
    journal: Journal,
    retry: Retry,
    tx: UnboundedSender<Event>,
}

impl App {
    pub fn new(
        api: Api,
        journal: Journal,
        profiles: Vec<(String, Profile)>,
        profile_idx: usize,
        retry: Retry,
        config_path: PathBuf,
        tx: UnboundedSender<Event>,
    ) -> Self {
        let tomorrow = Local::now().date_naive() + Duration::days(1);
        let first_run = profiles.is_empty();
        Self {
            screen: if first_run { Screen::Editor } else { Screen::Form },
            editor: first_run.then(Editor::new_profile),
            polis: Vec::new(),
            penjamins: Vec::new(),
            jadwal: HashMap::new(),
            kabar: Vec::new(),
            gantung_dicek: false,
            tgl_manual: false,
            jam: String::new(),
            notice: first_run.then(|| {
                format!("Belum ada profil. Buat profil pertama (disimpan ke {}).", config_path.display())
            }),
            config_path,
            task: None,
            field: Field::Date,
            dry_run: true,
            profiles,
            profile_idx,
            input: tomorrow.format(DATE_FMT).to_string(),
            input_err: None,
            window: None,
            session_ready: false,
            steps: vec![StepStatus::Pending; STEPS.len()],
            logs: Vec::new(),
            prepared: None,
            ask_submit: false,
            pernah: None,
            prepared_at: None,
            ask_abort: false,
            result: None,
            scroll: 0,
            max_scroll: Cell::new(0),
            can_retry: false,
            pdf: None,
            tick: 0,
            run_started: None,
            quit: false,
            api,
            journal,
            retry,
            tx,
        }
    }

    pub fn profile_name(&self) -> &str {
        self.profiles.get(self.profile_idx).map(|p| p.0.as_str()).unwrap_or("-")
    }

    pub fn profile(&self) -> &Profile {
        &self.profiles[self.profile_idx].1
    }

    pub fn start(&self) {
        tokio::spawn(flow::open_session(self.api.clone(), self.tx.clone()));
    }

    pub fn on_event(&mut self, ev: Event) {
        // Event dari proses yang sudah dibatalkan (user kembali ke form) diabaikan.
        let in_run = matches!(self.screen, Screen::Running | Screen::Submitting);
        self.log_event(&ev, in_run);
        match ev {
            Event::Step(i, s) if i == flow::STEP_SESSION || in_run => self.steps[i] = s,
            Event::Log(l) if in_run || self.screen == Screen::Editor => self.logs.push(l),
            Event::Step(..) | Event::Log(_) => {}
            Event::Ready(_) | Event::Failed(_) | Event::Done { .. } if !in_run => {}
            Event::Session(window) => {
                self.window = window;
                self.session_ready = true;
                if !std::mem::replace(&mut self.gantung_dicek, true) {
                    tokio::spawn(flow::cek_gantung(self.api.clone(), self.journal.clone(), self.tx.clone()));
                }
                // Geser default (besok) ke dalam window kalau perlu.
                if let (Some((s, e)), Some(d), false) = (window, parse::parse_date(&self.input), in_run) {
                    self.input = d.clamp(s, e).format(DATE_FMT).to_string();
                }
                self.refresh_slots();
                self.refresh_editor();
            }
            Event::Kabar(k) => self.kabar.push(k),
            Event::Options { polis, penjamins } => {
                self.polis = polis;
                self.penjamins = penjamins;
            }
            Event::Dokters { idbagian, tglreg, list } => {
                let j = list.map_or(Jadwal::Gagal, Jadwal::Ada);
                self.jadwal.insert((idbagian, tglreg), j);
                // Jangan ubah pilihan di belakang proses yang sedang jalan.
                if matches!(self.screen, Screen::Form | Screen::Editor) {
                    self.auto_tanggal();
                    self.fix_jam();
                }
            }
            Event::SessionFailed(e) if self.screen == Screen::Editor => {
                self.logs.push(format!("Belum terhubung ke server RS, dicoba lagi otomatis: {e}"));
                let (api, tx) = (self.api.clone(), self.tx.clone());
                tokio::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                    flow::open_session(api, tx).await;
                });
            }
            // Muat ulang dari form yang gagal belakangan tidak boleh mengganggu proses lain.
            Event::SessionFailed(_) if self.screen != Screen::Form => {}
            Event::SessionFailed(e) => {
                self.finish(false, format!("Tidak bisa terhubung ke server RS. Periksa koneksi internet.\n\n{e}"));
                self.can_retry = true;
            }
            Event::Ready(p) => {
                self.prepared = Some(*p);
                self.prepared_at = Some(Instant::now());
                self.screen = Screen::Confirm;
            }
            Event::Failed(e) => {
                self.finish(false, e);
                self.can_retry = true;
            }
            Event::Done { ok, text, pdf } => {
                self.finish(ok, text);
                self.pdf = pdf;
            }
        }
    }

    /// Catat jalannya proses ke riwayat.log (hasil simpan dicatat sendiri oleh `flow`).
    fn log_event(&self, ev: &Event, in_run: bool) {
        match ev {
            Event::Step(i, s) if *i == flow::STEP_SESSION || in_run => match s {
                StepStatus::Ok(d) => self.journal.log("INFO", &format!("{}: {d}", STEPS[*i])),
                StepStatus::Fail => self.journal.log("ERROR", &format!("{}: gagal", STEPS[*i])),
                StepStatus::Pending | StepStatus::Running(_) => {}
            },
            Event::Log(l) => self.journal.log("WARN", l),
            Event::SessionFailed(e) => self.journal.log("ERROR", e),
            Event::Failed(e) if in_run => self.journal.log("ERROR", e),
            _ => {}
        }
    }

    /// Kembali ke layar utama: hasil/log proses sebelumnya dibersihkan, pilihan form tetap.
    fn back_to_form(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort();
        }
        // Setelah gagal, jadwal/kuota bisa sudah berubah.
        if matches!(self.result, Some((false, _))) {
            self.jadwal.clear();
        }
        let session = self.steps[flow::STEP_SESSION].clone();
        self.steps = vec![StepStatus::Pending; STEPS.len()];
        self.logs.clear();
        self.prepared = None;
        self.ask_submit = false;
        self.result = None;
        self.can_retry = false;
        self.pdf = None;
        self.notice = None;
        self.scroll = 0;
        self.screen = Screen::Form;
        if self.session_ready {
            self.steps[flow::STEP_SESSION] = session;
            self.refresh_slots();
        } else {
            // Sesi gagal dibuka sebelumnya: coba lagi.
            self.start();
        }
    }

    fn finish(&mut self, ok: bool, text: String) {
        self.result = Some((ok, text));
        self.scroll = 0;
        self.can_retry = false;
        self.pdf = None;
        self.notice = None;
        self.screen = Screen::Result;
    }

    pub fn on_key(&mut self, k: KeyEvent) {
        if k.modifiers.contains(KeyModifiers::CONTROL) && k.code == KeyCode::Char('c') {
            // Keluar saat mengirim = jawaban server (kode booking) hilang.
            if self.screen == Screen::Submitting && !self.ask_abort {
                self.ask_abort = true;
                self.logs.push(
                    "Pengiriman sedang berjalan; keluar sekarang membuat kode booking tidak tercatat. Ctrl+C sekali lagi untuk tetap keluar.".into(),
                );
                return;
            }
            self.quit = true;
            return;
        }
        match self.screen {
            Screen::Form => self.on_form_key(k.code),
            Screen::Editor => self.on_editor_key(k.code),
            // Esc membatalkan proses dan kembali ke form.
            Screen::Running => {
                if k.code == KeyCode::Esc {
                    self.journal.log("INFO", "Proses dibatalkan user");
                    self.back_to_form();
                }
            }
            // Request simpan tidak dibatalkan di tengah jalan; tunggu hasilnya.
            Screen::Submitting => {}
            // Dua langkah: Enter membuka popup tanggal & jam, hanya `y` yang melanjutkan.
            Screen::Confirm if self.ask_submit => match k.code {
                KeyCode::Char('y') | KeyCode::Char('Y') => {
                    self.ask_submit = false;
                    self.kirim();
                }
                // Tanggal/jam salah: langsung ke tempat mengubahnya.
                KeyCode::Char('n') | KeyCode::Char('N') => {
                    self.back_to_form();
                    self.field = Field::Date;
                }
                KeyCode::Esc => self.ask_submit = false,
                _ => {}
            },
            Screen::Confirm => match k.code {
                KeyCode::Enter => {
                    self.pernah = self
                        .prepared
                        .as_ref()
                        .filter(|_| !self.dry_run)
                        .and_then(|p| self.journal.pernah_kirim(&p.payload));
                    self.ask_submit = true;
                }
                KeyCode::Left | KeyCode::Right => {
                    if let Some(p) = &mut self.prepared {
                        p.geser_rujukan(if k.code == KeyCode::Left { -1 } else { 1 });
                    }
                }
                KeyCode::Esc | KeyCode::Char('b') => self.back_to_form(),
                KeyCode::Char('q') => self.quit = true,
                _ => {}
            },
            Screen::Result => match k.code {
                KeyCode::Up | KeyCode::Char('k') => self.scroll = self.scroll.saturating_sub(1),
                KeyCode::Down | KeyCode::Char('j') => self.scroll_by(1),
                KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(10),
                KeyCode::PageDown | KeyCode::Char(' ') => self.scroll_by(10),
                KeyCode::Home => self.scroll = 0,
                KeyCode::End => self.scroll = self.max_scroll.get(),
                KeyCode::Char('r') if self.can_retry => {
                    let siap = self.session_ready;
                    self.back_to_form();
                    if siap {
                        self.mulai_proses();
                    }
                }
                KeyCode::Char('o') => self.buka_pdf(),
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('b') => self.back_to_form(),
                KeyCode::Char('q') => self.quit = true,
                _ => {}
            },
        }
    }

    fn scroll_by(&mut self, n: u16) {
        self.scroll = self.scroll.saturating_add(n).min(self.max_scroll.get());
    }

    /// Proses latar mati tanpa memberi hasil (panic): jangan biarkan layar menunggu selamanya.
    pub fn task_selesai(&self) -> bool {
        self.task.as_ref().is_some_and(|t| t.is_finished())
    }

    pub fn proses_terputus(&mut self) {
        let mengirim = self.screen == Screen::Submitting;
        if !mengirim && self.screen != Screen::Running {
            return;
        }
        self.journal.log("ERROR", "Proses berhenti tanpa hasil (kesalahan internal)");
        let text = if mengirim {
            "Terjadi kesalahan di aplikasi saat mengirim. Pendaftaran mungkin sudah masuk: periksa folder logs/simpan dan tanyakan ke RS sebelum mengirim ulang."
        } else {
            "Terjadi kesalahan di aplikasi sebelum pengiriman. Belum ada yang dikirim ke RS."
        };
        self.finish(false, text.into());
        self.can_retry = !mengirim;
    }

    fn kirim(&mut self) {
        // Data lama (layar ditinggal) bisa sudah tidak cocok dengan kuota/sesi di server.
        let basi = self.prepared_at.is_some_and(|t| t.elapsed().as_secs() > 600);
        if basi && !self.dry_run {
            self.finish(false, "Data sudah lebih dari 10 menit sejak diperiksa. Belum ada yang dikirim; periksa ulang dulu.".into());
            self.can_retry = true;
            return;
        }
        self.ask_abort = false;
        if let Some(p) = self.prepared.clone() {
            self.screen = Screen::Submitting;
            self.run_started = Some(Instant::now());
            let (api, journal, tx) = (self.api.clone(), self.journal.clone(), self.tx.clone());
            self.task = Some(tokio::spawn(flow::submit(api, journal, p, self.dry_run, tx)));
        }
    }

    /// Buka kartu PDF dengan aplikasi bawaan sistem.
    fn buka_pdf(&mut self) {
        use std::process::{Command, Stdio};
        let Some(pdf) = &self.pdf else { return };
        let program = if cfg!(target_os = "macos") {
            "open"
        } else if cfg!(windows) {
            "explorer"
        } else {
            "xdg-open"
        };
        let res = Command::new(program)
            .arg(pdf)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        self.notice = Some(match res {
            Ok(_) => "Membuka kartu PDF…".into(),
            Err(e) => format!("PDF tidak bisa dibuka otomatis ({e}). Buka manual: {}", pdf.display()),
        });
    }

    fn on_form_key(&mut self, code: KeyCode) {
        self.notice = None;
        let n = Field::ALL.len();
        match code {
            KeyCode::Char('q') => self.quit = true,
            // Esc dipakai untuk "kembali" di layar lain; jangan sampai kebablasan keluar.
            KeyCode::Esc => {
                self.input_err = None;
                self.notice = Some("Tekan q untuk keluar.".into());
                return;
            }
            KeyCode::Enter if self.session_ready => self.submit_form(),
            KeyCode::Enter => self.input_err = Some("Masih menghubungi server RS, tunggu sebentar.".into()),
            KeyCode::Char('r') if self.session_ready => {
                self.jadwal.clear();
                self.input_err = None;
                self.start(); // window bisa berubah bila hari sudah berganti
            }
            KeyCode::Char('n') => self.open_editor(Editor::new_profile()),
            KeyCode::Char('e') => {
                let (name, p) = self.profiles[self.profile_idx].clone();
                self.open_editor(Editor::edit(&name, &p));
            }
            KeyCode::Up | KeyCode::BackTab => {
                self.field = Field::ALL[(self.field.index() + n - 1) % n];
            }
            KeyCode::Down | KeyCode::Tab => {
                self.field = Field::ALL[(self.field.index() + 1) % n];
            }
            KeyCode::Left => self.change(-1),
            KeyCode::Right | KeyCode::Char(' ') => self.change(1),
            KeyCode::Backspace if self.field == Field::Date => {
                parse::date_input_pop(&mut self.input);
                self.tgl_manual = true;
                self.input_err = None;
            }
            KeyCode::Char(c) if self.field == Field::Date && c.is_ascii_digit() => {
                parse::date_input_push(&mut self.input, c);
                self.tgl_manual = true;
                self.input_err = None;
            }
            _ => {}
        }
        if self.screen == Screen::Form {
            self.refresh_slots();
        }
    }

    fn open_editor(&mut self, ed: Editor) {
        self.editor = Some(ed);
        self.notice = None;
        self.screen = Screen::Editor;
        self.refresh_editor();
    }

    /// Semua tanggal di window pendaftaran (fallback: besok s/d +6 hari).
    pub fn window_dates(&self) -> Vec<String> {
        let (s, e) = self.window.unwrap_or_else(|| {
            let t = Local::now().date_naive() + Duration::days(1);
            (t, t + Duration::days(6))
        });
        s.iter_days().take_while(|d| *d <= e).take(14).map(|d| d.format(DATE_FMT).to_string()).collect()
    }

    /// Muat jadwal satu poli untuk seluruh window; tanggal yang sudah ada dilewati.
    fn muat_jadwal(&mut self, idbagian: &str) {
        if !self.session_ready || idbagian.is_empty() {
            return;
        }
        let mut dates = self.window_dates();
        // Window tidak terbaca: tanggal yang diketik user juga perlu dimuat.
        if let (None, Some(d)) = (self.window, parse::parse_date(&self.input)) {
            dates.push(d.format(DATE_FMT).to_string());
        }
        for tgl in dates {
            let key = (idbagian.to_string(), tgl);
            if self.jadwal.contains_key(&key) {
                continue;
            }
            self.jadwal.insert(key.clone(), Jadwal::Memuat);
            tokio::spawn(flow::load_dokters(self.api.clone(), key.0, key.1, self.tx.clone()));
        }
    }

    fn refresh_editor(&mut self) {
        if let Some(id) = self.editor.as_ref().map(|e| e.idbagian.clone()) {
            self.muat_jadwal(&id);
        }
    }

    /// Muat jadwal profil aktif, lalu sesuaikan tanggal & jam dengan hari praktik.
    fn refresh_slots(&mut self) {
        let Some(id) = self.profiles.get(self.profile_idx).map(|(_, p)| p.idbagian.clone()) else { return };
        self.muat_jadwal(&id);
        self.auto_tanggal();
        self.fix_jam();
    }

    /// Nama dokter satu poli selama window, dan apakah masih ada tanggal yang dimuat.
    pub fn dokter_names(&self, idbagian: &str) -> (Vec<String>, bool) {
        let mut names = BTreeSet::new();
        let mut memuat = !self.session_ready;
        for (_, j) in self.jadwal.iter().filter(|((id, _), _)| id == idbagian) {
            match j {
                Jadwal::Memuat => memuat = true,
                Jadwal::Ada(v) => names.extend(v.iter().map(|o| parse::dokter_name(&o.label))),
                Jadwal::Gagal => {}
            }
        }
        (names.into_iter().collect(), memuat)
    }

    /// Jadwal poli profil aktif pada satu tanggal (`None` = belum pernah dimuat).
    pub fn jadwal_on(&self, tgl: &str) -> Option<&Jadwal> {
        let (_, p) = self.profiles.get(self.profile_idx)?;
        self.jadwal.get(&(p.idbagian.clone(), tgl.to_string()))
    }

    /// Praktik dokter profil aktif pada satu tanggal: (option, jam mulai, jam selesai).
    pub fn slots_on(&self, tgl: &str) -> Vec<(&Opt, String, String)> {
        let Some((_, p)) = self.profiles.get(self.profile_idx) else { return Vec::new() };
        let cur = p.dokter.trim().to_lowercase();
        let Some(Jadwal::Ada(list)) = self.jadwal_on(tgl) else { return Vec::new() };
        if cur.is_empty() {
            return Vec::new();
        }
        list.iter()
            .filter(|o| parse::dokter_name(&o.label).to_lowercase().contains(&cur))
            .filter_map(|o| parse::dokter_jam(&o.label).map(|(s, e)| (o, s, e)))
            .collect()
    }

    pub fn my_slots(&self) -> Vec<(&Opt, String, String)> {
        self.slots_on(&self.input)
    }

    /// Selama user belum memilih tanggal, pakai hari praktik terdekat.
    fn auto_tanggal(&mut self) {
        if self.tgl_manual || !self.session_ready {
            return;
        }
        for tgl in self.window_dates() {
            // Tanggal lebih awal belum selesai dimuat: tunggu, supaya pilihan tidak melompat.
            if self.jadwal_on(&tgl).is_none_or(|j| *j == Jadwal::Memuat) {
                return;
            }
            if !self.slots_on(&tgl).is_empty() {
                self.input = tgl;
                return;
            }
        }
    }

    /// Pastikan jam terpilih ada di jadwal; kalau tidak, pilih jadwal pertama (atau kosong).
    fn fix_jam(&mut self) {
        // Selama jadwal dimuat (mis. saat "coba lagi"), pilihan jam dipertahankan.
        if matches!(self.jadwal_on(&self.input), None | Some(Jadwal::Memuat)) {
            return;
        }
        let slots = self.my_slots();
        if !slots.iter().any(|(_, s, _)| *s == self.jam) {
            self.jam = slots.first().map(|(_, s, _)| s.clone()).unwrap_or_default();
        }
    }

    fn on_editor_key(&mut self, code: KeyCode) {
        let (names, _) = self
            .editor
            .as_ref()
            .map(|e| self.dokter_names(&e.idbagian))
            .unwrap_or_default();
        let Some(ed) = self.editor.as_mut() else { return };
        if code != KeyCode::Esc {
            ed.ask_discard = false;
        }
        match code {
            KeyCode::Esc if ed.dirty && !ed.ask_discard => {
                ed.ask_discard = true;
                ed.err = Some("Perubahan belum disimpan. Esc sekali lagi untuk membuang, Enter untuk simpan.".into());
                return;
            }
            KeyCode::Esc => {
                self.editor = None;
                if self.profiles.is_empty() {
                    self.quit = true;
                } else {
                    self.screen = Screen::Form;
                }
                return;
            }
            KeyCode::Enter => return self.save_editor(),
            KeyCode::Up | KeyCode::BackTab => ed.field = ed.field.step(-1),
            KeyCode::Down | KeyCode::Tab => ed.field = ed.field.step(1),
            KeyCode::Left | KeyCode::Right => {
                let d = if code == KeyCode::Left { -1 } else { 1 };
                match ed.field {
                    EField::Poli => {
                        if let Some(o) = editor::cycle(&self.polis, &ed.idbagian, d) {
                            ed.idbagian = o.value.clone();
                            ed.dokter.clear();
                        }
                    }
                    EField::Penjamin => {
                        if let Some(o) = editor::cycle(&self.penjamins, &ed.idpenjamin, d) {
                            ed.idpenjamin = o.value.clone();
                        }
                    }
                    EField::Dokter => {
                        if let Some(n) = editor::cycle_name(&names, &ed.dokter, d) {
                            ed.dokter = n;
                        }
                    }
                    _ => {}
                }
                ed.dirty |= !ed.field.is_text();
                ed.err = None;
            }
            // Huruf di field pilihan = lompat ke pilihan yang diawali huruf itu.
            KeyCode::Char(c) if !ed.field.is_text() => {
                let labels = |v: &[Opt]| v.iter().map(|o| o.label.clone()).collect::<Vec<_>>();
                let at = |v: &[Opt], id: &str| v.iter().position(|o| o.value == id);
                match ed.field {
                    EField::Poli => {
                        let cur = at(&self.polis, &ed.idbagian);
                        if let Some(i) = editor::jump(&labels(&self.polis), cur, c)
                            && cur != Some(i)
                        {
                            ed.idbagian = self.polis[i].value.clone();
                            ed.dokter.clear();
                            ed.dirty = true;
                        }
                    }
                    EField::Penjamin => {
                        let cur = at(&self.penjamins, &ed.idpenjamin);
                        if let Some(i) = editor::jump(&labels(&self.penjamins), cur, c) {
                            ed.idpenjamin = self.penjamins[i].value.clone();
                            ed.dirty = true;
                        }
                    }
                    _ => {
                        let cur = names.iter().position(|n| *n == ed.dokter);
                        if let Some(i) = editor::jump(&names, cur, c) {
                            ed.dokter = names[i].clone();
                            ed.dirty = true;
                        }
                    }
                }
                ed.err = None;
            }
            KeyCode::Backspace => {
                ed.dirty |= ed.field.is_text();
                if ed.field == EField::Lahir {
                    parse::date_input_pop(&mut ed.tanggallahir);
                } else if let Some(t) = ed.text_mut() {
                    t.pop();
                }
                ed.err = None;
            }
            KeyCode::Char(c) if ed.accepts(c) => {
                ed.dirty = true;
                if ed.field == EField::Lahir {
                    parse::date_input_push(&mut ed.tanggallahir, c);
                } else if let Some(t) = ed.text_mut() {
                    t.push(c);
                }
                ed.err = None;
            }
            _ => {}
        }
        self.refresh_editor();
    }

    fn save_editor(&mut self) {
        let Some(ed) = self.editor.as_mut() else { return };
        let (name, profile) = match ed.build(&self.profiles) {
            Ok(x) => x,
            // Belum lengkap: langsung pindah ke field yang perlu diisi.
            Err((field, e)) => {
                ed.field = field;
                ed.err = Some(e);
                return;
            }
        };
        let original = ed.original.clone();
        if let Err(e) = config::save_profile(&self.config_path, &name, &profile, original.as_deref()) {
            ed.err = Some(format!("Gagal menyimpan: {e:#}"));
            return;
        }
        if let Some(old) = &original {
            self.profiles.retain(|(n, _)| n != old);
        }
        self.profiles.retain(|(n, _)| *n != name);
        self.profiles.push((name.clone(), profile));
        self.profiles.sort_by(|a, b| a.0.cmp(&b.0));
        self.profile_idx = self.profiles.iter().position(|(n, _)| *n == name).unwrap_or(0);
        let verb = if original.is_some() { "diperbarui" } else { "ditambahkan" };
        self.notice = Some(format!("Profil '{name}' {verb} di {}", self.config_path.display()));
        self.editor = None;
        self.field = Field::Profile;
        self.screen = Screen::Form;
        // Poli/dokter profil bisa berubah: muat ulang jadwal.
        self.tgl_manual = false;
        self.refresh_slots();
    }

    fn change(&mut self, delta: i64) {
        self.input_err = None;
        match self.field {
            Field::Profile => {
                let n = self.profiles.len() as i64;
                self.profile_idx = (self.profile_idx as i64 + delta).rem_euclid(n) as usize;
                self.tgl_manual = false;
            }
            Field::Date => self.shift_date(delta),
            Field::Jam => {
                let slots: Vec<String> = self.my_slots().into_iter().map(|(_, s, _)| s).collect();
                if !slots.is_empty() {
                    let n = slots.len() as i64;
                    let i = slots.iter().position(|s| *s == self.jam).unwrap_or(0) as i64;
                    self.jam = slots[(i + delta).rem_euclid(n) as usize].clone();
                }
            }
            Field::Mode if flow::SIMPAN_ENABLED => self.dry_run = !self.dry_run,
            Field::Mode => {}
        }
    }

    /// Geser ke hari praktik berikut/sebelumnya; per hari bila tidak ada jadwal sama sekali.
    fn shift_date(&mut self, days: i64) {
        self.tgl_manual = true;
        let praktik: Vec<NaiveDate> = self
            .window_dates()
            .iter()
            .filter(|t| !self.slots_on(t).is_empty())
            .filter_map(|t| parse::parse_date(t))
            .collect();
        if let (false, Some(now)) = (praktik.is_empty(), parse::parse_date(&self.input)) {
            let tujuan = if days > 0 {
                praktik.iter().find(|d| **d > now)
            } else {
                praktik.iter().rev().find(|d| **d < now)
            };
            if let Some(d) = tujuan {
                self.input = d.format(DATE_FMT).to_string();
            }
            return;
        }
        let base = parse::parse_date(&self.input)
            .unwrap_or_else(|| Local::now().date_naive() + Duration::days(1));
        let mut d = base + Duration::days(days);
        if let Some((s, e)) = self.window {
            d = d.clamp(s, e);
        }
        self.input = d.format(DATE_FMT).to_string();
        self.input_err = None;
    }

    fn submit_form(&mut self) {
        if let Err(e) = flow::validate_date(&self.input, self.window) {
            self.input_err = Some(format!("{e:#}"));
            self.field = Field::Date;
            return;
        }
        match self.jadwal_on(&self.input) {
            None | Some(Jadwal::Memuat) => {
                self.input_err = Some("Jadwal dokter masih dimuat, tunggu sebentar.".into());
                return;
            }
            Some(Jadwal::Gagal) => {
                self.input_err = Some("Jadwal tanggal ini gagal dimuat. Tekan r untuk memuat ulang.".into());
                return;
            }
            Some(Jadwal::Ada(_)) => {}
        }
        if self.my_slots().is_empty() {
            self.input_err =
                Some("Dokter tidak praktik di tanggal ini. Pilih tanggal lain dengan ←/→.".into());
            self.field = Field::Date;
            return;
        }
        if self.jam.is_empty() {
            self.input_err = Some("Pilih jam dokter.".into());
            self.field = Field::Jam;
            return;
        }
        self.mulai_proses();
    }

    fn mulai_proses(&mut self) {
        self.input_err = None;
        self.tgl_manual = true;
        self.run_started = Some(Instant::now());
        self.journal.log(
            "INFO",
            &format!(
                "MULAI profil={} tgl={} jam={} mode={}",
                self.profile_name(),
                self.input,
                self.jam,
                if self.dry_run { "uji-coba" } else { "KIRIM" }
            ),
        );
        self.screen = Screen::Running;
        for st in self.steps.iter_mut() {
            *st = StepStatus::Pending;
        }
        self.logs.clear();
        self.task = Some(tokio::spawn(flow::prepare(
            self.api.clone(),
            self.profile().clone(),
            self.jam.clone(),
            self.retry.clone(),
            self.input.trim().to_string(),
            self.window,
            self.tx.clone(),
        )));
    }
}
