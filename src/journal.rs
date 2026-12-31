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

/// Baris tambahan di file request; bukan bagian dari data yang dikirim.
const KEY: &str = "_key";
const CEK_TERDAFTAR: &str = "terdaftar";
const CEK_BELUM: &str = "belum";

/// Pengiriman yang terputus: ada data terkirim, tapi tidak ada respons maupun hasil cek.
pub struct Gantung {
    pub arsip: Arsip,
    pub data: Vec<(String, String)>,
    pub key: String,
}

/// Arsip satu pengiriman `booking/simpan`.
pub struct Arsip {
    pub request: PathBuf,
    pub response: PathBuf,
    cek: PathBuf,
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

    /// Kartu PDF uji coba, selalu di file yang sama supaya tidak menumpuk.
    pub fn save_contoh(&self, data: &[u8]) -> Result<PathBuf> {
        let dir = self.dir.join("uji-coba");
        create_dir(&dir)?;
        let path = dir.join("CONTOH.pdf");
        if path.exists() {
            std::fs::remove_file(&path).with_context(|| format!("gagal mengganti {}", path.display()))?;
        }
        write_new(&path, data)?;
        Ok(path)
    }

    /// Catat data yang akan dikirim. Harus berhasil sebelum request dibuat.
    /// `key` = nomor pencarian pasien, dipakai bila hasilnya harus dicek belakangan.
    pub fn begin_simpan(&self, payload: &[(String, String)], key: &str) -> Result<Arsip> {
        let dir = self.dir.join("simpan");
        create_dir(&dir)?;
        let id = Local::now().format("%Y-%m-%d_%H%M%S%.3f");
        let arsip = Arsip {
            request: dir.join(format!("{id}_request.txt")),
            response: dir.join(format!("{id}_response.html")),
            cek: dir.join(format!("{id}_cek.txt")),
        };
        let mut body: String = payload.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
        body.push_str(&format!("{KEY}={key}\n"));
        write_new(&arsip.request, body.as_bytes())?;
        self.try_log("INFO", &format!("SIMPAN mengirim, data: {}", arsip.request.display()))?;
        Ok(arsip)
    }
}

/// Pengiriman sebelumnya untuk pasien, tanggal, dan poli yang sama.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PernahKirim {
    pub waktu: String,
    pub hasil: &'static str,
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
        let baca = |akhiran: &str| {
            let b = std::fs::read(self.dir.join("simpan").join(format!("{id}{akhiran}"))).unwrap_or_default();
            String::from_utf8_lossy(&b).into_owned()
        };
        let cek = baca("_cek.txt");
        let hasil = if crate::parse::parse_booking(&baca("_response.html")).is_some()
            || cek.starts_with(CEK_TERDAFTAR)
        {
            "BERHASIL"
        } else if cek.starts_with(CEK_BELUM) {
            "menurut RS belum terdaftar"
        } else {
            "hasilnya tidak jelas"
        };
        Some(PernahKirim { hasil, waktu: id })
    }

    /// Pengiriman terputus yang tanggal pelayanannya belum lewat.
    pub fn gantung(&self, hari_ini: chrono::NaiveDate) -> Vec<Gantung> {
        let dir = self.dir.join("simpan");
        let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
        rd.flatten()
            .filter_map(|e| {
                let nama = e.file_name().to_string_lossy().into_owned();
                let id = nama.strip_suffix("_request.txt")?;
                let arsip = Arsip {
                    request: e.path(),
                    response: dir.join(format!("{id}_response.html")),
                    cek: dir.join(format!("{id}_cek.txt")),
                };
                if arsip.response.exists() || arsip.cek.exists() {
                    return None;
                }
                let isi = std::fs::read_to_string(e.path()).ok()?;
                let mut data: Vec<(String, String)> = isi
                    .lines()
                    .filter_map(|l| l.split_once('='))
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect();
                let key = data.remove(data.iter().position(|(k, _)| k == KEY)?).1;
                let tgl = &data.iter().find(|(k, _)| k == "tglreg")?.1;
                (crate::parse::parse_date(tgl)? >= hari_ini).then_some(Gantung { arsip, data, key })
            })
            .collect()
    }
}

impl Arsip {
    /// Simpan respons mentah apa adanya, sebelum diparsing.
    pub fn save_response(&self, body: &[u8]) -> Result<()> {
        write_new(&self.response, body)
    }

    /// Catat hasil pengecekan ke RS untuk pengiriman yang hasilnya tidak jelas.
    pub fn save_cek(&self, terdaftar: bool, pesan: &str) -> Result<()> {
        let status = if terdaftar { CEK_TERDAFTAR } else { CEK_BELUM };
        write_new(&self.cek, format!("{status}\n{pesan}\n").as_bytes())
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
