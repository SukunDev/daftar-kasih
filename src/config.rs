use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    #[serde(default = "default_base_url")]
    pub base_url: String,
    pub default_profile: Option<String>,
    #[serde(default)]
    pub retry: Retry,
    #[serde(default)]
    pub profiles: BTreeMap<String, Profile>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Retry {
    pub attempts: u32,
    pub delay_ms: u64,
}

impl Default for Retry {
    fn default() -> Self {
        Self { attempts: 5, delay_ms: 1500 }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Profile {
    pub idbagian: String,
    pub dokter: String,
    pub idpenjamin: String,
    pub key: String,
    pub tanggallahir: String,
    pub notelp: Option<String>,
}

fn default_base_url() -> String {
    "https://pendaftaran.rsusebeningkasih.com".into()
}

impl Config {
    /// Urutan pencarian: `--config`, `./config.toml`, `~/.config/sebening-kasih/config.toml`.
    /// Kalau file belum ada, dikembalikan config kosong; file dibuat saat profil pertama disimpan.
    pub fn load(explicit: Option<&Path>) -> Result<(Self, PathBuf)> {
        let path = match explicit {
            Some(p) => p.to_path_buf(),
            None => candidates()
                .into_iter()
                .find(|p| p.exists())
                .unwrap_or_else(|| PathBuf::from("config.toml")),
        };
        if !path.exists() {
            return Ok((toml::from_str("").expect("config kosong valid"), path));
        }
        let raw = std::fs::read_to_string(&path)
            .with_context(|| format!("gagal membaca {}", path.display()))?;
        let cfg: Config =
            toml::from_str(&raw).with_context(|| format!("format {} tidak valid", path.display()))?;
        Ok((cfg, path))
    }

    /// Nama profil default: `default_profile` bila ada, selain itu profil pertama.
    pub fn default_profile_name(&self) -> Option<String> {
        self.default_profile
            .clone()
            .filter(|n| self.profiles.contains_key(n))
            .or_else(|| self.profiles.keys().next().cloned())
    }
}

/// Simpan (tambah/ubah) satu profil ke file config tanpa mengubah bagian lain
/// (komentar dan urutan tetap). `old_name` diisi bila profil diganti namanya.
pub fn save_profile(path: &Path, name: &str, p: &Profile, old_name: Option<&str>) -> Result<()> {
    use toml_edit::{DocumentMut, Item, Table, value};

    let raw = if path.exists() {
        std::fs::read_to_string(path).with_context(|| format!("gagal membaca {}", path.display()))?
    } else {
        String::new()
    };
    let mut doc: DocumentMut =
        raw.parse().with_context(|| format!("format {} tidak valid", path.display()))?;

    if !doc.contains_key("base_url") {
        doc["base_url"] = value(default_base_url());
    }
    if !doc.contains_key("profiles") {
        let mut t = Table::new();
        t.set_implicit(true);
        doc["profiles"] = Item::Table(t);
    }
    let profiles = doc["profiles"]
        .as_table_mut()
        .ok_or_else(|| anyhow!("`profiles` di config bukan tabel"))?;

    // Ubah tabel lama di tempat supaya komentar per-field ikut terjaga.
    let mut table = match old_name.and_then(|o| profiles.remove(o)) {
        Some(Item::Table(t)) => t,
        _ => profiles.remove(name).and_then(|i| i.into_table().ok()).unwrap_or_default(),
    };
    set_keep_comment(&mut table, "idbagian", &p.idbagian);
    set_keep_comment(&mut table, "dokter", &p.dokter);
    set_keep_comment(&mut table, "idpenjamin", &p.idpenjamin);
    set_keep_comment(&mut table, "key", &p.key);
    set_keep_comment(&mut table, "tanggallahir", &p.tanggallahir);
    match p.notelp.as_deref().filter(|s| !s.is_empty()) {
        Some(t) => set_keep_comment(&mut table, "notelp", t),
        None => {
            table.remove("notelp");
        }
    }
    // Jam sekarang dipilih saat mendaftar, bukan di profil.
    table.remove("jam");
    profiles.insert(name, Item::Table(table));

    let default = doc.get("default_profile").and_then(|v| v.as_str()).map(str::to_owned);
    let renamed_default = old_name.is_some() && default.as_deref() == old_name;
    if default.is_none() || renamed_default {
        doc["default_profile"] = value(name);
    }

    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    write_atomic(path, &doc.to_string()).with_context(|| format!("gagal menulis {}", path.display()))
}

/// Tulis ke file sementara lalu rename, supaya profil lama tidak hilang bila proses mati
/// atau disk penuh di tengah penulisan. Izin 0600 karena berisi data pasien.
fn write_atomic(path: &Path, data: &str) -> Result<()> {
    use std::io::Write;
    // Ikuti symlink: yang diganti file aslinya, bukan tautannya.
    let target = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let tmp = target.with_extension(format!("tmp{}", std::process::id()));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let res = (|| -> Result<()> {
        let mut f = o.open(&tmp)?;
        f.write_all(data.as_bytes())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, &target)?;
        Ok(())
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// Set nilai string tapi pertahankan komentar inline (`key = "x"  # komentar`).
fn set_keep_comment(table: &mut toml_edit::Table, key: &str, v: &str) {
    match table.get_mut(key).and_then(|i| i.as_value_mut()) {
        Some(old) => {
            if old.as_str() == Some(v) {
                return;
            }
            let decor = old.decor().clone();
            *old = v.into();
            *old.decor_mut() = decor;
        }
        None => table[key] = toml_edit::value(v),
    }
}

fn candidates() -> Vec<PathBuf> {
    let mut v = vec![PathBuf::from("config.toml")];
    if let Some(dir) = dirs::config_dir() {
        v.push(dir.join("sebening-kasih").join("config.toml"));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(dokter: &str) -> Profile {
        Profile {
            idbagian: "62".into(),
            dokter: dokter.into(),
            idpenjamin: "2".into(),
            key: "123".into(),
            tanggallahir: "01-01-1970".into(),
            notelp: None,
        }
    }

    #[test]
    fn partial_retry_uses_defaults() {
        let c: Config = toml::from_str("[retry]\nattempts = 2").unwrap();
        assert_eq!((c.retry.attempts, c.retry.delay_ms), (2, 1500));
    }

    #[test]
    fn save_add_edit_rename_keeps_comments() {
        let dir = std::env::temp_dir().join(format!("sk-cfg-{}", std::process::id()));
        let path = dir.join("config.toml");
        let _ = std::fs::remove_dir_all(&dir);

        // File belum ada -> dibuat, default_profile terisi.
        save_profile(&path, "a", &profile("X"), None).unwrap();
        let (cfg, _) = Config::load(Some(&path)).unwrap();
        assert_eq!(cfg.default_profile.as_deref(), Some("a"));
        assert_eq!(cfg.profiles["a"].dokter, "X");

        // Tambah komentar manual, lalu ubah + rename profil default.
        let raw = std::fs::read_to_string(&path).unwrap();
        let raw = raw.replace("dokter = \"X\"", "dokter = \"X\" # komentar dokter");
        std::fs::write(&path, format!("# komentar atas\n{raw}")).unwrap();
        save_profile(&path, "b", &profile("Y"), None).unwrap();
        save_profile(&path, "a2", &profile("Z"), Some("a")).unwrap();

        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.starts_with("# komentar atas"));
        assert!(raw.contains("dokter = \"Z\" # komentar dokter"), "{raw}");
        let (cfg, _) = Config::load(Some(&path)).unwrap();
        assert_eq!(cfg.default_profile.as_deref(), Some("a2"));
        assert!(!cfg.profiles.contains_key("a"));
        assert_eq!(cfg.profiles["a2"].dokter, "Z");
        assert_eq!(cfg.profiles["b"].dokter, "Y");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "file sementara tertinggal");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
