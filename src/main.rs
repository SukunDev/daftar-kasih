mod api;
mod config;
mod flow;
mod parse;
mod tui;

use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;

/// Auto daftar online RSU Sebening Kasih (pasien lama).
/// Profil, tanggal, dan mode dipilih langsung di TUI.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Path config.toml (default: ./config.toml lalu ~/.config/sebening-kasih/config.toml)
    #[arg(short, long)]
    config: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let (cfg, config_path) = config::Config::load(cli.config.as_deref())?;
    let default_name = cfg.default_profile_name();
    let profiles: Vec<_> = cfg.profiles.clone().into_iter().collect();
    let idx = profiles
        .iter()
        .position(|(n, _)| Some(n) == default_name.as_ref())
        .unwrap_or(0);
    let api = api::Api::new(&cfg.base_url)?;

    let result = tui::run(api, profiles, idx, cfg.retry.clone(), config_path)?;
    // Cetak hasil akhir ke terminal biasa supaya tetap terlihat setelah TUI ditutup.
    if let Some((ok, text)) = result {
        println!("{}\n{text}", if ok { "== HASIL ==" } else { "== GAGAL ==" });
        if !ok {
            std::process::exit(1);
        }
    }
    Ok(())
}
