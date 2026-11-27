use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::layout::Flex;
use ratatui::widgets::{Block, BorderType, Clear, Paragraph, Row, Table, Wrap};

use super::app::{App, Field, Screen};
use super::editor::EField;
use crate::flow::{self, STEPS, StepStatus};
use crate::parse::{self, DATE_FMT};

pub fn draw(f: &mut Frame, app: &App) {
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(5),
        Constraint::Length(1),
    ])
    .areas(f.area());

    draw_header(f, header, app);
    match app.screen {
        Screen::Form => draw_form(f, body, app),
        Screen::Editor => draw_editor(f, body, app),
        Screen::Running | Screen::Submitting => draw_steps(f, body, app),
        Screen::Confirm => draw_confirm(f, body, app),
        Screen::Result => draw_result(f, body, app),
    }
    let help = match app.screen {
        Screen::Form => "↑/↓ pilih · ←/→ ubah · ketik tanggal (angka) · Enter mulai · n tambah profil · e ubah profil · q/Esc keluar",
        Screen::Editor => "↑/↓ pilih field · ←/→ pilih (poli/dokter/penjamin) · ketik untuk isi · Enter simpan · Esc batal",
        Screen::Running => "Memproses… · Esc batal & kembali ke form",
        Screen::Submitting => "Mengirim… tunggu hasil · Ctrl+C keluar paksa",
        Screen::Confirm if app.ask_submit => "y kirim sekarang · n/Esc batal",
        Screen::Confirm => "Enter kirim pendaftaran (ada konfirmasi) · Esc kembali ke form · q keluar",
        Screen::Result => "↑/↓ scroll · Enter/Esc kembali ke form · q keluar",
    };
    f.render_widget(Paragraph::new(help).dark_gray(), footer);
}

fn draw_header(f: &mut Frame, area: Rect, app: &App) {
    let mut spans = vec![
        Span::styled(" RSU Sebening Kasih ", Style::new().bold().fg(Color::Black).bg(Color::Cyan)),
        Span::raw("  Auto Daftar · profil "),
        Span::styled(app.profile_name().to_string(), Style::new().bold()),
    ];
    if app.dry_run {
        spans.push(Span::raw("  "));
        spans.push(Span::styled(" DRY-RUN ", Style::new().bold().fg(Color::Black).bg(Color::Yellow)));
    }
    let block = Block::bordered().border_type(BorderType::Rounded);
    f.render_widget(Paragraph::new(Line::from(spans)).block(block), area);
}

fn draw_form(f: &mut Frame, area: Rect, app: &App) {
    let [top, rest] = Layout::vertical([Constraint::Length(17), Constraint::Min(0)]).areas(area);
    let p = app.profile();
    let window = match (app.session_ready, app.window) {
        (false, _) => Line::from("Membuka sesi…".yellow()),
        (true, Some((s, e))) => Line::from(vec![
            "Window pendaftaran: ".into(),
            format!("{} s/d {}", s.format(DATE_FMT), e.format(DATE_FMT)).green(),
        ]),
        (true, None) => Line::from("Window pendaftaran tidak terbaca".yellow()),
    };

    let field_line = |field: Field, label: &str, value: String, extra: Line<'static>| {
        let focused = app.field == field;
        let marker = if focused { "▶ " } else { "  " };
        let value_style = if focused {
            Style::new().reversed().bold()
        } else {
            Style::new().bold()
        };
        let mut spans = vec![
            Span::styled(marker.to_string(), Style::new().cyan()),
            Span::styled(format!("{label:<16}"), if focused { Style::new().cyan() } else { Style::new() }),
            Span::styled(format!(" ‹ {value} › "), value_style),
            " ".into(),
        ];
        spans.extend(extra.spans);
        Line::from(spans)
    };

    let hari = parse::parse_date(&app.input).map(flow::hari).unwrap_or("");
    let n_profiles = app.profiles.len();
    let mode = if app.dry_run { "Dry-run (tidak kirim)" } else { "Kirim pendaftaran" };
    let mode_note = if !flow::SIMPAN_ENABLED {
        Line::from("mode simpan dinonaktifkan".yellow())
    } else if app.dry_run {
        Line::from("booking/simpan tidak dipanggil".yellow())
    } else {
        Line::from("tetap ada layar konfirmasi".dark_gray())
    };

    let slots = app.my_slots();
    let (jam_value, jam_note) = if !app.session_ready || app.dokters_loading {
        ("…".to_string(), Line::from("memuat jadwal…".yellow()))
    } else if slots.is_empty() {
        ("-".to_string(), Line::from(format!("{} tidak praktik di tanggal ini", p.dokter).red()))
    } else {
        let i = slots.iter().position(|(_, s, _)| *s == app.jam).unwrap_or(0);
        let (o, s, e) = &slots[i];
        let note = format!("{} · {}/{} jadwal", crate::parse::dokter_name(&o.label), i + 1, slots.len());
        (format!("{s} - {e}"), Line::from(note.dark_gray()))
    };
    let jam_line = field_line(Field::Jam, "Jam dokter", jam_value, jam_note);

    let mut lines = vec![
        window,
        Line::from(""),
        field_line(
            Field::Profile,
            "Profil",
            app.profile_name().to_string(),
            Line::from(format!("({}/{n_profiles})", app.profile_idx + 1).dark_gray()),
        ),
        field_line(Field::Date, "Tgl. Pelayanan", app.input.clone(), Line::from(hari.cyan())),
        jam_line,
    ];
    if let Some(e) = &app.input_err {
        lines.push(Line::from(format!("                  {e}").red()));
    }
    lines.push(field_line(Field::Mode, "Mode", mode.to_string(), mode_note));
    lines.push(Line::from(""));
    lines.push(Line::from("Default profil:".dark_gray()));
    lines.push(Line::from(
        format!(
            "  poli {} · dokter \"{}\" · penjamin {} · key {} · lahir {}",
            p.idbagian,
            p.dokter,
            p.idpenjamin,
            p.key,
            p.tanggallahir
        )
        .dark_gray(),
    ));
    if let Some(n) = &app.notice {
        lines.push(Line::from(""));
        lines.push(Line::from(n.clone().green()));
    }
    let block = Block::bordered().border_type(BorderType::Rounded).title(" Pendaftaran ");
    f.render_widget(Paragraph::new(lines).block(block).wrap(Wrap { trim: false }), top);
    draw_logs(f, rest, app);
}

fn draw_editor(f: &mut Frame, area: Rect, app: &App) {
    let Some(ed) = &app.editor else { return };
    let [top, rest] = Layout::vertical([Constraint::Length(16), Constraint::Min(0)]).areas(area);

    let label_of = |opts: &[crate::parse::Opt], v: &str| {
        opts.iter()
            .find(|o| o.value == v)
            .map(|o| o.label.clone())
            .unwrap_or_else(|| if v.is_empty() { "-".into() } else { format!("[{v}]") })
    };
    let names = app.dokter_names.get(&ed.idbagian);
    let dokter_hint = if ed.idbagian.is_empty() {
        "pilih poli dulu".to_string()
    } else if !app.session_ready || app.names_loading.contains(&ed.idbagian) {
        "mengumpulkan daftar dokter seminggu…".to_string()
    } else {
        match names {
            Some(v) if v.is_empty() => "tidak ada dokter praktik dalam seminggu ini".to_string(),
            Some(v) => {
                let cur = ed.dokter.trim().to_lowercase();
                match v.iter().position(|x| !cur.is_empty() && x.to_lowercase().contains(&cur)) {
                    Some(k) => format!("{}/{} · ←/→ pilih", k + 1, v.len()),
                    None => format!("{} dokter seminggu ini · ←/→ pilih", v.len()),
                }
            }
            None => String::new(),
        }
    };
    let mut lines = Vec::new();
    if let Some(n) = &app.notice {
        lines.push(Line::from(n.clone().yellow()));
        lines.push(Line::from(""));
    }
    for field in EField::ALL {
        let focused = ed.field == field;
        let (value, hint) = match field {
            EField::Name => (ed.name.clone(), String::new()),
            EField::Poli => (
                label_of(&app.polis, &ed.idbagian),
                if app.polis.is_empty() { "memuat daftar…".into() } else { String::new() },
            ),
            EField::Dokter => (
                if ed.dokter.is_empty() { "-".into() } else { ed.dokter.clone() },
                dokter_hint.clone(),
            ),
            EField::Penjamin => (label_of(&app.penjamins, &ed.idpenjamin), String::new()),
            EField::Key => (ed.key.clone(), String::new()),
            EField::Lahir => (
                ed.tanggallahir.clone(),
                "ketik angka saja, mis. 01011970".into(),
            ),
            EField::Telp => (ed.notelp.clone(), "kosong = pakai data RS".into()),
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
            Span::styled(format!("  {hint}"), Style::new().dark_gray()),
        ]));
    }
    if let Some(e) = &ed.err {
        lines.push(Line::from(""));
        lines.push(Line::from(e.clone().red()));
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
                StepStatus::Pending => ("·", Style::new().dark_gray(), String::new()),
                StepStatus::Running => ("…", Style::new().yellow(), String::new()),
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
        lines.push(Line::from(" … Mengirim pendaftaran".yellow()));
    }
    let block = Block::bordered().border_type(BorderType::Rounded).title(" Proses ");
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
        .map(|l| Line::from(l.clone().dark_gray()))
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
        " Konfirmasi Pendaftaran (DRY-RUN: tidak akan dikirim) "
    } else {
        " Konfirmasi Pendaftaran "
    };
    let border = if app.dry_run { Color::Yellow } else { Color::Green };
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
    let mut lines = vec![
        Line::from("Yakin kirim pendaftaran ini?".bold()),
        Line::from(""),
        Line::from(format!("{} · {}", get("Nama Pasien"), get("Tgl. Pelayanan"))),
        Line::from(get("Dokter")),
        Line::from(""),
    ];
    if app.dry_run || !flow::SIMPAN_ENABLED {
        lines.push(Line::from("(DRY-RUN: tidak ada data yang benar-benar dikirim)".yellow()));
        lines.push(Line::from(""));
    }
    lines.push(Line::from(vec![
        Span::styled(" y ", Style::new().bold().fg(Color::Black).bg(Color::Green)),
        " kirim    ".into(),
        Span::styled(" n ", Style::new().bold().fg(Color::Black).bg(Color::Red)),
        " batal".into(),
    ]));

    let w = 70.min(area.width);
    let h = (lines.len() as u16 + 2).min(area.height);
    let [v] = Layout::vertical([Constraint::Length(h)]).flex(Flex::Center).areas(area);
    let [popup] = Layout::horizontal([Constraint::Length(w)]).flex(Flex::Center).areas(v);
    f.render_widget(Clear, popup);
    let block = Block::bordered()
        .border_type(BorderType::Double)
        .border_style(Style::new().fg(Color::Yellow))
        .title(" Konfirmasi Kirim ");
    f.render_widget(
        Paragraph::new(lines).block(block).wrap(Wrap { trim: true }).alignment(ratatui::layout::Alignment::Center),
        popup,
    );
}

fn draw_result(f: &mut Frame, area: Rect, app: &App) {
    let Some((ok, text)) = &app.result else { return };
    let [top, rest] =
        Layout::vertical([Constraint::Length(STEPS.len() as u16 + 2), Constraint::Min(3)]).areas(area);
    let block = Block::bordered().border_type(BorderType::Rounded).title(" Proses ");
    f.render_widget(Paragraph::new(step_lines(app)).block(block), top);

    let (title, color) = if *ok { (" Hasil ", Color::Green) } else { (" Gagal ", Color::Red) };
    let mut lines: Vec<Line> = text.lines().map(|l| Line::from(l.to_string())).collect();
    if !app.logs.is_empty() {
        lines.push(Line::from(""));
        lines.extend(app.logs.iter().map(|l| Line::from(l.clone().dark_gray())));
    }
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(color))
        .title(title);
    f.render_widget(
        Paragraph::new(lines).block(block).wrap(Wrap { trim: false }).scroll((app.scroll, 0)),
        rest,
    );
}
