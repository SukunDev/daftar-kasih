use crate::config::Profile;
use crate::parse::{self, Opt};

/// Field editor profil, urut sesuai tampilan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EField {
    Name,
    Poli,
    Dokter,
    Penjamin,
    Key,
    Lahir,
    Telp,
}

impl EField {
    pub const ALL: [EField; 7] = [
        EField::Name,
        EField::Poli,
        EField::Dokter,
        EField::Penjamin,
        EField::Key,
        EField::Lahir,
        EField::Telp,
    ];

    pub fn label(self) -> &'static str {
        match self {
            EField::Name => "Nama profil",
            EField::Poli => "Poli",
            EField::Dokter => "Dokter",
            EField::Penjamin => "Penjamin",
            EField::Key => "No. BPJS/RM/NIK",
            EField::Lahir => "Tgl. lahir",
            EField::Telp => "No. telp (ops.)",
        }
    }

    /// Field yang diisi dengan mengetik (sisanya dipilih dengan ←/→).
    pub fn is_text(self) -> bool {
        !matches!(self, EField::Poli | EField::Dokter | EField::Penjamin)
    }

    pub fn step(self, delta: isize) -> EField {
        let n = Self::ALL.len() as isize;
        let i = Self::ALL.iter().position(|f| *f == self).unwrap() as isize;
        Self::ALL[(i + delta).rem_euclid(n) as usize]
    }
}

#[derive(Debug, Clone)]
pub struct Editor {
    /// Nama profil sebelum diubah; `None` = profil baru.
    pub original: Option<String>,
    pub field: EField,
    pub name: String,
    pub idbagian: String,
    pub dokter: String,
    pub idpenjamin: String,
    pub key: String,
    pub tanggallahir: String,
    pub notelp: String,
    pub err: Option<String>,
}

impl Editor {
    pub fn new_profile() -> Self {
        Self {
            original: None,
            field: EField::Name,
            name: String::new(),
            idbagian: String::new(),
            dokter: String::new(),
            idpenjamin: "2".into(),
            key: String::new(),
            tanggallahir: String::new(),
            notelp: String::new(),
            err: None,
        }
    }

    pub fn edit(name: &str, p: &Profile) -> Self {
        Self {
            original: Some(name.to_string()),
            field: EField::Poli,
            name: name.to_string(),
            idbagian: p.idbagian.clone(),
            dokter: p.dokter.clone(),
            idpenjamin: p.idpenjamin.clone(),
            key: p.key.clone(),
            tanggallahir: p.tanggallahir.clone(),
            notelp: p.notelp.clone().unwrap_or_default(),
            err: None,
        }
    }

    pub fn text_mut(&mut self) -> Option<&mut String> {
        Some(match self.field {
            EField::Name => &mut self.name,
            EField::Key => &mut self.key,
            EField::Lahir => &mut self.tanggallahir,
            EField::Telp => &mut self.notelp,
            EField::Poli | EField::Dokter | EField::Penjamin => return None,
        })
    }

    /// Karakter yang boleh diketik di field aktif.
    pub fn accepts(&self, c: char) -> bool {
        match self.field {
            EField::Name => c.is_alphanumeric() || c == '-' || c == '_',
            EField::Lahir => c.is_ascii_digit(),
            EField::Telp | EField::Key => c.is_ascii_digit(),
            EField::Poli | EField::Dokter | EField::Penjamin => false,
        }
    }

    /// Validasi lalu ubah jadi (nama, Profile).
    pub fn build(&self, existing: &[(String, Profile)]) -> Result<(String, Profile), String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("Nama profil wajib diisi".into());
        }
        let taken = existing.iter().any(|(n, _)| n == name);
        if taken && self.original.as_deref() != Some(name) {
            return Err(format!("Profil '{name}' sudah ada"));
        }
        if self.idbagian.is_empty() {
            return Err("Pilih poli".into());
        }
        if self.dokter.trim().is_empty() {
            return Err("Pilih dokter dengan ←/→".into());
        }
        if self.idpenjamin.is_empty() {
            return Err("Pilih penjamin".into());
        }
        if self.key.trim().is_empty() {
            return Err("No. BPJS / RM / NIK wajib diisi".into());
        }
        if parse::parse_date(&self.tanggallahir).is_none() {
            return Err("Tgl. lahir harus dd-mm-yyyy".into());
        }
        let notelp = self.notelp.trim();
        Ok((
            name.to_string(),
            Profile {
                idbagian: self.idbagian.clone(),
                dokter: self.dokter.trim().to_string(),
                idpenjamin: self.idpenjamin.clone(),
                key: self.key.trim().to_string(),
                tanggallahir: self.tanggallahir.trim().to_string(),
                notelp: (!notelp.is_empty()).then(|| notelp.to_string()),
            },
        ))
    }
}

/// Pilih option berikut/sebelumnya relatif terhadap `current` (berputar).
pub fn cycle<'a>(opts: &'a [Opt], current: &str, delta: isize) -> Option<&'a Opt> {
    if opts.is_empty() {
        return None;
    }
    let n = opts.len() as isize;
    let i = match opts.iter().position(|o| o.value == current) {
        Some(i) => (i as isize + delta).rem_euclid(n),
        None if delta >= 0 => 0,
        None => n - 1,
    };
    opts.get(i as usize)
}

/// Pilih nama dokter berikut/sebelumnya dari daftar. Nama lama yang hanya potongan
/// (mis. "Theofilus") dicocokkan ke nama lengkap yang memuatnya.
pub fn cycle_name(names: &[String], current: &str, delta: isize) -> Option<String> {
    if names.is_empty() {
        return None;
    }
    let n = names.len() as isize;
    let cur = current.trim().to_lowercase();
    let pos = (!cur.is_empty())
        .then(|| {
            names
                .iter()
                .position(|x| x.to_lowercase() == cur)
                .or_else(|| names.iter().position(|x| x.to_lowercase().contains(&cur)))
        })
        .flatten();
    let i = match pos {
        Some(i) => (i as isize + delta).rem_euclid(n),
        None if delta >= 0 => 0,
        None => n - 1,
    };
    Some(names[i as usize].clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts() -> Vec<Opt> {
        vec![
            Opt { value: "1".into(), label: "dr. A (09:00:00 - 12:00:00)".into() },
            Opt { value: "2".into(), label: "dr. B (13:00:00 - 15:00:00)".into() },
        ]
    }

    #[test]
    fn cycling() {
        let o = opts();
        assert_eq!(cycle(&o, "", 1).unwrap().value, "1");
        assert_eq!(cycle(&o, "1", 1).unwrap().value, "2");
        assert_eq!(cycle(&o, "1", -1).unwrap().value, "2");
        let names: Vec<String> = ["dr. A", "dr. Theofilus X"].map(String::from).to_vec();
        assert_eq!(cycle_name(&names, "", 1).as_deref(), Some("dr. A"));
        assert_eq!(cycle_name(&names, "", -1).as_deref(), Some("dr. Theofilus X"));
        assert_eq!(cycle_name(&names, "dr. a", 1).as_deref(), Some("dr. Theofilus X"));
        // Nama lama berupa potongan: lanjut dari nama lengkap yang cocok.
        assert_eq!(cycle_name(&names, "theofilus", 1).as_deref(), Some("dr. A"));
    }

    #[test]
    fn build_validates() {
        let existing = vec![("a".to_string(), Editor::new_profile().build_unchecked())];
        let mut e = Editor::new_profile();
        assert!(e.build(&existing).is_err());
        e.name = "a".into();
        assert_eq!(e.build(&existing).unwrap_err(), "Profil 'a' sudah ada");
        e.name = "b".into();
        e.idbagian = "62".into();
        e.dokter = "Theo".into();
        e.key = "123".into();
        e.tanggallahir = "1970-01-01".into();
        assert!(e.build(&existing).is_err());
        e.tanggallahir = "01-01-1970".into();
        let (n, p) = e.build(&existing).unwrap();
        assert_eq!(n, "b");
        assert_eq!(p.notelp, None);
        // Edit profil 'a' dengan nama yang sama boleh.
        let mut e2 = e.clone();
        e2.original = Some("a".into());
        e2.name = "a".into();
        assert!(e2.build(&existing).is_ok());
    }

    impl Editor {
        fn build_unchecked(&self) -> Profile {
            Profile {
                idbagian: self.idbagian.clone(),
                dokter: self.dokter.clone(),
                idpenjamin: self.idpenjamin.clone(),
                key: self.key.clone(),
                tanggallahir: self.tanggallahir.clone(),
                notelp: None,
            }
        }
    }
}
