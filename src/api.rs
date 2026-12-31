use std::time::Duration;

use anyhow::{Context, Result};
use reqwest::header::{self, HeaderMap, HeaderValue};

const UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/153.0.0.0 Safari/537.36";

/// HTTP client untuk pendaftaran.rsusebeningkasih.com. Cookie `rsdm_session` disimpan otomatis.
#[derive(Clone)]
pub struct Api {
    http: reqwest::Client,
    base: String,
}

impl Api {
    pub fn new(base_url: &str) -> Result<Self> {
        let base = base_url.trim().trim_end_matches('/').to_string();
        // NIK dan No. BPJS tidak boleh lewat koneksi tanpa enkripsi.
        if !base.starts_with("https://") && !base.starts_with("http://127.0.0.1:") {
            anyhow::bail!("base_url di config harus diawali https:// (sekarang: \"{base}\")");
        }
        let mut h = HeaderMap::new();
        h.insert(header::ACCEPT, HeaderValue::from_static("*/*"));
        h.insert(header::ACCEPT_LANGUAGE, HeaderValue::from_static("en-US,en;q=0.9,id;q=0.8"));
        h.insert(header::ORIGIN, HeaderValue::from_str(&base)?);
        h.insert(header::REFERER, HeaderValue::from_str(&format!("{base}/"))?);
        h.insert("X-Requested-With", HeaderValue::from_static("XMLHttpRequest"));
        h.insert("sec-ch-ua", HeaderValue::from_static(
            r#""Google Chrome";v="153", "Not_A Brand";v="8", "Chromium";v="153""#,
        ));
        h.insert("sec-ch-ua-mobile", HeaderValue::from_static("?0"));
        h.insert("sec-ch-ua-platform", HeaderValue::from_static(r#""Linux""#));
        h.insert("Sec-Fetch-Dest", HeaderValue::from_static("empty"));
        h.insert("Sec-Fetch-Mode", HeaderValue::from_static("cors"));
        h.insert("Sec-Fetch-Site", HeaderValue::from_static("same-origin"));
        let http = reqwest::Client::builder()
            .user_agent(UA)
            .default_headers(h)
            .cookie_store(true)
            .timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self { http, base })
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{}", self.base, path)
    }

    /// Halaman utama: membuka sesi (cookie) dan berisi window tanggal datepicker.
    pub async fn home(&self) -> Result<String> {
        let res = self.http.get(self.url("")).send().await.context("gagal membuka halaman utama")?;
        Ok(res.error_for_status()?.text().await?)
    }

    async fn post(&self, path: &str, form: &[(&str, &str)]) -> Result<String> {
        let (status, body) = self.post_raw(path, form).await?;
        if !status.is_success() {
            anyhow::bail!("{path} mengembalikan HTTP {status}");
        }
        Ok(body)
    }

    /// Seperti `post` tapi body tetap dikembalikan walau status bukan 2xx.
    async fn post_raw(&self, path: &str, form: &[(&str, &str)]) -> Result<(reqwest::StatusCode, String)> {
        let req = self.http.post(self.url(path));
        let req = if form.is_empty() {
            req.header(header::CONTENT_LENGTH, "0")
        } else {
            req.form(form)
        };
        let res = req.send().await.with_context(|| format!("request {path} gagal"))?;
        let status = res.status();
        Ok((status, res.text().await?))
    }

    pub async fn get_poli(&self) -> Result<String> {
        self.post("booking/getPoli", &[]).await
    }

    pub async fn get_penjamin(&self) -> Result<String> {
        self.post("booking/getPenjamin", &[]).await
    }

    pub async fn get_dokter(&self, idbagian: &str, tglreg: &str) -> Result<String> {
        self.post("booking/getDokter", &[("idbagian", idbagian), ("tglreg", tglreg)]).await
    }

    pub async fn get_option_penjamin(&self, idjadwal: &str) -> Result<String> {
        self.post("booking/getOptionPenjamin", &[("idjadwal", idjadwal)]).await
    }

    pub async fn find_pasien(
        &self,
        idpenjamin: &str,
        key: &str,
        tanggallahir: &str,
        tglreg: &str,
    ) -> Result<String> {
        // Saat API BPJS gagal server membalas 500 + halaman error PHP; body-nya tetap diparse
        // (dan dianggap retryable) oleh `parse_find_pasien`.
        let (_, body) = self.post_raw(
            "booking/findPasien",
            &[
                ("idpenjamin", idpenjamin),
                ("key", key),
                ("tanggallahir", tanggallahir),
                ("tglreg", tglreg),
            ],
        )
        .await?;
        Ok(body)
    }

    /// Kirim pendaftaran. Hanya dipanggil setelah konfirmasi user dan bila bukan --dry-run.
    /// Isi respons selalu dikembalikan, termasuk untuk HTTP error atau koneksi yang putus
    /// di tengah, karena bisa memuat kode booking.
    pub async fn simpan(&self, payload: &[(String, String)]) -> Result<SimpanResponse> {
        let mut res = self
            .http
            .post(self.url("booking/simpan"))
            .form(payload)
            // Server lambat lebih baik ditunggu daripada hasilnya jadi tidak jelas.
            .timeout(Duration::from_secs(90))
            .send()
            .await
            .context("request booking/simpan gagal")?;
        let status = res.status();
        let mut body = Vec::new();
        let error = loop {
            match res.chunk().await {
                Ok(Some(c)) => body.extend_from_slice(&c),
                Ok(None) => break None,
                Err(e) => break Some(format!("respons terputus: {e}")),
            }
        };
        let error = error.or_else(|| (!status.is_success()).then(|| format!("HTTP {status}")));
        Ok(SimpanResponse { body, error })
    }
}

pub struct SimpanResponse {
    pub body: Vec<u8>,
    /// Masalah HTTP/koneksi, bila ada.
    pub error: Option<String>,
}
