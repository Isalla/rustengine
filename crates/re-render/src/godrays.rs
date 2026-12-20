//! Screen-Space-God-Rays — der billige Web-Boden für Lichtschächte
//! (M18 Kiste 2).
//!
//! Die Froxel-Kette ([`crate::froxel`]) rechnet Lichtschächte
//! volumetrisch — volle Stufe. Was ihr auf schwacher Hardware und im
//! Browser zur Seite steht, ist die klassisch billige Masche: einen
//! Sonnen-Sichtbarkeits-Schirm radial in die Sonne zurückwandern
//! lassen. Kein Tiefenzugriff, kein Strahl, keine Liste — je Pixel
//! ein fester Tritt mit geometrischer Abblendung, nur `+ - * /`, und
//! genau darum spiegelbar: Zug um Zug identisch in
//! `re-wgpu/godrays.wgsl` (Parity-Tor `tests/godrays.rs`).
//!
//! Doktrin wie im Froxel-Kern: alles f32 mit festgelegter
//! Auswertungs-Reihenfolge (Klammerung wie in WGSL gespiegelt); die
//! Abtastung steht auf gerundeten Ganzzahlen (nächster Texel, kein
//! Mischen), damit CPU und GPU auf dasselbe Wort greifen.

/// Der Regie-Block der God-Rays: Bildschirm-Maass, Sonnenort auf dem
/// Bildschirm (Pixel, x rechts, y unten) und die vier Knöpfe des
/// Radial-Tritts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glow {
    /// Breite des Sichtbarkeits-Schirms (Pixel).
    pub breit: u32,
    /// Hoehe des Sichtbarkeits-Schirms (Pixel).
    pub hoch: u32,
    /// Sonnenort auf dem Bildschirm (Pixel; darf ausserhalb liegen —
    /// dann scheinen die Strahlen von der Kante herein).
    pub sonne: [f32; 2],
    /// Tritte je Pixel (1..=64).
    pub stiche: u32,
    /// Wanderungs-Anteil der Reststrecke je Tritt (0.05..=1).
    pub dichte: f32,
    /// Abblendung je Tritt (0..=1) — 1 = gleichmaessig bis zur Sonne.
    pub entscheid: f32,
    /// Belichtungs-Verstaerkung des Mittels (0..=8).
    pub gewicht: f32,
}

impl Glow {
    /// Guetepruefung — jede Grenze mit Meldung; der Schirm darf ins
    /// Speicherbare reichen (bis 4 Mi Pixel), die Tuere kappt enger.
    pub fn pruefen(&self) -> Result<(), String> {
        if !(1..=2048).contains(&self.breit) || !(1..=2048).contains(&self.hoch) {
            return Err("godrays: breit/hoch muessen zwischen 1 und 2048 liegen".into());
        }
        if self.breit as u64 * self.hoch as u64 > (1 << 22) {
            return Err("godrays: Schirm uebersteigt 4 Mio Pixel".into());
        }
        if !self.sonne[0].is_finite() || !self.sonne[1].is_finite() {
            return Err("godrays: Sonnenort ist nicht endlich".into());
        }
        if !(1..=64).contains(&self.stiche) {
            return Err("godrays: stiche muss zwischen 1 und 64 liegen".into());
        }
        if !(self.dichte.is_finite() && (0.05..=1.0).contains(&self.dichte)) {
            return Err("godrays: dichte muss zwischen 0.05 und 1 liegen".into());
        }
        if !(self.entscheid.is_finite() && (0.0..=1.0).contains(&self.entscheid)) {
            return Err("godrays: entscheid muss zwischen 0 und 1 liegen".into());
        }
        if !(self.gewicht.is_finite() && (0.0..=8.0).contains(&self.gewicht)) {
            return Err("godrays: gewicht muss zwischen 0 und 8 liegen".into());
        }
        Ok(())
    }
}

/// Aus Fenstertiefe (0..=1, 1 = Hintergrund) wird der
/// Sichtbarkeits-Schirm: 1 wo der Himmel durchblickt, 0 wo Geometrie
/// steht. Die Schwelle liegt ueblicherweise knapp unter 1 (z. B.
/// 0.9999) — der Vergleich ist exakt, kein Mischen.
pub fn tiefe_zu_maske(tiefe: &[f32], breit: u32, hoch: u32, schwelle: f32) -> Vec<f32> {
    debug_assert_eq!(tiefe.len(), (breit * hoch) as usize);
    tiefe
        .iter()
        .map(|t| if *t > schwelle { 1.0 } else { 0.0 })
        .collect()
}

/// Der Radial-Tritt: je Pixel wandert ein Taster in festen Schritten
/// zur Sonne, sammelt den Masken-Wert an naechsten Texeln mit
/// geometrischer Abblendung und meldet das gewichtete Mittel mal
/// Belichtung, geklemmt auf 0..=1. Feste Auswertungs-Reihenfolge —
/// dieselbe Spur Zug um Zug in `cs_glow` (`re-wgpu/godrays.wgsl`).
pub fn gluhen(maske: &[f32], g: &Glow) -> Result<Vec<f32>, String> {
    g.pruefen()?;
    let n = (g.breit * g.hoch) as usize;
    if maske.len() != n {
        return Err(format!(
            "godrays: Maske hat {} Worte, erwartet {n}",
            maske.len()
        ));
    }
    let mut ausgabe = vec![0.0f32; n];
    let schritt = g.dichte / (g.stiche as f32);
    let bw = g.breit as f32;
    let bh = g.hoch as f32;
    for y in 0..g.hoch {
        for x in 0..g.breit {
            let mut summe = 0.0f32;
            let mut waegung = 0.0f32;
            let mut zehr = 1.0f32;
            let mut px = x as f32;
            let mut py = y as f32;
            for _i in 0..=g.stiche {
                let ix = px.round();
                let iy = py.round();
                let m = if ix >= 0.0 && iy >= 0.0 && ix < bw && iy < bh {
                    let idx = (iy as u32 as u64 * g.breit as u64 + ix as u32 as u64) as usize;
                    maske[idx].clamp(0.0, 1.0)
                } else {
                    0.0
                };
                summe += m * zehr;
                waegung += zehr;
                zehr *= g.entscheid;
                px += (g.sonne[0] - px) * schritt;
                py += (g.sonne[1] - py) * schritt;
            }
            let wert = (summe / waegung) * g.gewicht;
            ausgabe[(y * g.breit + x) as usize] = wert.clamp(0.0, 1.0);
        }
    }
    Ok(ausgabe)
}

// ── Beweise ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn regler(breit: u32, hoch: u32) -> Glow {
        Glow {
            breit,
            hoch,
            sonne: [breit as f32 * 0.5, hoch as f32 * 0.5],
            stiche: 12,
            dichte: 0.6,
            entscheid: 0.9,
            gewicht: 1.0,
        }
    }

    /// Himmel offen, aber das ganze Unten-links ist verstellt: von
    /// dort findet die Sonne keinen freien Weg — links unten muss es
    /// dunkel bleiben, auf der Sonne selbst hell.
    fn himmel_balken(breit: u32, hoch: u32) -> Vec<f32> {
        let sx = breit / 2;
        let sy = hoch / 2;
        (0..breit * hoch)
            .map(|i| {
                let y = i / breit;
                let x = i % breit;
                if y >= sy && x < sx {
                    0.0
                } else {
                    1.0
                }
            })
            .collect()
    }

    #[test]
    fn zwillinge_bitgleich() {
        let g = regler(48, 32);
        let maske = himmel_balken(48, 32);
        let a = gluhen(&maske, &g).unwrap();
        let b = gluhen(&maske, &g).unwrap();
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x.to_bits(), y.to_bits());
        }
    }

    #[test]
    fn sonne_scheint_balken_bremst() {
        let (w, h) = (48, 32);
        let g = regler(w, h);
        let maske = himmel_balken(w, h);
        let out = gluhen(&maske, &g).unwrap();
        let wert = |x: u32, y: u32| out[(y * w + x) as usize];
        // Auf der Sonnenzeile selbst: volle Helligkeit (Himmel ringsum).
        assert!(
            wert(w / 2, h / 2) > 0.9,
            "Sonnenkern {}",
            wert(w / 2, h / 2)
        );
        // Unter dem Balken, von ihm zur Sonne verstellt: klar dunkler.
        let dunkel = wert(4, h - 3);
        assert!(dunkel < 0.6, "hinter dem Balken {dunkel}");
        // Und alles bleibt in 0..=1.
        assert!(out.iter().all(|v| *v >= 0.0 && *v <= 1.0));
    }

    #[test]
    fn entfernung_daempft_monoton() {
        // Freier Himmel: entlang der Flucht durch die Sonne muss der
        // Wert mit dem Abstand zur Sonnenmitte fallen — weiter Weg,
        // mehr getretene Kante, mehr Verdinnung.
        let (w, h) = (64, 8);
        let g = Glow {
            breit: w,
            hoch: h,
            sonne: [32.0, 4.0],
            stiche: 16,
            dichte: 1.0,
            entscheid: 1.0,
            gewicht: 1.0,
        };
        let maske = vec![1.0; (w * h) as usize];
        let out = gluhen(&maske, &g).unwrap();
        let reihe: Vec<f32> = [2u32, 8, 16, 24, 30]
            .iter()
            .map(|x| out[*x as usize])
            .collect();
        for pair in reihe.windows(2) {
            assert!(pair[1] >= pair[0] - 1e-6, "fällt {reihe:?}");
        }
    }

    #[test]
    fn hueter_wehren_unfug() {
        let g = regler(8, 8);
        assert!(gluhen(&[0.0; 63], &g).is_err(), "Laengen-Wort mismatch");
        let kaputt = Glow { stiche: 0, ..g };
        assert!(gluhen(&[0.0; 64], &kaputt).is_err());
        let kaputt = Glow { dichte: 2.0, ..g };
        assert!(gluhen(&[0.0; 64], &kaputt).is_err());
        let kaputt = Glow {
            sonne: [f32::NAN, 0.0],
            ..g
        };
        assert!(gluhen(&[0.0; 64], &kaputt).is_err());
        let breit = Glow { breit: 4096, ..g };
        assert!(gluhen(&[0.0; 64], &breit).is_err(), "breit ausser Rahmen");
    }

    #[test]
    fn tiefe_sondert_himmel_ab() {
        let tiefe = [0.5f32, 1.0, 0.9999, 0.99991];
        let maske = tiefe_zu_maske(&tiefe, 4, 1, 0.9999);
        assert_eq!(maske, vec![0.0, 1.0, 0.0, 1.0]);
    }
}
