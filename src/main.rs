mod api;
mod config;
mod flow;
mod journal;
mod parse;
mod pdf;
mod qr;
mod tui;

use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;

/// Daftar Kasih: pendaftaran online pasien lama RSU Sebening Kasih.
/// Profil, tanggal, dan mode dipilih langsung di TUI.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Path config.toml (default: ./config.toml lalu ~/.config/sebening-kasih/config.toml)
    #[arg(short, long)]
    config: Option<PathBuf>,
}

#[tokio::main]
async fn main() {
    let kode = match jalankan().await {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => {
            eprintln!("Gagal: {e:#}");
            // Dibuka dengan klik dua kali: jendela langsung tertutup sebelum pesan terbaca.
            if cfg!(windows) {
                eprintln!("Tekan Enter untuk menutup.");
                let _ = std::io::stdin().read_line(&mut String::new());
            }
            1
        }
    };
    std::process::exit(kode);
}

/// `false` bila hasil terakhir gagal.
async fn jalankan() -> Result<bool> {
    let cli = Cli::parse();
    let (cfg, config_path) = config::Config::load(cli.config.as_deref())?;
    let default_name = cfg.default_profile_name();
    let profiles: Vec<_> = cfg.profiles.clone().into_iter().collect();
    let idx = profiles
        .iter()
        .position(|(n, _)| Some(n) == default_name.as_ref())
        .unwrap_or(0);
    let api = api::Api::new(&cfg.base_url)?;

    let log_dir = journal::Journal::default_dir(&config_path);
    let journal = journal::Journal::new(log_dir);
    let result = tui::run(api, journal, profiles, idx, cfg.retry.clone(), config_path)?;
    // Cetak hasil akhir ke terminal biasa supaya tetap terlihat setelah TUI ditutup.
    if let Some((ok, text)) = result {
        println!("{}", if ok { "== HASIL ==" } else { "== GAGAL ==" });
        for line in text.lines() {
            if qr::is_qr_line(line) {
                println!("\x1b[38;2;255;255;255;48;2;0;0;0m{line}\x1b[0m");
            } else {
                println!("{}", parse::bersih(line));
            }
        }
        return Ok(ok);
    }
    Ok(true)
}
