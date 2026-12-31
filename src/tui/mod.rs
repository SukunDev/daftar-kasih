mod app;
mod editor;
mod ui;

use std::io::IsTerminal;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use ratatui::crossterm::event::{self, Event as TermEvent, KeyEventKind};
use tokio::sync::mpsc;

use crate::api::Api;
use crate::config::{Profile, Retry};
use crate::journal::Journal;
pub use app::App;

pub fn run(
    api: Api,
    journal: Journal,
    profiles: Vec<(String, Profile)>,
    profile_idx: usize,
    retry: Retry,
    config_path: PathBuf,
) -> Result<Option<(bool, String)>> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut app = App::new(api, journal, profiles, profile_idx, retry, config_path, tx);
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        anyhow::bail!("aplikasi ini harus dijalankan langsung di jendela terminal");
    }
    let mut terminal = ratatui::try_init().context("terminal tidak bisa disiapkan")?;
    app.start();
    let res = (|| -> Result<()> {
        while !app.quit {
            // Diperiksa sebelum event dikuras: hasil task yang baru selesai pasti sudah di antrean.
            let selesai = app.task_selesai();
            while let Ok(ev) = rx.try_recv() {
                app.on_event(ev);
            }
            if selesai {
                app.proses_terputus();
            }
            app.tick = app.tick.wrapping_add(1);
            terminal.draw(|f| ui::draw(f, &app))?;
            if event::poll(Duration::from_millis(80))?
                && let TermEvent::Key(k) = event::read()?
                && k.kind == KeyEventKind::Press
            {
                app.on_key(k);
            }
        }
        Ok(())
    })();
    ratatui::restore();
    res?;
    Ok(app.result)
}
