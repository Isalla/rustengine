//! vorwaerme — die `grafik.vorwaerme`-Tür von M30 Kiste 3: das Spiel
//! meldet der Küche, was die nächste Zelle braucht.
//!
//! Eine einzige Tür, ein einziger Befehlsvorrat: Maus (Editor) und
//! Agentin fahren dieselben [`Befehl`]-e — es gibt keinen zweiten
//! Hebel, an dem man heimlich vorbei kochen könnte. Die Tür ist
//! **opt-in**: ohne `ein` weist sie jede Meldung ab und zählt;
//! Anruf ohne Anmeldung kocht nichts.
//!
//! ## Was eine Meldung trägt
//!
//! Eine Meldung gehört einer `zelle` (Streaming-Kennung) und nennt
//! ihren Bedarf: `materialien` (Varianten-Namen), `türen` (Feature-
//! Türen wie „godrays“ oder „kaustik“) und ein `wetter`-Kennwort.
//! Grenzen sind hart: Material ≤ 48 Byte und ≤ 32 je Meldung, Tür-
//! namen ≤ 32 Byte und ≤ 16 je Meldung, Wetter ≤ 32 Byte, Zell-
//! Liste ≤ 256 Zellen, jede Meldung ≤ 64 Felder insgesamt — lügende
//! oder überlaufende Meldungen sind eine [`Vorwand`], nie ein Wink.
//!
//! ## Was die Tür daraus macht
//!
//! Meldungen derselben Zelle **verschmelzen**: Materialien und Türen
//! wachsen als sortierte Mengen zusammen (ein `BTreeSet`, keine
//! Hash-Lotterie), das Wetter deckt das alte zu — die letzte Meldung
//! gibt das Wetter an, nicht die erste. [`Vorwaerme::vorhersage`]
//! legt den Bedarf kanonisch aus: erst nach Zelle, dann nach Namen,
//! also backt derselbe Meldungs-Fahrplan bitgleich die Vorhersage
//! (die Determinismus-Doktrin, unangetastet).
//!
//! [`Vorwaerme::spuele`] trägt den Bedarf in die Küche — jede
//! Vorhersage-Zeile meldet ein [`Rezept`] auf Stufe
//! [`Stufe::Vorhergesehen`], also hinter allem, was Boot-Set und
//! Sichtbares schon verlangen. [`Vorwaerme::vergisst`] kappt alte
//! Zellen ab (Streaming rückt nach); was die Tür vergisst, bleibt in
//! der Kammer, die Küche wirft nichts zurück.

use std::collections::{BTreeMap, BTreeSet};

use crate::kueche::fnv;
use crate::kueche::{Kueche, Rezept, Stufe};

/// Grenzen der Meldung — hart, wie im Rest des Hauses.
pub const MAX_MATERIAL: usize = 48;
pub const MAX_TUER: usize = 32;
pub const MAX_WETTER: usize = 32;
pub const MAX_MATERIALIEN: usize = 32;
pub const MAX_TUEREN: usize = 16;
pub const MAX_ZELLEN: usize = 256;

/// Ein Befehl durch die Tür — Maus und Agentin fahren dieselbe Liste.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Befehl {
    /// opt-in einschalten.
    Ein,
    /// Tür ausschalten: künftige Meldungen werden abgewiesen.
    Aus,
    /// Bedarf einer Zelle melden.
    Melde(Zellenbedarf),
    /// Vergiss alle Zellen unterhalb dieser Kennung (Streaming rückt).
    Vergiss(u64),
}

/// Der Bedarf einer Zelle, wie eine Meldung ihn trägt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Zellenbedarf {
    pub zelle: u64,
    pub materialien: Vec<String>,
    pub tueren: Vec<String>,
    pub wetter: String,
}

/// Warum die Tür eine Meldung abweist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Vorwand {
    /// Die Tür ist zu — `ein` zuerst, sie ist opt-in.
    Zu,
    /// Name über seiner Grenze oder leer.
    Name,
    /// Zumeldung über der Mengengrenze.
    Menge,
    /// Die Zell-Liste wäre über [`MAX_ZELLEN`] hinausgewachsen.
    Ueberlauf,
}

/// Eine ausgelegte Vorhersage-Zeile: Zelle, Bedarf, Prägung.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prognose {
    pub zelle: u64,
    pub material: String,
    pub tueren: Vec<String>,
    pub wetter: String,
}

impl Prognose {
    /// Die Rezept-Prägung dieser Zeile: FNV über Zelle, Material,
    /// Türen und Wetter — kanonisch hintereinandergeschrieben, also
    /// bitgleich für bitgleichen Bedarf.
    pub fn praegung(&self) -> u64 {
        let mut h = fnv(crate::kueche::FNV_ANFANG, &self.zelle.to_le_bytes());
        h = fnv(h, self.material.as_bytes());
        for t in &self.tueren {
            h = fnv(h, t.as_bytes());
            h = fnv(h, b"|");
        }
        fnv(h, self.wetter.as_bytes())
    }
}

/// Die verschmolzene Bedarfs-Lage einer Zelle.
#[derive(Clone, Debug, Default)]
struct Zelle {
    materialien: BTreeSet<String>,
    tueren: BTreeSet<String>,
    wetter: String,
}

/// Die Tür selbst: Schalter, Zell-Liste, Zähler.
#[derive(Debug, Default)]
pub struct Vorwaerme {
    an: bool,
    zellen: BTreeMap<u64, Zelle>,
    meldungen: u64,
    abgewiesen: u64,
    vergessen: u64,
}

impl Vorwaerme {
    /// Eine Tür: erst zu — sie ist opt-in.
    pub fn neu() -> Self {
        Vorwaerme::default()
    }

    /// Ist die Tür offen?
    pub fn offen(&self) -> bool {
        self.an
    }

    /// Ein Befehl durch die Tür. Abgewiesene Meldungen ändern den
    /// Zustand nicht — die Tür merkt sich nur, dass sie abwies.
    pub fn anwenden(&mut self, befehl: Befehl) -> Result<(), Vorwand> {
        match befehl {
            Befehl::Ein => {
                self.an = true;
                Ok(())
            }
            Befehl::Aus => {
                self.an = false;
                Ok(())
            }
            Befehl::Vergiss(bis) => {
                let vor = self.zellen.len();
                self.zellen.retain(|z, _| *z >= bis);
                self.vergessen += (vor - self.zellen.len()) as u64;
                Ok(())
            }
            Befehl::Melde(b) => self.melde(b),
        }
    }

    fn melde(&mut self, b: Zellenbedarf) -> Result<(), Vorwand> {
        if !self.an {
            self.abgewiesen += 1;
            return Err(Vorwand::Zu);
        }
        if b.wetter.len() > MAX_WETTER {
            self.abgewiesen += 1;
            return Err(Vorwand::Name);
        }
        if b.materialien.len() > MAX_MATERIALIEN || b.tueren.len() > MAX_TUEREN {
            self.abgewiesen += 1;
            return Err(Vorwand::Menge);
        }
        for m in &b.materialien {
            if m.is_empty() || m.len() > MAX_MATERIAL {
                self.abgewiesen += 1;
                return Err(Vorwand::Name);
            }
        }
        for t in &b.tueren {
            if t.is_empty() || t.len() > MAX_TUER {
                self.abgewiesen += 1;
                return Err(Vorwand::Name);
            }
        }
        if !self.zellen.contains_key(&b.zelle) && self.zellen.len() >= MAX_ZELLEN {
            self.abgewiesen += 1;
            return Err(Vorwand::Ueberlauf);
        }
        let zelle = self.zellen.entry(b.zelle).or_default();
        zelle.materialien.extend(b.materialien);
        zelle.tueren.extend(b.tueren);
        zelle.wetter = b.wetter;
        self.meldungen += 1;
        Ok(())
    }

    /// Die Auslage: kanonisch nach Zelle sortiert, je Zelle ein
    /// Eintrag je Material, die Türen der Zelle an jeder ihrer Zeilen.
    /// Eine Zelle ohne Material trägt nichts vor — ohne Bedarf kocht
    /// niemand.
    pub fn vorhersage(&self) -> Vec<Prognose> {
        let mut spur = Vec::new();
        for (zelle, z) in &self.zellen {
            for material in &z.materialien {
                spur.push(Prognose {
                    zelle: *zelle,
                    material: material.clone(),
                    tueren: z.tueren.iter().cloned().collect(),
                    wetter: z.wetter.clone(),
                });
            }
        }
        spur
    }

    /// Den Bedarf in die Küche spülen: jede Vorhersage-Zeile meldet
    /// ein Rezept auf Stufe Vorhergesehen. Gibt die Zahl der Meldungen
    /// zurück — doppelte Prägungen hebt die Küche selbst nicht zweimal.
    pub fn spuele<F>(&self, kueche: &mut Kueche<F>) -> usize
    where
        F: FnMut(&Rezept) -> Result<(), String>,
    {
        let spur = self.vorhersage();
        for p in &spur {
            let name = format!(
                "z{zelle:016x}:{material}",
                zelle = p.zelle,
                material = p.material
            );
            let shader = format!("{}|{}", p.wetter, p.tueren.join("|"));
            kueche.anmelden(
                Rezept {
                    name,
                    shader: shader.into_bytes(),
                    laid: p.praegung(),
                },
                Stufe::Vorhergesehen,
            );
        }
        spur.len()
    }

    /// Gemeldete Bedarfsmengen (verworfene zählen nicht).
    pub fn meldungen(&self) -> u64 {
        self.meldungen
    }

    /// Abgewiesene Meldungen.
    pub fn abgewiesen(&self) -> u64 {
        self.abgewiesen
    }

    /// Verabschiedete Zellen.
    pub fn vergessen(&self) -> u64 {
        self.vergessen
    }

    /// Wie viele Zellen die Tür hält.
    pub fn zellen(&self) -> usize {
        self.zellen.len()
    }
}
