//! einwecker — der zweistufige Speicher von M30 Kiste 2: übersetzte
//! Shader in Dosen legen, damit der zweite Start keine eigene
//! Übersetzungsarbeit kennt.
//!
//! ## Stufe eins: die eigene Dose
//!
//! Die Übersetzung (WGSL→SPIR-V) ist hier **hereingetragen** wie das
//! Kochwerk in [`kueche`](crate::kueche): ein `FnMut(&[u8]) ->
//! Result<Vec<u8>, String>`, das den [`Einwecker`] nie selbst
//! erfindet — die Tor-Welt fährt ohne naga, der Renderpfad reicht
//! später den echten Übersetzer durch. Eine Dose liegt in
//! [`Einwecker::hole`]: trifft die Prägung und paßt die Marke, kommt
//! der Inhalt aus der Kammer, ohne einen Gram Übersetzungsarbeit;
//! sonst übersetzt und eingeweckt.
//!
//! Das Dosenformat ist streng wie der Rest des Hauses: Magie, Schema,
//! Marke, Länge, Inhalt, Prüfsumme (FNV-1a über den Inhalt). Ein
//! abgebrochener Schreib, ein zerrütteter Inhalt oder Reste sind
//! **immer ein Wurf** — die Dose wirft weg, was sie nicht beweisen
//! kann, und backt neu. Sie lügt nie über ihren Inhalt. Eine fremde
//! Marke (anderer Übersetzer, anderes Ziel) ist schlicht ein Nicht-Treffer.
//!
//! Eingeweckt wird atomar: erst `.part`, dann `rename` — ein Start
//! mitten im Schreib sieht nie eine halbe Dose. Und Schreib-Pech ist
//! nie tödlich: schlägt die Platte (kein Verzeichnis, voll, was auch
//! immer), zählt [`Einwecker::io_fehler`] und das Bild bekommt den
//! Inhalt trotzdem — aus der Hand, nicht aus der Kammer. Die Küche
//! darf am Einpacken nicht scheitern.
//!
//! ## Stufe zwei: der Treiber-Cache, bewusst gemacht
//!
//! Was der Treiber sich merkt, entscheidet man besser selbst, als es
//! zu erraten: [`treiber_caches`] zeigt die Pfade,
//! [`setze_treiber_caches`] biegt sie in die gewählte Wurzel (Mesa
//! `MESA_SHADER_CACHE_DIR` — was der Mesa-Treiber dort behält und was
//! nicht, steht in `docs/rendering.md`). Ehrlich: der eigene Wurf
//! prüft nur die eigene Dose; was der Treiber intern tut, entzieht
//! sich der Kontrolle und bleibt dokumentiert, nicht behauptet.

use std::path::{Path, PathBuf};

/// Obergrenze für eine Dose (Inhalt): darüber wird nicht eingeweckt —
/// ein lügender Übersetzer soll Arbeit kosten, nicht Platte.
pub const MAX_DOSE: usize = 32 * 1024 * 1024;

/// Magie und Schema der Dose — ändert sich das Format, wirft der
/// Einwecker alte Dosen als Wurf weg, statt sie zu lesen.
const MAGIE: &[u8; 4] = b"RVSP";
const SCHEMA: u32 = 1;

/// Ein Treffer aus der Kammer, oder frisch übersetzt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fund {
    /// Inhalt aus der Dose — keine Übersetzungsarbeit.
    Kammer(Vec<u8>),
    /// Frisch übersetzt und (wenn das Pech fehlte) eingeweckt.
    Frisch { inhalt: Vec<u8>, gelegt: bool },
}

/// Warum eine Übersetzung nicht zu haben war.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uebersetzfehler(pub String);

/// Der Einwecker: Dose-Kammer auf dem Pfad, hereingetragener Übersetzer.
pub struct Einwecker<F>
where
    F: FnMut(&[u8]) -> Result<Vec<u8>, String>,
{
    wurzel: PathBuf,
    marke: String,
    max_dose: usize,
    uebersetzen: F,
    treff: u64,
    arbeit: u64,
    gelegt: u64,
    /// Gelesene Dosen, die der Prüfsumme nicht standhielten — immer
    /// als Wurf behandelt.
    verworfen: u64,
    /// Schreib-Pech: Dose oder Verzeichnis nicht anzulegen.
    io_fehler: u64,
    /// Dosen über der Obergrenze: übersetzt, aber nicht gelegt.
    zu_gross: u64,
}

impl<F> Einwecker<F>
where
    F: FnMut(&[u8]) -> Result<Vec<u8>, String>,
{
    /// Ein Einwecker: `wurzel` als Kammer-Verzeichnis, `marke` als
    /// Übersetzer-Kennung (Version + Ziel — fremde Marke ist ein
    /// Nicht-Treffer), `max_dose` als Obergrenze je Dose (`0` meint
    /// [`MAX_DOSE`]).
    pub fn neu(wurzel: impl Into<PathBuf>, marke: &str, max_dose: usize, uebersetzen: F) -> Self {
        Einwecker {
            wurzel: wurzel.into(),
            marke: marke.to_string(),
            max_dose: if max_dose == 0 { MAX_DOSE } else { max_dose },
            uebersetzen,
            treff: 0,
            arbeit: 0,
            gelegt: 0,
            verworfen: 0,
            io_fehler: 0,
            zu_gross: 0,
        }
    }

    /// Der Pfad einer Dose — reine Rechnung, kein Zugriff.
    pub fn dose_pfad(&self, praegung: u64) -> PathBuf {
        self.wurzel.join(format!("{praegung:016x}.spv"))
    }

    /// Inhalt für eine Prägung holen: Kammer-Treffer ohne Arbeit,
    /// sonst übersetzen und einwecken. Ein Fehler ist nur die
    /// Übersetzung selbst — die Kammer scheitert nie tödlich.
    pub fn hole(&mut self, praegung: u64, wgsl: &[u8]) -> Result<Fund, Uebersetzfehler> {
        let pfad = self.dose_pfad(praegung);
        match self.lesen(&pfad) {
            Ok(Some(inhalt)) => {
                self.treff += 1;
                return Ok(Fund::Kammer(inhalt));
            }
            Ok(None) => {}
            Err(()) => self.verworfen += 1,
        }
        self.arbeit += 1;
        let inhalt = (self.uebersetzen)(wgsl).map_err(Uebersetzfehler)?;
        if inhalt.len() > self.max_dose {
            self.zu_gross += 1;
            return Ok(Fund::Frisch {
                inhalt,
                gelegt: false,
            });
        }
        let gelegt = self.schreiben(&pfad, &inhalt);
        if gelegt {
            self.gelegt += 1;
        } else {
            self.io_fehler += 1;
        }
        Ok(Fund::Frisch { inhalt, gelegt })
    }

    /// Kammer-Treffer (geprüfte Dose) oder `Ok(None)` bei Nicht-Treffer;
    /// `Err(())` heißt: Dose gelesen, aber zerrüttet (der Zähler zählt mit).
    fn lesen(&self, pfad: &Path) -> Result<Option<Vec<u8>>, ()> {
        let Ok(b) = std::fs::read(pfad) else {
            return Ok(None);
        };
        // Kopf: Magie, Schema, Marken-Länge, Marke, Inhalts-Länge.
        if b.len() < 12
            || &b[..4] != MAGIE
            || u32::from_le_bytes([b[4], b[5], b[6], b[7]]) != SCHEMA
        {
            return Err(());
        }
        let ml = u32::from_le_bytes([b[8], b[9], b[10], b[11]]) as usize;
        let anfang = 12 + ml;
        if b.len() < anfang + 4 {
            return Err(());
        }
        if &b[12..anfang] != self.marke.as_bytes() {
            // Fremde Marke: ein anderer Einwecker war hier — schlicht
            // kein Treffer, kein Verdacht.
            return Ok(None);
        }
        let kl =
            u32::from_le_bytes([b[anfang], b[anfang + 1], b[anfang + 2], b[anfang + 3]]) as usize;
        let pruef_stelle = match anfang.checked_add(4).and_then(|x| x.checked_add(kl)) {
            Some(stelle) => stelle,
            None => return Err(()),
        };
        if b.len() != pruef_stelle + 8 {
            return Err(());
        }
        let inhalt = &b[anfang + 4..pruef_stelle];
        let pruef = u64::from_le_bytes([
            b[pruef_stelle],
            b[pruef_stelle + 1],
            b[pruef_stelle + 2],
            b[pruef_stelle + 3],
            b[pruef_stelle + 4],
            b[pruef_stelle + 5],
            b[pruef_stelle + 6],
            b[pruef_stelle + 7],
        ]);
        if kl != inhalt.len() || pruef != crate::kueche::fnv(crate::kueche::FNV_ANFANG, inhalt) {
            return Err(());
        }
        Ok(Some(inhalt.to_vec()))
    }

    /// Atomar einwecken: erst `.part`, dann `rename`. `false` bei
    /// jedem Pech — die Platte scheitert laut, aber nicht tödlich.
    fn schreiben(&self, pfad: &Path, inhalt: &[u8]) -> bool {
        if std::fs::create_dir_all(&self.wurzel).is_err() {
            return false;
        }
        let mut b = Vec::with_capacity(12 + self.marke.len() + 12 + inhalt.len());
        b.extend_from_slice(MAGIE);
        b.extend_from_slice(&SCHEMA.to_le_bytes());
        b.extend_from_slice(&(self.marke.len() as u32).to_le_bytes());
        b.extend_from_slice(self.marke.as_bytes());
        b.extend_from_slice(&(inhalt.len() as u32).to_le_bytes());
        b.extend_from_slice(inhalt);
        b.extend_from_slice(&crate::kueche::fnv(crate::kueche::FNV_ANFANG, inhalt).to_le_bytes());
        let teil = {
            let mut t = pfad.as_os_str().to_os_string();
            t.push(".part");
            PathBuf::from(t)
        };
        if std::fs::write(&teil, &b).is_err() {
            return false;
        }
        std::fs::rename(&teil, pfad).is_ok()
    }

    /// Treffer aus der Kammer.
    pub fn treff(&self) -> u64 {
        self.treff
    }

    /// Übersetzte Dosen (getane Arbeit).
    pub fn arbeit(&self) -> u64 {
        self.arbeit
    }

    /// Eingeweckte Dosen auf Platte.
    pub fn gelegt(&self) -> u64 {
        self.gelegt
    }

    /// Gelesene, aber zerrüttete Dosen — immer als Wurf behandelt.
    pub fn verworfen(&self) -> u64 {
        self.verworfen
    }

    /// Schreib-Pech (Platte, Verzeichnis, was auch immer).
    pub fn io_fehler(&self) -> u64 {
        self.io_fehler
    }

    /// Dosen über der Obergrenze: übersetzt, nie gelegt.
    pub fn zu_gross(&self) -> u64 {
        self.zu_gross
    }
}

/// Die Treiber-Pfade, die dieser Einwecker bewusst macht: (Variable,
/// Weg) für den Mesa-Disk-Cache — Linux-Pfad, sonst leer. Der
/// Mesa-Treiber (RADV und ANV) merkt sich übersetzte Shader genau
/// hier; was er intern zusätzlich tut, entzieht sich der Kontrolle.
pub fn treiber_caches(wurzel: &Path) -> Vec<(&'static str, PathBuf)> {
    if cfg!(target_os = "linux") {
        vec![("MESA_SHADER_CACHE_DIR", wurzel.join("treiber").join("mesa"))]
    } else {
        Vec::new()
    }
}

/// Stufe zwei bewusst machen: die Treiber-Caches in die gewählte
/// Wurzel biegen. Gibt zurück, was gesetzt wurde. Achtung: ändert die
/// Prozess-Umgebung — vor dem ersten Geräte-Aufruf fahren, nicht
/// mittendrin.
pub fn setze_treiber_caches(wurzel: &Path) -> Vec<(&'static str, PathBuf)> {
    let wahl = treiber_caches(wurzel);
    for (name, pfad) in &wahl {
        let _ = std::fs::create_dir_all(pfad);
        std::env::set_var(name, pfad);
    }
    wahl
}
