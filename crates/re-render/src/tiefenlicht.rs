//! M25 Kiste 3 — Tiefenlicht-Kern (f32): die Extinktion entlang des
//! Blickstrahls unterm Wasser und das Tiefen-Gefälle um die Kamera
//! her (Allein-Wohnort dieser Rechnung, Muster: `brechung`, dessen
//! rationale Beer-Form er wiederverwendet — eine Wahrheit, nicht
//! zwei Regler).
//!
//! Der Box-Text in Physik gesetzt: wer unterm Wasser umherblickt,
//! sieht den Grund nicht, wie er ist, sondern wieviel Licht der Weg
//! zum Grund noch durchlässt — und der Weg ist länger, wenn man
//! quer schaut als wenn man in die Felswand vor der Nase blickt.
//! Dazu kommt das Gefälle der Tiefe: Rot ist schon nach wenigen
//! Metern fort, das Übrige blaute und dunkelt, je tiefer man
//! schwimmt. Und wer den Kopf in den Nacken legt, sieht die helle
//! Haut der Oberfläche — im Snell-Fenster, dem Kegel von rund 48,6°
//! um das Lot, jenseits dessen das Wasser wie ein Spiegel den
//! finsteren Grund zeigt. Die Haus-Arithmetik: Normierung mit
//! `sqrt`, dot-artige Mittelung, `min`/`max`/`clamp` und die
//! bestehende Beer-Form — keine Transzendenten, keine neue Optik.
//!
//! Der WGSL-Spiegel `tiefenlicht.wgsl` (`re_wgpu::TiefenlichtGpu`)
//! geht Zug für Zug mit; das Parity-Tor `re-wgpu/tests/tiefenlicht.rs`
//! hält ihn fest: Nulldistanzen und Fenstersäume treffen BITGENAU,
//! krause Sonden sitzen innerhalb der FMA-Ulps.

use crate::brechung::{brechungsdurchlaessigkeit, BrechungOptik, TIEFE_MAX};

/// Kosinus des Snell-Kritikwinkels für Wasser (n = 4/3): 1/n — wer
/// flacher als dieser Neigung zur Oberfläche schaut, sieht statt
/// Himmel nur die gespiegelte Finsternis des Grunds.
pub const COS_FENSTER: f32 = 0.75;

/// Der Unterwasser-Blick durch ein Stück Wasser: was der Weg zum
/// Grund durchlässt, was die Tiefe um die Kamera her übriglässt und
/// wie hell die Haut der Oberfläche über einem steht.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TiefenBlick {
    /// Durchlässigkeit entlang des Blickstrahls (je Kanal) — der
    /// Grund kommt gedämpft ans Auge, Rot zuletzt.
    pub dampfung: [f32; 3],
    /// Umgebungslicht auf Kameratiefe (je Kanal) — mit der Tiefe
    /// blaut und dunkelt die Welt.
    pub umgebung: [f32; 3],
    /// Fenster-Faktor 0..=1: wie nah der Blick dem Lot durch die
    /// Wasseroberfläche ist (Snell-Fenster; nach unten und über den
    /// Rand hinaus: 0).
    pub fenster: f32,
    /// Die helle Haut über einem: Fenster-Faktor mal Umgebungslicht.
    pub haut: [f32; 3],
}

/// Wache ueber die Kameratiefe (0..=[`TIEFE_MAX`], endlich) — der
/// Geraete-Treiber prüft sie vor dem Schieben, damit seine Fehler
/// dieselben sind wie die des Kerns.
pub fn kamera_zulaessig(tiefe: f32) -> bool {
    tiefe.is_finite() && (0.0..=TIEFE_MAX).contains(&tiefe)
}

/// Der Blick von einer Kamera unter Wasser: `blick` ist die
/// Blickrichtung `[x,y,z]` mit y als Lot (jeder endliche Vektor außer
/// null, interne Normierung), `strecke` die Distanz zum getroffenen
/// Grund in Metern (0..=[`TIEFE_MAX`]), `tiefe` die Wassertiefe der
/// Kamera (0..=[`TIEFE_MAX`]) und `optik` dieselbe Klarheit, die
/// [`crate::brechung`] regiert. Die Extinktion skaliert der
/// bestehende rationale Beer-Fade — Trübung dunkelt alles, eine
/// Wahrheit aus einer Handvoll Sediment.
pub fn tiefen_blick(
    blick: [f32; 3],
    strecke: f32,
    tiefe: f32,
    optik: &BrechungOptik,
) -> Result<TiefenBlick, String> {
    optik.pruefe("tiefenlicht")?;
    if !(blick[0].is_finite() && blick[1].is_finite() && blick[2].is_finite()) {
        return Err("tiefenlicht: Blickrichtung nicht endlich".into());
    }
    let laenge = (blick[0] * blick[0] + blick[1] * blick[1] + blick[2] * blick[2]).sqrt();
    if laenge == 0.0 {
        return Err("tiefenlicht: Blickrichtung ist der Nullvektor".into());
    }
    if !(strecke.is_finite() && (0.0..=TIEFE_MAX).contains(&strecke)) {
        return Err(format!(
            "tiefenlicht: Blickstrecke muss zwischen 0 und {TIEFE_MAX} Metern liegen"
        ));
    }
    if !(tiefe.is_finite() && (0.0..=TIEFE_MAX).contains(&tiefe)) {
        return Err(format!(
            "tiefenlicht: Kameratiefe muss zwischen 0 und {TIEFE_MAX} Metern liegen"
        ));
    }
    let aufwaerts = blick[1] / laenge;
    // Das Snell-Fenster: linear vom Rand (COS_FENSTER) zum Lot (1) —
    // eine ehrliche Näherung der Kegelblende, kein trigonometrischer
    // Prunk. Wer waagerecht oder tiefer schaut, sieht keine Haut.
    let fenster = (aufwaerts - COS_FENSTER) / (1.0 - COS_FENSTER);
    let fenster = fenster.clamp(0.0, 1.0);
    Ok(TiefenBlick {
        dampfung: brechungsdurchlaessigkeit(strecke, optik),
        umgebung: brechungsdurchlaessigkeit(tiefe, optik),
        fenster,
        haut: [
            fenster * brechungsdurchlaessigkeit(tiefe, optik)[0],
            fenster * brechungsdurchlaessigkeit(tiefe, optik)[1],
            fenster * brechungsdurchlaessigkeit(tiefe, optik)[2],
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
    fn nach_unten_keine_haut_kein_fenster() {
        // Waagerecht und abwaerts gibt es keine helle Haut — und bei
        // null Strecke ist der Grund ungedaempft, wie er ist.
        for blick in [[0.0f32, 0.0, -1.0], [1.0, 0.0, 0.0], [0.3, -0.9, 0.4]] {
            let b = tiefen_blick(blick, 0.0, 6.0, &optik()).unwrap();
            assert_eq!(b.fenster, 0.0, "da scheint Haut, wo keine ist: {blick:?}");
            assert_eq!(b.haut, [0.0, 0.0, 0.0]);
            assert_eq!(b.dampfung, [1.0, 1.0, 1.0]);
        }
    }

    #[test]
    fn lot_durchs_fenster_malt_die_haut() {
        // Senkrecht nach oben: Fenster weit offen — bei null Tiefe
        // ist die Haut bitgenau das volle Sonnenlicht.
        let hell = tiefen_blick([0.0f32, 1.0, 0.0], 0.0, 0.0, &optik()).unwrap();
        assert_eq!(hell.fenster, 1.0);
        assert_eq!(hell.haut, [1.0, 1.0, 1.0]);
        assert_eq!(hell.umgebung, [1.0, 1.0, 1.0]);
        // Mit der Tiefe dunkelt auch die Haut — sie ist ja das
        // Umgebungslicht, nur geblendet.
        let tief = tiefen_blick([0.0f32, 1.0, 0.0], 0.0, 20.0, &optik()).unwrap();
        assert_eq!(tief.fenster, 1.0);
        assert_eq!(tief.haut, tief.umgebung);
        let u = &tief.umgebung;
        assert!(u[0] < u[2], "unten ist es nicht blauer: {u:?}");
        assert!(u[0] < 1.0 && u[2] < 1.0, "tief ist es nicht dunkler");
    }

    #[test]
    fn der_fensterrand_klemmt_wo_haerte_sitzt() {
        // Am Rand: wer flacher als der Kritik-Kosinus (1/n) zur
        // Oberflaeche schaut, sieht keine Haut — die Klemme steht
        // auf null (3/√(9+2.7²) = 0.741) —, ein Hauch steiler
        // oeffnet sie linear (3/√(9+2.6²) = 0.7536).
        let rand = tiefen_blick([0.0f32, 3.0, 2.7], 5.0, 3.0, &optik()).unwrap();
        assert_eq!(rand.fenster, 0.0);
        let knapp = tiefen_blick([0.0f32, 3.0, 2.6], 5.0, 3.0, &optik()).unwrap();
        assert!(
            knapp.fenster > 0.0 && knapp.fenster < 0.1,
            "der Rand knallt: {}",
            knapp.fenster
        );
        // Und das Umgebungslicht kennt keine Strecke — es ist die Tiefe.
        assert_eq!(
            knapp.umgebung,
            tiefen_blick([0.0, 1.0, 0.0], 0.0, 3.0, &optik())
                .unwrap()
                .umgebung
        );
    }

    #[test]
    fn laengerer_weg_stirbt_rote_zuerst() {
        // Der Quer-Blick durch 40 m Wasser verliert mehr als der
        // Blick auf die Nasenspitze — und Rot immer am meisten.
        let kurz = tiefen_blick([1.0f32, 0.0, 0.0], 1.0, 4.0, &optik()).unwrap();
        let lang = tiefen_blick([1.0f32, 0.0, 0.0], 40.0, 4.0, &optik()).unwrap();
        for k in 0..3 {
            assert!(
                lang.dampfung[k] < kurz.dampfung[k],
                "der lange Weg daempft nicht"
            );
        }
        assert!(
            lang.dampfung[0] < lang.dampfung[2],
            "Rot lebt zu lang: {:?}",
            lang.dampfung
        );
        // Milchiges Wasser frisst schneller als klares.
        let trueb = BrechungOptik {
            truebung: 0.1,
            ..BrechungOptik::default()
        };
        let milchig = tiefen_blick([1.0f32, 0.0, 0.0], 40.0, 4.0, &trueb).unwrap();
        assert!(
            milchig.dampfung[1] < lang.dampfung[1],
            "die Truebung dunkelt nicht"
        );
    }

    #[test]
    fn die_wchter_wachen() {
        assert!(tiefen_blick([0.0f32, 0.0, 0.0], 1.0, 1.0, &optik()).is_err());
        assert!(tiefen_blick([f32::NAN, 1.0, 0.0], 1.0, 1.0, &optik()).is_err());
        assert!(tiefen_blick([0.0f32, 1.0, 0.0], -1.0, 1.0, &optik()).is_err());
        assert!(tiefen_blick([0.0f32, 1.0, 0.0], 1e9, 1.0, &optik()).is_err());
        assert!(tiefen_blick([0.0f32, 1.0, 0.0], 1.0, -2.0, &optik()).is_err());
        assert!(tiefen_blick(
            [0.0f32, 1.0, 0.0],
            1.0,
            1.0,
            &BrechungOptik {
                gruen: -0.1,
                ..BrechungOptik::default()
            }
        )
        .is_err());
    }

    #[test]
    fn zweimal_geschaut_ist_bitgleich() {
        // Determinismus-Pflicht — und die Normierung macht aus
        // einem 2-fachen Vektor dieselbe Welt.
        let a = tiefen_blick([0.3f32, 1.2, -0.9], 12.5, 7.25, &optik()).unwrap();
        let b = tiefen_blick([0.3f32, 1.2, -0.9], 12.5, 7.25, &optik()).unwrap();
        assert_eq!(a, b);
        let gedehnt = tiefen_blick([0.6f32, 2.4, -1.8], 12.5, 7.25, &optik()).unwrap();
        assert_eq!(a.fenster, gedehnt.fenster);
        assert_eq!(a.haut, gedehnt.haut);
    }
}
