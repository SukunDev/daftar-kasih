use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use chrono::{Duration, Local, NaiveDate};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use tokio::sync::mpsc::UnboundedSender;

use crate::api::Api;
use super::editor::{self, EField, Editor};
use crate::config::{self, Profile, Retry};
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
    pub result: Option<(bool, String)>,
    pub scroll: u16,
    pub quit: bool,
    pub editor: Option<Editor>,
    pub polis: Vec<Opt>,
    pub penjamins: Vec<Opt>,
    /// Jadwal dokter poli profil pada tanggal form + (idbagian, tglreg) asalnya.
    pub dokters: Vec<Opt>,
    pub dokters_for: Option<(String, String)>,
    pub dokters_loading: bool,
    /// Jam mulai praktik yang dipilih di form ("HH:MM"), kosong = belum ada.
    pub jam: String,
    /// Nama dokter per poli selama window pendaftaran (untuk editor profil).
    pub dokter_names: HashMap<String, Vec<String>>,
    pub names_loading: HashSet<String>,
    pub notice: Option<String>,
    pub config_path: PathBuf,
    /// Task `prepare` yang sedang jalan, supaya bisa dibatalkan saat kembali ke form.
    task: Option<tokio::task::JoinHandle<()>>,
    api: Api,
    retry: Retry,
    tx: UnboundedSender<Event>,
}

impl App {
    pub fn new(
        api: Api,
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
            dokters: Vec::new(),
            dokters_for: None,
            dokters_loading: false,
            jam: String::new(),
            dokter_names: HashMap::new(),
            names_loading: HashSet::new(),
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
            result: None,
            scroll: 0,
            quit: false,
            api,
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
        match ev {
            Event::Step(i, s) if i == flow::STEP_SESSION || in_run => self.steps[i] = s,
            Event::Log(l) if in_run || self.screen == Screen::Editor => self.logs.push(l),
            Event::Step(..) | Event::Log(_) => {}
            Event::Ready(_) | Event::Failed(_) | Event::Done { .. } if !in_run => {}
            Event::Session(window) => {
                self.window = window;
                self.session_ready = true;
                // Geser default (besok) ke dalam window kalau perlu.
                if let (Some((s, e)), Some(d)) = (window, parse::parse_date(&self.input)) {
                    self.input = d.clamp(s, e).format(DATE_FMT).to_string();
                }
                self.refresh_slots();
                self.refresh_names();
            }
            Event::Options { polis, penjamins } => {
                self.polis = polis;
                self.penjamins = penjamins;
            }
            Event::Dokters { idbagian, tglreg, list } => {
                if self.dokters_for == Some((idbagian, tglreg)) {
                    self.dokters = list;
                    self.dokters_loading = false;
                    self.fix_jam();
                }
            }
            Event::DokterNames { idbagian, list } => {
                self.names_loading.remove(&idbagian);
                self.dokter_names.insert(idbagian, list);
            }
            Event::SessionFailed(e) if self.screen == Screen::Editor => {
                self.logs.push(format!("Gagal membuka sesi: {e}"));
            }
            Event::SessionFailed(e) => self.finish(false, format!("Gagal membuka sesi: {e}")),
            Event::Ready(p) => {
                self.prepared = Some(*p);
                self.screen = Screen::Confirm;
            }
            Event::Failed(e) => self.finish(false, e),
            Event::Done { ok, text } => self.finish(ok, text),
        }
    }

    /// Kembali ke layar utama: hasil/log proses sebelumnya dibersihkan, pilihan form tetap.
    fn back_to_form(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort();
        }
        let session = self.steps[flow::STEP_SESSION].clone();
        self.steps = vec![StepStatus::Pending; STEPS.len()];
        self.logs.clear();
        self.prepared = None;
        self.ask_submit = false;
        self.result = None;
        self.scroll = 0;
        self.screen = Screen::Form;
        if self.session_ready {
            self.steps[flow::STEP_SESSION] = session;
        } else {
            // Sesi gagal dibuka sebelumnya: coba lagi.
            self.start();
        }
    }

    fn finish(&mut self, ok: bool, text: String) {
        self.result = Some((ok, text));
        self.scroll = 0;
        self.screen = Screen::Result;
    }

    pub fn on_key(&mut self, k: KeyEvent) {
        if k.modifiers.contains(KeyModifiers::CONTROL) && k.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        match self.screen {
            Screen::Form => self.on_form_key(k.code),
            Screen::Editor => self.on_editor_key(k.code),
            // Esc membatalkan proses dan kembali ke form.
            Screen::Running => {
                if k.code == KeyCode::Esc {
                    self.back_to_form();
                }
            }
            // Request simpan tidak dibatalkan di tengah jalan; tunggu hasilnya.
            Screen::Submitting => {}
            // Konfirmasi dua langkah: Enter membuka popup, `y` baru mengirim.
            Screen::Confirm if self.ask_submit => match k.code {
                KeyCode::Char('y') | KeyCode::Char('Y') => {
                    self.ask_submit = false;
                    if let Some(p) = self.prepared.clone() {
                        self.screen = Screen::Submitting;
                        tokio::spawn(flow::submit(self.api.clone(), p, self.dry_run, self.tx.clone()));
                    }
                }
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => self.ask_submit = false,
                _ => {}
            },
            Screen::Confirm => match k.code {
                KeyCode::Enter => self.ask_submit = true,
                KeyCode::Esc | KeyCode::Char('b') => self.back_to_form(),
                KeyCode::Char('q') => self.quit = true,
                _ => {}
            },
            Screen::Result => match k.code {
                KeyCode::Up | KeyCode::Char('k') => self.scroll = self.scroll.saturating_sub(1),
                KeyCode::Down | KeyCode::Char('j') => self.scroll = self.scroll.saturating_add(1),
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('b') => self.back_to_form(),
                KeyCode::Char('q') => self.quit = true,
                _ => {}
            },
        }
    }

    fn on_form_key(&mut self, code: KeyCode) {
        let n = Field::ALL.len();
        match code {
            KeyCode::Esc | KeyCode::Char('q') => self.quit = true,
            KeyCode::Enter if self.session_ready => self.submit_form(),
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
                self.input_err = None;
            }
            KeyCode::Char(c) if self.field == Field::Date && c.is_ascii_digit() => {
                parse::date_input_push(&mut self.input, c);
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
        self.refresh_names();
    }

    /// Semua tanggal di window pendaftaran (fallback: besok s/d +6 hari).
    fn window_dates(&self) -> Vec<String> {
        let (s, e) = self.window.unwrap_or_else(|| {
            let t = Local::now().date_naive() + Duration::days(1);
            (t, t + Duration::days(6))
        });
        s.iter_days().take_while(|d| *d <= e).map(|d| d.format(DATE_FMT).to_string()).collect()
    }

    /// Kumpulkan nama dokter poli yang sedang dipilih di editor (sekali per poli).
    fn refresh_names(&mut self) {
        let Some(ed) = &self.editor else { return };
        let id = ed.idbagian.clone();
        if id.is_empty()
            || !self.session_ready
            || self.dokter_names.contains_key(&id)
            || self.names_loading.contains(&id)
        {
            return;
        }
        self.names_loading.insert(id.clone());
        tokio::spawn(flow::load_dokter_names(self.api.clone(), id, self.window_dates(), self.tx.clone()));
    }

    /// Jadwal dokter profil aktif pada tanggal form: (option, jam mulai, jam selesai).
    pub fn my_slots(&self) -> Vec<(&Opt, String, String)> {
        let Some((_, p)) = self.profiles.get(self.profile_idx) else { return Vec::new() };
        let cur = p.dokter.trim().to_lowercase();
        if cur.is_empty() {
            return Vec::new();
        }
        self.dokters
            .iter()
            .filter(|o| parse::dokter_name(&o.label).to_lowercase().contains(&cur))
            .filter_map(|o| parse::dokter_jam(&o.label).map(|(s, e)| (o, s, e)))
            .collect()
    }

    /// Muat jadwal dokter bila profil/tanggal di form berubah.
    fn refresh_slots(&mut self) {
        let Some((_, p)) = self.profiles.get(self.profile_idx) else { return };
        let Some(d) = parse::parse_date(&self.input) else { return };
        if !self.session_ready {
            return;
        }
        let want = (p.idbagian.clone(), d.format(DATE_FMT).to_string());
        if self.dokters_for.as_ref() == Some(&want) {
            // Profil lain di poli yang sama: daftar sama, cukup sesuaikan jam.
            self.fix_jam();
            return;
        }
        self.dokters.clear();
        self.dokters_loading = true;
        self.dokters_for = Some(want.clone());
        tokio::spawn(flow::load_dokters(self.api.clone(), want.0, want.1, self.tx.clone()));
    }

    /// Pastikan jam terpilih ada di jadwal; kalau tidak, pilih jadwal pertama (atau kosong).
    fn fix_jam(&mut self) {
        let slots = self.my_slots();
        if !slots.iter().any(|(_, s, _)| *s == self.jam) {
            self.jam = slots.first().map(|(_, s, _)| s.clone()).unwrap_or_default();
        }
    }

    fn on_editor_key(&mut self, code: KeyCode) {
        let Some(ed) = self.editor.as_mut() else { return };
        match code {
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
                        let names = self.dokter_names.get(&ed.idbagian).map(Vec::as_slice).unwrap_or(&[]);
                        if let Some(n) = editor::cycle_name(names, &ed.dokter, d) {
                            ed.dokter = n;
                        }
                    }
                    _ => {}
                }
                ed.err = None;
            }
            KeyCode::Backspace => {
                if ed.field == EField::Lahir {
                    parse::date_input_pop(&mut ed.tanggallahir);
                } else if let Some(t) = ed.text_mut() {
                    t.pop();
                }
                ed.err = None;
            }
            KeyCode::Char(c) if ed.accepts(c) => {
                if ed.field == EField::Lahir {
                    parse::date_input_push(&mut ed.tanggallahir, c);
                } else if let Some(t) = ed.text_mut() {
                    t.push(c);
                }
                ed.err = None;
            }
            _ => {}
        }
        self.refresh_names();
    }

    fn save_editor(&mut self) {
        let Some(ed) = self.editor.as_mut() else { return };
        let (name, profile) = match ed.build(&self.profiles) {
            Ok(x) => x,
            Err(e) => {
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
        self.dokters_for = None;
        self.refresh_slots();
    }

    fn change(&mut self, delta: i64) {
        self.input_err = None;
        match self.field {
            Field::Profile => {
                let n = self.profiles.len() as i64;
                self.profile_idx = (self.profile_idx as i64 + delta).rem_euclid(n) as usize;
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

    fn shift_date(&mut self, days: i64) {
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
        if self.dokters_loading {
            self.input_err = Some("Jadwal dokter masih dimuat, tunggu sebentar.".into());
            return;
        }
        if self.my_slots().is_empty() {
            self.input_err = Some(format!(
                "{} tidak praktik pada {} (kuota habis / tidak ada jadwal). Pilih tanggal lain.",
                self.profile().dokter,
                self.input
            ));
            self.field = Field::Date;
            return;
        }
        if self.jam.is_empty() {
            self.input_err = Some("Pilih jam dokter.".into());
            self.field = Field::Jam;
            return;
        }
        self.screen = Screen::Running;
        for st in self.steps.iter_mut().skip(flow::STEP_SESSION + 1) {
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
