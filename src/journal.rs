use std::fs::{DirBuilder, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::Local;

/// Catatan permanen di disk: `riwayat.log` (satu baris per kejadian) dan `simpan/`
/// (data terkirim + respons mentah tiap pengiriman). Berisi data pasien, jadi hanya
/// bisa dibaca pemilik akun.
#[derive(Debug, Clone)]
pub struct Journal {
    dir: PathBuf,
}

/// Arsip satu pengiriman `booking/simpan`.
pub struct Arsip {
    pub request: PathBuf,
    pub response: PathBuf,
}

impl Journal {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// Folder `logs/` di sebelah file config (di repo ini: `./logs`, di-gitignore).
    pub fn default_dir(config_path: &Path) -> PathBuf {
        config_path.with_file_name("logs")
    }

    pub fn log_path(&self) -> PathBuf {
        self.dir.join("riwayat.log")
    }

    /// Tambah satu baris log. Gagal menulis tidak menghentikan aplikasi.
    pub fn log(&self, level: &str, msg: &str) {
        let _ = self.try_log(level, msg);
    }

    fn try_log(&self, level: &str, msg: &str) -> Result<()> {
        create_dir(&self.dir)?;
        let path = self.log_path();
        let mut f = private(OpenOptions::new().create(true).append(true))
            .open(&path)
            .with_context(|| format!("gagal membuka {}", path.display()))?;
        let msg = msg.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" | ");
        let line = format!("{} {level:<5} {msg}\n", Local::now().format("%Y-%m-%d %H:%M:%S"));
        f.write_all(line.as_bytes())?;
        Ok(())
    }

    /// Catat data yang akan dikirim. Harus berhasil sebelum request dibuat.
    pub fn begin_simpan(&self, payload: &[(String, String)]) -> Result<Arsip> {
        let dir = self.dir.join("simpan");
        create_dir(&dir)?;
        let id = Local::now().format("%Y-%m-%d_%H%M%S%.3f");
        let arsip = Arsip {
            request: dir.join(format!("{id}_request.txt")),
            response: dir.join(format!("{id}_response.html")),
        };
        let body: String = payload.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
        write_new(&arsip.request, body.as_bytes())?;
        self.try_log("INFO", &format!("SIMPAN mengirim, data: {}", arsip.request.display()))?;
        Ok(arsip)
    }
}

/// Pengiriman sebelumnya untuk pasien, tanggal, dan poli yang sama.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PernahKirim {
    pub waktu: String,
    pub berhasil: bool,
}

impl Journal {
    /// Cari pengiriman terakhir yang sama, supaya user tidak mendaftar dobel.
    pub fn pernah_kirim(&self, payload: &[(String, String)]) -> Option<PernahKirim> {
        let kunci: Vec<String> = payload
            .iter()
            .filter(|(k, _)| matches!(k.as_str(), "nopasien" | "tglreg" | "idbagian"))
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        let files: Vec<PathBuf> =
            std::fs::read_dir(self.dir.join("simpan")).ok()?.flatten().map(|e| e.path()).collect();
        let nama = |p: &PathBuf| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let id = files
            .iter()
            .filter_map(|p| Some((nama(p).strip_suffix("_request.txt")?.to_string(), p)))
            .filter(|(_, p)| {
                let isi = std::fs::read_to_string(p).unwrap_or_default();
                kunci.iter().all(|k| isi.lines().any(|l| l == k))
            })
            .map(|(id, _)| id)
            .max()?;
        let html = std::fs::read(self.dir.join("simpan").join(format!("{id}_response.html"))).unwrap_or_default();
        Some(PernahKirim {
            berhasil: crate::parse::parse_booking(&String::from_utf8_lossy(&html)).is_some(),
            waktu: id,
        })
    }
}

impl Arsip {
    /// Simpan respons mentah apa adanya, sebelum diparsing.
    pub fn save_response(&self, body: &[u8]) -> Result<()> {
        write_new(&self.response, body)
    }

    /// Simpan kartu booking PDF di sebelah respons mentahnya.
    pub fn save_pdf(&self, kode: &str, data: &[u8]) -> Result<PathBuf> {
        // Kode berasal dari server: buang karakter yang tidak aman untuk nama file.
        let kode: String = kode.chars().filter(char::is_ascii_alphanumeric).take(20).collect();
        let nama = self.response.file_name().unwrap_or_default().to_string_lossy();
        let path = self.response.with_file_name(nama.replace("_response.html", &format!("_{kode}.pdf")));
        write_new(&path, data)?;
        Ok(path)
    }
}

fn write_new(path: &Path, data: &[u8]) -> Result<()> {
    let ctx = || format!("gagal menulis {}", path.display());
    let mut f: File =
        private(OpenOptions::new().write(true).create_new(true)).open(path).with_context(ctx)?;
    f.write_all(data).with_context(ctx)?;
    f.sync_all().with_context(ctx)
}

fn create_dir(dir: &Path) -> Result<()> {
    let mut b = DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir).with_context(|| format!("gagal membuat folder {}", dir.display()))
}

fn private(o: &mut OpenOptions) -> &mut OpenOptions {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(o, 0o600);
    o
}
