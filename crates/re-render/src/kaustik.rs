//! M25 Kiste 2 — Kaustik-Kern (f32): das wandernde Lichtmuster auf
//! dem Grund, getrieben von demselben Spektralblatt, das schon weiß,
//! wo sich Kämme ballen.
//!
//! Die Physik in einem Satz: jede Wölbung der Oberfläche bricht das
//! Sonnenlicht ein wenig mehr oder weniger weit zum Lot — Kämme
//! (negative Laplace-Krümmung) sammeln es zu hellen Adern, Mulden
//! streuen es weg und lassen dunkle Netze dazwischen. Die
//! Echtzeit-Näherung tut das in geschlossener Form: die diskrete
//! Laplace-Kurve des Blattes an der Grundstelle, multipliziert mit
//! Wassertiefe und der Brechkraft der Oberfläche
//! [`KAUSTIK_K`] = (n−1)/n, ergibt den Fokus-Faktor
//! `1 − K·d·lapl` — eine Paraxial-Schätzung, KEIN getracktes Licht
//! (die Spur dazu ist die eigene Roadmap-Box). Wo der Nenner ins
//! Negative kippt (Linienfokus jenseits der Näherung), klemmt die
//! [`KAPPE`]; das Sterben des Lichts mit der Tiefe tut der
//! bestehende rationale Beer-Fade aus [`crate::brechung`] — eine
//! Wahrheit, nicht zwei Regler: Rot weicht zuerst, Trübung dunkelt
//! alles.
//!
//! Das Muster bewegt sich von selbst: es hängt an der scrollenden
//! Kachel (Verschiebung und `zeit`-Phase des Blattes), ein eigener
//! Animations-Takt wäre Schummelei. Determinismus-Zusagen: nur
//! `+ - * /`, `min`/`max` und die bitfeste Bilinear-Mischung des
//! Ozean-Abtasters — keine Transzendenten; der WGSL-Spiegel
//! `kaustik.wgsl` (`re_wgpu::KaustikGpu`) geht Zug für Zug mit, das
//! Tor `re-wgpu/tests/kaustik.rs` beweist es.

use crate::brechung::{brechungsdurchlaessigkeit, BrechungOptik, TIEFE_MAX};
use crate::ocean::abtasten;

/// Brechkraft der Luft-Wasser-Fläche (n−1)/n ≈ 0.25 — der Anteil der
/// Oberflächen-Krümmung, der das Licht im Wasser umlenkt.
pub const KAUSTIK_K: f32 = 0.25;

/// Obergrenze des Fokus-Faktors: jenseits des Linienfokus verlässt die
/// Paraxial-Näherung die Wahrheit — die Kappe ist ihre Ehrlichkeit.
pub const KAPPE: f32 = 6.0;

/// Das Kaustik-Bild auf dem Grund: Krümmung der Haut, roher Fokus,
/// geblendete Helligkeit und die gefärbte Lichtader.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KaustikBild {
    /// Diskrete Laplace-Kurve der Oberfläche (1/m) — Kämme negativ.
    pub laplace: f32,
    /// Paraxialer Fokus-Faktor `1 − K·d·lapl` (ungeklemmt — er darf
    /// durch null sagen, wo die Näherung ihren Dienst verlässt).
    pub fokus: f32,
    /// Helligkeit des Musters: Fokus in 0..=[`KAPPE`] geblendet.
    pub helligkeit: f32,
    /// Gefärbtes Muster: Helligkeit mal Tiefen-Fade je Kanal — Rot
    /// stirbt zuerst, und mit der Trübung klingt das Netz aus.
    pub farbe: [f32; 3],
}

/// Das Sonnenmuster auf dem Grund unter (`x`, `z`): die Laplace-Kurve
/// des scrollenden Blattes (fünf Bilinear-Griffe des Ozean-Abtasters,
/// Schritt = Gitterweite) formt den Fokus, Wassertiefe `tiefe` (Meter,
/// 0..=[`TIEFE_MAX`]) skaliert ihn, und [`crate::brechung`]s
/// rationale Beer-Form färbt und dämpft. Die Feld-Wächter des
/// Abtasters (Zweierpotenz, Länge, Endlichkeit) gelten mit.
#[allow(clippy::too_many_arguments)] // die sieben Abtaster-Griffe plus Tiefe und Optik
pub fn kaustik_boden(
    hohen: &[f32],
    kanten: usize,
    laenge: f32,
    verschieb_x: f32,
    verschieb_z: f32,
    x: f32,
    z: f32,
    tiefe: f32,
    optik: &BrechungOptik,
) -> Result<KaustikBild, String> {
    optik.pruefe("kaustik")?;
    if !(tiefe.is_finite() && (0.0..=TIEFE_MAX).contains(&tiefe)) {
        return Err(format!(
            "kaustik: Wassertiefe muss zwischen 0 und {TIEFE_MAX} Metern liegen"
        ));
    }
    // Der erste Griff prüft das Blatt (Zweierpotenz, Laenge, Feld);
    // erst danach darf die Gitterweite als Nenner dienen.
    let hc = abtasten(hohen, kanten, laenge, verschieb_x, verschieb_z, x, z)?;
    let masche = laenge / kanten as f32;
    let hl = abtasten(
        hohen,
        kanten,
        laenge,
        verschieb_x,
        verschieb_z,
        x - masche,
        z,
    )?;
    let hr = abtasten(
        hohen,
        kanten,
        laenge,
        verschieb_x,
        verschieb_z,
        x + masche,
        z,
    )?;
    let hu = abtasten(
        hohen,
        kanten,
        laenge,
        verschieb_x,
        verschieb_z,
        x,
        z - masche,
    )?;
    let hd = abtasten(
        hohen,
        kanten,
        laenge,
        verschieb_x,
        verschieb_z,
        x,
        z + masche,
    )?;
    let lapl = (hl + hr + hu + hd - 4.0 * hc) / (masche * masche);
    let fokus = 1.0 - KAUSTIK_K * tiefe * lapl;
    let helligkeit = fokus.clamp(0.0, KAPPE);
    let licht = brechungsdurchlaessigkeit(tiefe, optik);
    Ok(KaustikBild {
        laplace: lapl,
        fokus,
        helligkeit,
        farbe: [
            helligkeit * licht[0],
            helligkeit * licht[1],
            helligkeit * licht[2],
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn optik() -> BrechungOptik {
        BrechungOptik::default()
    }

    #[test]
    fn ruhige_haut_gibt_nur_den_tiefen_fade() {
        // Glatte Null-Flaeche: keine Kruemmung, Fokus 1 — das Muster
        // ist bloss das sterbende Sonnenlicht.
        let feld = vec![0.0f32; 16 * 16];
        let b = kaustik_boden(&feld, 16, 100.0, 0.0, 0.0, 3.5, -7.25, 4.0, &optik()).unwrap();
        assert_eq!(b.laplace, 0.0);
        assert_eq!(b.fokus, 1.0);
        assert_eq!(b.helligkeit, 1.0);
        let l = brechungsdurchlaessigkeit(4.0, &optik());
        assert_eq!(b.farbe, l);
        // Bei null Tiefe ist alles Licht, wie es oben einfällt.
        let n = kaustik_boden(&feld, 16, 100.0, 0.0, 0.0, 0.0, 0.0, 0.0, &optik()).unwrap();
        assert_eq!(n.farbe, [1.0, 1.0, 1.0]);
    }

    #[test]
    fn kamml_ballt_und_mulde_dunkelt() {
        // Gitter-Sonde (Schritt = Masche): die Kurve ist exakt die
        // Nachbarschaft. Ein Kamm (Mitte hoch) ueberhoellt, eine
        // Mulde (Mitte tief) lasst das Muster im Schatten stehn.
        let mut feld = vec![0.0f32; 8 * 8];
        feld[3 * 8 + 3] = 1.0;
        let kamm = kaustik_boden(&feld, 8, 8.0, 0.0, 0.0, 3.0, 3.0, 4.0, &optik()).unwrap();
        assert!(
            kamm.laplace < 0.0,
            "ein Kamm kraeuselt nicht: {}",
            kamm.laplace
        );
        assert!(kamm.helligkeit > 1.0, "der Kamm ballt kein Licht");
        let mut feld = vec![0.0f32; 8 * 8];
        feld[3 * 8 + 3] = -1.0;
        let mulde = kaustik_boden(&feld, 8, 8.0, 0.0, 0.0, 3.0, 3.0, 4.0, &optik()).unwrap();
        assert!(mulde.laplace > 0.0);
        assert!(
            mulde.helligkeit < kamm.helligkeit,
            "die Mulde ist heller als der Kamm"
        );
        // Mulden-Kerne koennen ganz ins Schwarze kippen — Fokus durch
        // null bis auf null geblendet, nie darunter.
        let tiefe_mulde = kaustik_boden(&feld, 8, 8.0, 0.0, 0.0, 3.0, 3.0, 40.0, &optik()).unwrap();
        assert!(tiefe_mulde.fokus < 0.0, "die Naeherung kippt nie");
        assert_eq!(
            tiefe_mulde.helligkeit, 0.0,
            "Schwarz ist die unterste Blende"
        );
    }

    #[test]
    fn kappe_und_tod_des_lichts() {
        // Ueber dem Linienfokus klemmt die Kappe — die Paraxial-
        // Näherung tut nicht so, als traege sie mehr.
        let mut feld = vec![0.0f32; 8 * 8];
        feld[3 * 8 + 3] = 9.0;
        let b = kaustik_boden(&feld, 8, 8.0, 0.0, 0.0, 3.0, 3.0, 60.0, &optik()).unwrap();
        assert!(
            b.fokus > KAPPE,
            "der rohe Fokus muesste davonlaufen: {}",
            b.fokus
        );
        assert_eq!(b.helligkeit, KAPPE, "die Kappe klemmt nicht");
        // Und tief unten ist das Bett finster, egal wie hell die Ader
        // ueber ihm ballt: der Beer-Fade frisst das Muster.
        let tief = kaustik_boden(&feld, 8, 8.0, 0.0, 0.0, 3.0, 3.0, 2000.0, &optik()).unwrap();
        assert_eq!(tief.helligkeit, KAPPE);
        assert!(tief.farbe[0] < 0.02, "Rot lebt noch: {}", tief.farbe[0]);
        assert!(
            tief.farbe[2] < 0.1,
            "Blau sticht zu hell: {}",
            tief.farbe[2]
        );
        // Truebung laesst auch die flache Ader frueher sterben.
        let trueb = BrechungOptik {
            truebung: 0.2,
            ..BrechungOptik::default()
        };
        let milchig = kaustik_boden(&feld, 8, 8.0, 0.0, 0.0, 3.0, 3.0, 6.0, &trueb).unwrap();
        let klar = kaustik_boden(&feld, 8, 8.0, 0.0, 0.0, 3.0, 3.0, 6.0, &optik()).unwrap();
        assert!(
            milchig.farbe[1] < klar.farbe[1],
            "die Truebung dunkelt nicht"
        );
    }

    #[test]
    fn das_muster_wandelt_mit_dem_blatt() {
        // Ein wanderndes Blatt (Verschiebung) fuehrt dieselbe Kruemmung
        // an derselben Weltstelle vor — das Licht tanzt von allein.
        let mut feld = vec![0.0f32; 8 * 8];
        feld[3 * 8 + 3] = 1.0;
        let ruhig = kaustik_boden(&feld, 8, 8.0, 0.0, 0.0, 3.0, 3.0, 4.0, &optik()).unwrap();
        // Eine Masche geschoben: der Kamm steht ueber der Nachbarmasche.
        let gewandert = kaustik_boden(&feld, 8, 8.0, 1.0, 0.0, 4.0, 3.0, 4.0, &optik()).unwrap();
        assert_eq!(ruhig.laplace, gewandert.laplace, "das Blatt wandert krumm");
        // Und ein anderes Stueck des Blattes zeigt anderes Licht.
        let daneben = kaustik_boden(&feld, 8, 8.0, 0.0, 0.0, 6.0, 6.0, 4.0, &optik()).unwrap();
        assert_ne!(ruhig.laplace, daneben.laplace, "flache Welt ueberall?");
    }

    #[test]
    fn die_wchter_wachen() {
        let feld = vec![0.0f32; 16];
        assert!(kaustik_boden(&feld, 16, 100.0, 0.0, 0.0, 0.0, 0.0, -1.0, &optik()).is_err());
        assert!(kaustik_boden(&feld, 3, 100.0, 0.0, 0.0, 0.0, 0.0, 1.0, &optik()).is_err());
        let nan = [f32::NAN; 16];
        assert!(kaustik_boden(&nan, 4, 100.0, 0.0, 0.0, 0.0, 0.0, 1.0, &optik()).is_err());
        assert!(kaustik_boden(&feld, 4, 100.0, 0.0, 0.0, 2e6, 0.0, 1.0, &optik()).is_err());
        assert!(kaustik_boden(&feld, 4, 100.0, 0.0, 0.0, 0.0, 0.0, 1e9, &optik()).is_err());
        // Negative Optik-Kanaele sind ein Fehler, kein Schweigen.
        assert!(kaustik_boden(
            &feld,
            4,
            100.0,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
            &BrechungOptik {
                rot: -0.5,
                ..BrechungOptik::default()
            }
        )
        .is_err());
    }

    #[test]
    fn zweimal_gemessen_ist_bitgleich() {
        // Determinismus-Pflicht: zweimal derselbe Ruf, zweimal
        // bitgleiche Antwort.
        let mut feld = vec![0.0f32; 32 * 32];
        for i in 0..32usize {
            feld[i * 32 + (i * 7 % 32)] = (i as f32) * 0.03 - 0.4;
        }
        let a = kaustik_boden(&feld, 32, 240.0, 11.0, -6.0, 40.5, 71.25, 3.0, &optik()).unwrap();
        let b = kaustik_boden(&feld, 32, 240.0, 11.0, -6.0, 40.5, 71.25, 3.0, &optik()).unwrap();
        assert_eq!(a, b);
    }
}
