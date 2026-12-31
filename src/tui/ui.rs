use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::layout::Flex;
use ratatui::widgets::{Block, BorderType, Clear, Paragraph, Row, Table, Wrap};

use super::app::{App, Field, Jadwal, Screen};
use super::editor::EField;
use crate::flow::{self, STEPS, StepStatus};
use crate::parse::{self, DATE_FMT};
use crate::qr;

/// Nama aplikasi yang tampil di layar.
const APP: &str = "Daftar Kasih";
const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const MIN_W: u16 = 60;
const MIN_H: u16 = 18;

/// Teks sekunder. DIM mengikuti warna tema, tidak seperti abu-abu gelap yang di sebagian
/// tema terminal nyaris tak terbaca.
const REDUP: Style = Style::new().add_modifier(Modifier::DIM);

fn spinner(app: &App) -> &'static str {
    SPINNER[app.tick % SPINNER.len()]
}

pub fn draw(f: &mut Frame, app: &App) {
    let area = f.area();
    if area.width < MIN_W || area.height < MIN_H {
        let msg = format!(
            "Jendela terminal terlalu kecil ({}x{}).\nPerbesar minimal {MIN_W}x{MIN_H}, disarankan 80x24.",
            area.width, area.height
        );
        f.render_widget(Paragraph::new(msg).wrap(Wrap { trim: true }), area);
        return;
    }
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(5),
        Constraint::Length(1),
    ])
    .areas(area);

    draw_header(f, header, app);
    match app.screen {
        Screen::Form => draw_form(f, body, app),
        Screen::Editor => draw_editor(f, body, app),
        Screen::Running | Screen::Submitting => draw_steps(f, body, app),
        Screen::Confirm => draw_confirm(f, body, app),
        Screen::Result => draw_result(f, body, app),
    }
    let mut spans = Vec::new();
    for (k, v) in help(app) {
        spans.push(Span::styled(format!(" {k}"), Style::new().bold().cyan()));
        spans.push(Span::raw(format!(" {v} ")));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), footer);
}

/// Tombol yang berlaku saat ini, mengikuti layar dan field aktif. Harus muat 80 kolom.
fn help(app: &App) -> Vec<(&'static str, &'static str)> {
    match app.screen {
        Screen::Form => {
            let ubah = match app.field {
                Field::Date => ("←→/angka", "tanggal"),
                Field::Profile => ("←→", "ganti profil"),
                Field::Jam => ("←→", "pilih jam"),
                Field::Mode => ("←→", "ubah mode"),
            };
            vec![("↑↓", "pindah"), ubah, ("Enter", "lanjut"), ("n", "baru"), ("e", "edit"), ("r", "refresh"), ("q", "keluar")]
        }
        Screen::Editor => {
            let isi = match app.editor.as_ref().map(|e| e.field.is_text()) {
                Some(true) => ("ketik", "untuk mengisi"),
                _ => ("←→/huruf", "pilih"),
            };
            vec![("↑↓", "pindah"), isi, ("Enter", "simpan"), ("Esc", "batal")]
        }
        Screen::Running => vec![("Esc", "batal & kembali")],
        Screen::Submitting => vec![("", "Jangan ditutup, menunggu jawaban server RS…")],
        Screen::Confirm if app.ask_submit => vec![("y", "ya, sudah benar"), ("n", "ubah tanggal/jam"), ("Esc", "kembali")],
        Screen::Confirm if app.dry_run => vec![("Enter", "lanjut"), ("Esc", "kembali"), ("q", "keluar")],
        Screen::Confirm => vec![("Enter", "kirim ke RS"), ("Esc", "kembali"), ("q", "keluar")],
        Screen::Result => {
            let mut v = Vec::new();
            if app.can_retry {
                v.push(("r", "coba lagi"));
            }
            if app.pdf.is_some() {
                v.push(("o", "buka PDF"));
            }
            v.extend([("↑↓", "gulir"), ("Enter", "kembali ke form"), ("q", "keluar")]);
            v
        }
    }
}

fn draw_header(f: &mut Frame, area: Rect, app: &App) {
    let mode = if app.dry_run {
        Span::styled(" UJI COBA ", Style::new().bold().fg(Color::Black).bg(Color::Yellow))
    } else {
        Span::styled(" KIRIM ASLI ", Style::new().bold().fg(Color::White).bg(Color::Red))
    };
    let spans = vec![
        Span::styled(format!(" {APP} "), Style::new().bold().fg(Color::Black).bg(Color::Cyan)),
        Span::raw("  RSU Sebening Kasih · "),
        Span::styled(app.profile_name().to_string(), Style::new().bold()),
        Span::raw("  "),
        mode,
    ];
    let block = Block::bordered().border_type(BorderType::Rounded);
    f.render_widget(Paragraph::new(Line::from(spans)).block(block), area);
}

fn label_of(opts: &[parse::Opt], v: &str) -> String {
    match opts.iter().find(|o| o.value == v) {
        Some(o) => o.label.clone(),
        None if v.is_empty() => "-".into(),
        None => format!("[{v}]"),
    }
}

fn draw_form(f: &mut Frame, area: Rect, app: &App) {
    let [top, rest] = Layout::vertical([Constraint::Length(17), Constraint::Min(0)]).areas(area);
    let p = app.profile();

    let field_line = |field: Field, label: &str, value: String, extra: Span<'static>| {
        let focused = app.field == field;
        let (marker, lstyle, vstyle) = if focused {
            ("▶ ", Style::new().cyan().bold(), Style::new().reversed().bold())
        } else {
            ("  ", Style::new(), Style::new().bold())
        };
        Line::from(vec![
            Span::styled(marker, lstyle),
            Span::styled(format!("{label:<14}"), lstyle),
            Span::styled(format!(" ‹ {value} › "), vstyle),
            Span::raw(" "),
            extra,
        ])
    };

    let slots = app.my_slots();
    let memuat = !app.session_ready || matches!(app.jadwal_on(&app.input), Some(Jadwal::Memuat));
    let (jam, jam_note) = if memuat {
        (spinner(app).to_string(), "memuat jadwal…".yellow())
    } else if matches!(app.jadwal_on(&app.input), Some(Jadwal::Gagal)) {
        ("?".into(), "jadwal gagal dimuat, tekan r".red())
    } else if parse::parse_date(&app.input).is_none() {
        ("-".into(), "lengkapi tanggal dulu".yellow())
    } else if slots.is_empty() {
        ("-".into(), "dokter tidak praktik".red())
    } else {
        let i = slots.iter().position(|(_, s, _)| *s == app.jam).unwrap_or(0);
        let (_, s, e) = &slots[i];
        let note = if slots.len() > 1 { format!("{} dari {} jam praktik", i + 1, slots.len()) } else { String::new() };
        (format!("{s} - {e}"), Span::styled(note, REDUP))
    };
    let (mode, mode_note) = if !flow::SIMPAN_ENABLED {
        ("Uji coba", "pengiriman dinonaktifkan".yellow())
    } else if app.dry_run {
        ("Uji coba", "tidak ada yang dikirim ke RS".yellow())
    } else {
        ("Kirim ke RS", "pendaftaran sungguhan, dikonfirmasi dulu".red().bold())
    };

    let mut lines = vec![
        match (app.session_ready, app.window) {
            (false, _) => Line::from(format!("{} Menghubungi server RS…", spinner(app)).yellow()),
            (true, Some((s, e))) => Line::from(format!(
                "Pendaftaran dibuka untuk {} s/d {}",
                s.format(DATE_FMT),
                e.format(DATE_FMT)
            )),
            (true, None) => Line::from("Rentang tanggal pendaftaran tidak terbaca".yellow()),
        },
        Line::from(""),
        field_line(
            Field::Profile,
            "Profil",
            app.profile_name().to_string(),
            Span::styled(format!("{} dari {}", app.profile_idx + 1, app.profiles.len()), REDUP),
        ),
        Line::styled(
            format!("  {:<14}   {} · {}", "", label_of(&app.polis, &p.idbagian), label_of(&app.penjamins, &p.idpenjamin)),
            REDUP,
        ),
        field_line(
            Field::Date,
            "Tanggal",
            app.input.clone(),
            parse::parse_date(&app.input).map(flow::hari).unwrap_or("").cyan(),
        ),
        field_line(Field::Jam, "Jam praktik", jam, jam_note),
        field_line(Field::Mode, "Mode", mode.to_string(), mode_note),
        Line::from(""),
    ];
    lines.extend(week_lines(app, top.width.saturating_sub(2)));
    lines.push(Line::from(""));
    if let Some(e) = &app.input_err {
        lines.push(Line::from(format!("! {e}").red().bold()));
    } else if let Some(n) = &app.notice {
        lines.push(Line::from(n.clone().green()));
    } else {
        lines.extend(app.kabar.iter().map(|k| Line::from(format!("! {k}").yellow().bold())));
    }
    let block = Block::bordered().border_type(BorderType::Rounded).title(" Pendaftaran ");
    f.render_widget(Paragraph::new(lines).block(block).wrap(Wrap { trim: false }), top);
    draw_logs(f, rest, app);
}

/// Jadwal dokter profil selama window: satu kolom per tanggal, tanggal terpilih disorot.
fn week_lines(app: &App, width: u16) -> Vec<Line<'static>> {
    let dates = app.window_dates();
    let w = (width.saturating_sub(2) as usize / dates.len().max(1)).min(10);
    if !app.session_ready || w < 7 {
        return Vec::new();
    }
    let mut dokter = app.profile().dokter.clone();
    let (mut hari, mut jam) = (vec![Span::raw("  ")], vec![Span::raw("  ")]);
    for tgl in &dates {
        let Some(d) = parse::parse_date(tgl) else { continue };
        let slots = app.slots_on(tgl);
        if let Some((o, ..)) = slots.first() {
            dokter = parse::dokter_name(&o.label);
        }
        let (isi, mut style) = match (app.jadwal_on(tgl), slots.as_slice()) {
            (Some(Jadwal::Gagal), _) => ("gagal".to_string(), Style::new().red()),
            (None | Some(Jadwal::Memuat), _) => (spinner(app).to_string(), Style::new().yellow()),
            (_, []) => ("-".to_string(), REDUP),
            (_, [(_, s, _)]) => (s.clone(), Style::new().green().bold()),
            (_, [(_, s, _), lain @ ..]) => (format!("{s}+{}", lain.len()), Style::new().green().bold()),
        };
        if *tgl == app.input {
            style = style.remove_modifier(Modifier::DIM).add_modifier(Modifier::REVERSED);
        }
        let nama: String = flow::hari(d).chars().take(3).collect();
        hari.push(Span::styled(format!("{:^w$}", format!("{nama} {}", d.format("%d"))), style));
        jam.push(Span::styled(format!("{isi:^w$}"), style));
    }
    vec![Line::from(vec!["Jadwal ".into(), dokter.bold()]), Line::from(hari), Line::from(jam)]
}

fn draw_editor(f: &mut Frame, area: Rect, app: &App) {
    let Some(ed) = &app.editor else { return };
    let [top, rest] = Layout::vertical([Constraint::Length(16), Constraint::Min(0)]).areas(area);

    let (names, memuat) = app.dokter_names(&ed.idbagian);
    let dokter_hint = if ed.idbagian.is_empty() {
        "pilih poli dulu".to_string()
    } else if memuat {
        format!("{} memuat dokter…", spinner(app))
    } else if names.is_empty() {
        "tidak ada dokter praktik pekan ini".to_string()
    } else {
        let cur = ed.dokter.trim().to_lowercase();
        match names.iter().position(|x| !cur.is_empty() && x.to_lowercase().contains(&cur)) {
            Some(k) => format!("{} dari {}", k + 1, names.len()),
            None => format!("{} dokter pekan ini", names.len()),
        }
    };
    // Panjang nomor cukup untuk memberi tahu jenisnya selagi diketik.
    let key_hint = match ed.key.len() {
        0 => "13 digit BPJS, 16 digit NIK, atau No. RM".to_string(),
        13 => "✓ 13 digit, No. BPJS".into(),
        16 => "✓ 16 digit, NIK".into(),
        n if n < 10 => format!("{n} digit, dianggap No. RM"),
        n => format!("{n} digit (BPJS 13, NIK 16)"),
    };
    let lahir_hint = match (ed.tanggallahir.len(), parse::parse_date(&ed.tanggallahir)) {
        (10, None) => "tanggal tidak valid".to_string(),
        (10, Some(_)) => "✓".into(),
        _ => "ketik angkanya saja, mis. 01011970".into(),
    };
    let mut lines = Vec::new();
    if let Some(n) = &app.notice {
        lines.push(Line::from(n.clone().yellow()));
        lines.push(Line::from(""));
    }
    for field in EField::ALL {
        let focused = ed.field == field;
        let (value, hint) = match field {
            EField::Name => (ed.name.clone(), "huruf, angka, - atau _".into()),
            EField::Poli => (
                label_of(&app.polis, &ed.idbagian),
                if app.polis.is_empty() { "memuat daftar…".into() } else { String::new() },
            ),
            EField::Dokter => (
                if ed.dokter.is_empty() { "-".into() } else { ed.dokter.clone() },
                dokter_hint.clone(),
            ),
            EField::Penjamin => (label_of(&app.penjamins, &ed.idpenjamin), String::new()),
            EField::Key => (ed.key.clone(), key_hint.clone()),
            EField::Lahir => (ed.tanggallahir.clone(), lahir_hint.clone()),
            EField::Telp => (ed.notelp.clone(), "boleh kosong, dipakai data RS".into()),
        };
        let shown = if field.is_text() {
            format!(" {value}{} ", if focused { "▏" } else { "" })
        } else {
            format!(" ‹ {value} › ")
        };
        let vstyle = if focused { Style::new().reversed().bold() } else { Style::new().bold() };
        lines.push(Line::from(vec![
            Span::styled(if focused { "▶ " } else { "  " }, Style::new().cyan()),
            Span::styled(
                format!("{:<17}", field.label()),
                if focused { Style::new().cyan() } else { Style::new() },
            ),
            Span::styled(shown, vstyle),
            Span::styled(format!("  {hint}"), REDUP),
        ]));
    }
    if let Some(e) = &ed.err {
        lines.push(Line::from(""));
        lines.push(Line::from(format!("! {e}").yellow().bold()));
    }
    let title = match &ed.original {
        Some(n) => format!(" Ubah profil '{n}' "),
        None => " Tambah profil ".to_string(),
    };
    let block = Block::bordered().border_type(BorderType::Rounded).title(title);
    f.render_widget(Paragraph::new(lines).block(block).wrap(Wrap { trim: false }), top);
    draw_logs(f, rest, app);
}

fn step_lines(app: &App) -> Vec<Line<'static>> {
    STEPS
        .iter()
        .zip(&app.steps)
        .map(|(name, st)| {
            let (icon, style, detail) = match st {
                StepStatus::Pending => ("·", REDUP, String::new()),
                StepStatus::Running(d) => (spinner(app), Style::new().yellow(), d.clone()),
                StepStatus::Ok(d) => ("✓", Style::new().green(), d.clone()),
                StepStatus::Fail => ("✗", Style::new().red(), String::new()),
            };
            Line::from(vec![
                Span::styled(format!(" {icon} "), style.add_modifier(Modifier::BOLD)),
                Span::styled(format!("{name:<22}"), style),
                Span::raw(detail),
            ])
        })
        .collect()
}

fn draw_steps(f: &mut Frame, area: Rect, app: &App) {
    let [top, rest] =
        Layout::vertical([Constraint::Length(STEPS.len() as u16 + 3), Constraint::Min(0)]).areas(area);
    let mut lines = step_lines(app);
    if app.screen == Screen::Submitting {
        lines.push(Line::from(format!(" {} Mengirim pendaftaran ke RS", spinner(app)).yellow()));
    }
    let detik = app.run_started.map_or(0, |t| t.elapsed().as_secs());
    let block =
        Block::bordered().border_type(BorderType::Rounded).title(format!(" Proses · {detik} detik "));
    f.render_widget(Paragraph::new(lines).block(block), top);
    draw_logs(f, rest, app);
}

fn draw_logs(f: &mut Frame, area: Rect, app: &App) {
    if app.logs.is_empty() || area.height < 3 {
        return;
    }
    let max = area.height.saturating_sub(2) as usize;
    let lines: Vec<Line> = app
        .logs
        .iter()
        .rev()
        .take(max)
        .rev()
        .map(|l| Line::styled(l.clone(), REDUP))
        .collect();
    let block = Block::bordered().border_type(BorderType::Rounded).title(" Log ");
    f.render_widget(Paragraph::new(lines).block(block).wrap(Wrap { trim: true }), area);
}

fn draw_confirm(f: &mut Frame, area: Rect, app: &App) {
    let Some(p) = &app.prepared else { return };
    let rows = p.summary.iter().map(|(k, v)| {
        Row::new(vec![Line::from(k.bold()), Line::from(v.clone())])
    });
    let title = if app.dry_run {
        " Periksa Data (uji coba, tidak akan dikirim) "
    } else {
        " Periksa Data Sebelum Dikirim ke RS "
    };
    let border = if app.dry_run { Color::Yellow } else { Color::Red };
    let table = Table::new(rows, [Constraint::Length(16), Constraint::Min(10)])
        .column_spacing(2)
        .block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(Style::new().fg(border))
                .title(title),
        );
    let [t, rest] = Layout::vertical([
        Constraint::Length(p.summary.len() as u16 + 2),
        Constraint::Min(0),
    ])
    .areas(area);
    f.render_widget(table, t);
    draw_logs(f, rest, app);
    if app.ask_submit {
        draw_submit_prompt(f, area, app);
    }
}

fn draw_submit_prompt(f: &mut Frame, area: Rect, app: &App) {
    let get = |k: &str| {
        app.prepared
            .as_ref()
            .and_then(|p| p.summary.iter().find(|(l, _)| *l == k))
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    // Tanggal dan jam paling menonjol: di sinilah salah pencet paling merugikan.
    let warna = if app.dry_run { Color::Yellow } else { Color::Red };
    let tgl = app.prepared.as_ref().and_then(|p| p.payload.iter().find(|(k, _)| k == "tglreg"));
    let tanggal = tgl
        .and_then(|(_, v)| parse::parse_date(v))
        .map_or_else(|| get("Tgl. Pelayanan"), flow::tanggal_panjang);
    let dokter = get("Dokter");
    let jam = parse::dokter_jam(&dokter).map_or("-".into(), |(a, b)| format!("{a} - {b}"));
    let besar = Style::new().bold().fg(Color::Black).bg(Color::Cyan);
    let mut lines = vec![
        Line::from("Tanggal dan jam sudah benar?".bold()),
        Line::from(""),
        Line::styled(format!("  {tanggal}  "), besar),
        Line::styled(format!("  Jam {jam}  "), besar),
        Line::from(""),
        Line::from(format!("{} · {}", get("Nama Pasien"), get("Poli Tujuan"))),
        Line::from(parse::dokter_name(&dokter)),
        Line::from(""),
    ];
    if let Some(p) = &app.pernah {
        let hasil = p.hasil;
        lines.push(Line::from(
            format!("! Data ini sudah pernah dikirim ({}), {hasil}. Kirim lagi bisa jadi dobel.", p.waktu).yellow().bold(),
        ));
        lines.push(Line::from(""));
    }
    lines.push(Line::from(if app.dry_run {
        "Uji coba: tidak ada yang dikirim ke RS.".yellow()
    } else {
        "Pendaftaran sungguhan. Aplikasi ini tidak bisa membatalkannya.".red()
    }));
    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        Span::styled(" y ", Style::new().bold().fg(Color::Black).bg(Color::Green)),
        Span::raw(if app.dry_run { " ya, lanjut    " } else { " ya, kirim    " }),
        Span::styled(" n ", Style::new().bold().fg(Color::Black).bg(Color::Red)),
        " ubah tanggal/jam".into(),
    ]));

    let w = 70.min(area.width);
    let h = (lines.len() as u16 + 2 + u16::from(app.pernah.is_some())).min(area.height);
    let [v] = Layout::vertical([Constraint::Length(h)]).flex(Flex::Center).areas(area);
    let [popup] = Layout::horizontal([Constraint::Length(w)]).flex(Flex::Center).areas(v);
    f.render_widget(Clear, popup);
    let block = Block::bordered()
        .border_type(BorderType::Double)
        .border_style(Style::new().fg(warna))
        .title(if app.dry_run { " Konfirmasi Uji Coba " } else { " Konfirmasi Kirim ke RS " });
    f.render_widget(
        Paragraph::new(lines).block(block).wrap(Wrap { trim: true }).alignment(ratatui::layout::Alignment::Center),
        popup,
    );
}

fn draw_result(f: &mut Frame, area: Rect, app: &App) {
    let Some((ok, text)) = &app.result else { return };
    // Panel proses hanya berguna saat gagal; saat sukses ruangnya dipakai QR (80x24).
    let steps_h = if *ok { 0 } else { STEPS.len() as u16 + 2 };
    let [top, rest] = Layout::vertical([Constraint::Length(steps_h), Constraint::Min(3)]).areas(area);
    let block = Block::bordered().border_type(BorderType::Rounded).title(" Proses ");
    f.render_widget(Paragraph::new(step_lines(app)).block(block), top);

    let (title, color) = match (*ok, app.dry_run) {
        (true, true) => (" Hasil Uji Coba ", Color::Yellow),
        (true, false) => (" Hasil ", Color::Green),
        (false, _) => (" Gagal ", Color::Red),
    };
    let mut lines: Vec<Line> = text
        .lines()
        .map(|l| {
            if qr::is_qr_line(l) {
                Line::styled(l.to_string(), Style::new().fg(Color::Rgb(255, 255, 255)).bg(Color::Rgb(0, 0, 0)))
            } else {
                Line::from(l.to_string())
            }
        })
        .collect();
    if !app.logs.is_empty() {
        lines.push(Line::from(""));
        lines.extend(app.logs.iter().map(|l| Line::styled(l.clone(), REDUP)));
    }
    // Tinggi setelah dibungkus (perkiraan ke atas), untuk membatasi scroll.
    let lebar = rest.width.saturating_sub(2).max(1) as usize;
    let tinggi: usize = lines.iter().map(|l| l.width().div_ceil(lebar).max(1)).sum();
    let max = (tinggi as u16).saturating_sub(rest.height.saturating_sub(2));
    app.max_scroll.set(max);
    let scroll = app.scroll.min(max);
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(color))
        .title(title);
    if let Some(n) = &app.notice {
        block = block.title_bottom(format!(" {n} "));
    } else if scroll < max {
        block = block.title_bottom(" ↓ masih ada di bawah ");
    }
    f.render_widget(
        Paragraph::new(lines).block(block).wrap(Wrap { trim: false }).scroll((scroll, 0)),
        rest,
    );
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use chrono::NaiveDate;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::*;
    use crate::api::Api;
    use crate::config::{Profile, Retry};
    use crate::flow::{Event, Prepared};
    use crate::journal::Journal;
    use crate::parse::Opt;

    /// App dengan window 01–07 Januari 2027; server menunjuk ke port mati di localhost.
    fn app() -> App {
        let p = Profile {
            idbagian: "62".into(),
            dokter: "Contoh".into(),
            idpenjamin: "2".into(),
            key: "0001234567890".into(),
            tanggallahir: "01-01-1970".into(),
            notelp: None,
        };
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let api = Api::new("http://127.0.0.1:1").unwrap();
        let journal = Journal::new(std::env::temp_dir().join(format!("sk-ui-{}", std::process::id())));
        let mut a =
            App::new(api, journal, vec![("ibu".into(), p)], 0, Retry::default(), PathBuf::from("x.toml"), tx);
        let d = |n| NaiveDate::from_ymd_opt(2027, 1, n).unwrap();
        a.on_event(Event::Session(Some((d(1), d(7)))));
        a
    }

    fn jadwal(a: &mut App, hari: u32, jam: &[&str]) {
        let list = jam
            .iter()
            .map(|j| Opt { value: "1".into(), label: format!("dr. Dokter Contoh, Sp.PD ({j}:00 - 21:00:00)") })
            .collect();
        a.on_event(Event::Dokters { idbagian: "62".into(), tglreg: format!("{hari:02}-01-2027"), list: Some(list) });
    }

    fn press(a: &mut App, c: KeyCode) {
        a.on_key(KeyEvent::new(c, KeyModifiers::NONE));
    }

    fn screen(a: &App, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| draw(f, a)).unwrap();
        t.backend().to_string()
    }

    #[tokio::test]
    async fn picks_nearest_practice_day_and_arrows_skip_empty_days() {
        let mut a = app();
        for h in [7, 6, 5, 3, 2] {
            jadwal(&mut a, h, &[]);
        }
        jadwal(&mut a, 4, &["18:30"]);
        assert_ne!(a.input, "04-01-2027", "tanggal 1 belum dimuat");
        jadwal(&mut a, 1, &[]);
        assert_eq!((a.input.as_str(), a.jam.as_str()), ("04-01-2027", "18:30"));
        jadwal(&mut a, 6, &["16:50", "19:00"]);
        press(&mut a, KeyCode::Right);
        assert_eq!((a.input.as_str(), a.jam.as_str()), ("06-01-2027", "16:50"));
        press(&mut a, KeyCode::Right);
        assert_eq!(a.input, "06-01-2027");
        press(&mut a, KeyCode::Left);
        assert_eq!(a.input, "04-01-2027");
        let s = screen(&a, 80, 24);
        assert!(s.contains("Sen 04") && s.contains("16:50+1") && s.contains("UJI COBA"), "{s}");
    }

    #[tokio::test]
    async fn manual_date_is_not_overridden() {
        let mut a = app();
        press(&mut a, KeyCode::Backspace);
        press(&mut a, KeyCode::Char('7'));
        let dipilih = a.input.clone();
        for h in 1..=7 {
            jadwal(&mut a, h, &["18:30"]);
        }
        assert_eq!(a.input, dipilih);
    }

    #[tokio::test]
    async fn only_y_sends_and_esc_never_quits() {
        let mut a = app();
        a.prepared = Some(Prepared {
            summary: vec![("Dokter", "dr. A (18:30:00 - 21:00:00)".into())],
            payload: vec![("tglreg".into(), "04-01-2027".into())],
            ..Default::default()
        });
        a.screen = Screen::Confirm;
        a.dry_run = false;
        press(&mut a, KeyCode::Enter);
        assert!(a.ask_submit && a.screen == Screen::Confirm);
        let s = screen(&a, 80, 24);
        assert!(s.contains("KIRIM ASLI") && s.contains("Tanggal dan jam sudah benar?"), "{s}");
        assert!(s.contains("Senin, 4 Januari 2027") && s.contains("Jam 18:30 - 21:00"), "{s}");
        press(&mut a, KeyCode::Enter); // Enter dobel tidak boleh mengirim
        assert!(a.ask_submit && a.screen == Screen::Confirm);
        for _ in 0..4 {
            press(&mut a, KeyCode::Esc);
        }
        assert!(a.screen == Screen::Form && !a.quit);

        a.prepared = Some(Prepared { summary: vec![], payload: vec![], ..Default::default() });
        a.screen = Screen::Confirm;
        a.dry_run = true;
        press(&mut a, KeyCode::Enter);
        assert!(a.ask_submit && screen(&a, 80, 24).contains("tidak ada yang dikirim"));
        a.field = Field::Mode;
        press(&mut a, KeyCode::Char('n'));
        assert!(a.screen == Screen::Form && a.field == Field::Date);

        a.prepared = Some(Prepared::default());
        a.screen = Screen::Confirm;
        press(&mut a, KeyCode::Enter);
        press(&mut a, KeyCode::Char('y'));
        assert!(a.screen == Screen::Submitting);
    }

    #[tokio::test]
    async fn crash_and_ctrl_c_while_sending_are_handled() {
        let mut a = app();
        a.screen = Screen::Submitting;
        a.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(!a.quit && screen(&a, 80, 24).contains("sekali lagi"));
        a.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(a.quit);
        a.proses_terputus();
        assert!(a.screen == Screen::Result && !a.can_retry);
        a.proses_terputus(); // tidak menimpa hasil
        a.screen = Screen::Running;
        a.proses_terputus();
        assert!(a.can_retry);
    }

    #[tokio::test]
    async fn popup_warns_about_repeat() {
        let mut a = app();
        a.prepared = Some(Prepared::default());
        a.screen = Screen::Confirm;
        a.dry_run = false;
        a.ask_submit = true;
        a.pernah = Some(crate::journal::PernahKirim { waktu: "2027-01-01_080000.000".into(), hasil: "hasilnya tidak jelas" });
        let s = screen(&a, 80, 24);
        assert!(s.contains("sudah pernah dikirim") && s.contains("ya, kirim"), "{s}");
    }

    #[tokio::test]
    async fn retry_offered_only_before_sending() {
        let mut a = app();
        a.screen = Screen::Running;
        a.on_event(Event::Failed("x".into()));
        assert!(screen(&a, 80, 24).contains("coba lagi"));
        for h in 1..=7 {
            jadwal(&mut a, h, &["18:30"]);
        }
        a.jam = "18:30".into();
        press(&mut a, KeyCode::Char('r'));
        assert!(a.screen == Screen::Running && a.jam == "18:30", "jam hilang saat coba lagi");
        a.screen = Screen::Submitting;
        a.on_event(Event::Done { ok: false, text: "y".into(), pdf: None });
        assert!(!screen(&a, 80, 24).contains("coba lagi"));
        press(&mut a, KeyCode::Char('r'));
        assert!(a.screen == Screen::Result);
    }

    #[tokio::test]
    async fn result_fits_qr_and_scroll_stops_at_end() {
        let mut a = app();
        a.screen = Screen::Submitting;
        let qr = crate::qr::render("@ABCDEF").unwrap();
        let text = format!("BERHASIL\nKartu PDF: logs/x.pdf\n{qr}\n\nsatu\ndua\ntiga\nakhir");
        a.on_event(Event::Done { ok: true, text, pdf: Some("logs/x.pdf".into()) });
        let s = screen(&a, 80, 24);
        assert_eq!(s.lines().filter(|l| l.contains("████")).count(), 15, "{s}");
        assert!(s.contains("buka PDF") && s.contains("masih ada di bawah"), "{s}");
        for _ in 0..50 {
            press(&mut a, KeyCode::Down);
        }
        let s = screen(&a, 80, 24);
        assert!(s.contains("akhir") && s.contains("tiga") && !s.contains("masih ada"), "{s}");
        press(&mut a, KeyCode::Up);
        assert_eq!(a.scroll, a.max_scroll.get() - 1);
    }

    #[tokio::test]
    async fn editor_enter_goes_to_missing_field_and_esc_guards_changes() {
        let mut a = app();
        press(&mut a, KeyCode::Char('n'));
        press(&mut a, KeyCode::Char('x'));
        press(&mut a, KeyCode::Enter);
        assert_eq!(a.editor.as_ref().unwrap().field, EField::Poli);
        a.polis = ["ANAK", "BEDAH", "MATA"].map(|l| Opt { value: l.into(), label: l.into() }).to_vec();
        press(&mut a, KeyCode::Char('m'));
        assert_eq!(a.editor.as_ref().unwrap().idbagian, "MATA");
        press(&mut a, KeyCode::Esc);
        assert!(screen(&a, 80, 24).contains("belum disimpan"));
        press(&mut a, KeyCode::Esc);
        assert!(a.screen == Screen::Form);
    }

    #[tokio::test]
    async fn footer_fits_80_columns_and_small_terminal_is_safe() {
        let mut a = app();
        press(&mut a, KeyCode::Char('n'));
        a.can_retry = true;
        a.pdf = Some("x".into());
        a.prepared = Some(Prepared { summary: vec![], payload: vec![], ..Default::default() });
        a.result = Some((true, "x".into()));
        for sc in [Screen::Form, Screen::Editor, Screen::Running, Screen::Submitting, Screen::Confirm, Screen::Result] {
            a.screen = sc;
            for field in Field::ALL {
                a.field = field;
                for dry in [true, false] {
                    a.dry_run = dry;
                    let w: usize = help(&a)
                        .iter()
                        .map(|(k, v)| Span::raw(format!(" {k} {v} ")).width())
                        .sum();
                    assert!(w <= 80, "{sc:?} {field:?}: {w}");
                    for (w, h) in [(1, 1), (20, 5), (60, 18), (80, 24), (200, 60)] {
                        screen(&a, w, h);
                    }
                }
            }
        }
        assert!(screen(&a, 40, 10).contains("terlalu kecil"));
    }
}
