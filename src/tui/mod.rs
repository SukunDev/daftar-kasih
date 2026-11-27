mod app;
mod editor;
mod ui;

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use ratatui::crossterm::event::{self, Event as TermEvent, KeyEventKind};
use tokio::sync::mpsc;

use crate::api::Api;
use crate::config::{Profile, Retry};
pub use app::App;

pub fn run(
    api: Api,
    profiles: Vec<(String, Profile)>,
    profile_idx: usize,
    retry: Retry,
    config_path: PathBuf,
) -> Result<Option<(bool, String)>> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut app = App::new(api, profiles, profile_idx, retry, config_path, tx);
    app.start();

    let mut terminal = ratatui::init();
    let res = (|| -> Result<()> {
        while !app.quit {
            while let Ok(ev) = rx.try_recv() {
                app.on_event(ev);
            }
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
