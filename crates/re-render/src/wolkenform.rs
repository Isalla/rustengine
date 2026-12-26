//! Wolkenverformung durch Wind (Wolkenkasten, erster Schlag): Wind-
//! richtung und Windstaerke treiben die Wolkendecke — die Huelle zieht
//! mit dem Winde, starke Raumwind streckt sie zu Strassen und reisst
//! Locher hinein, und ein Wirbelkern (Tief) dreht die Decke zur
//! Spiralarme-Zyklone; bei genug Drall steht im wolkenfreien Auge der
//! Tornadowolken-Trichter.
//!
//! Die Verformung ist eine Abtastverschiebung: Dichte an `p` heisst,
//! das ungestoerte Feld (Oktavenfeld aus [`crate::clouds`]) wird an
//! einem VERSCHOBENEN Punkt `q` gelesen. Reihenfolge: Wirbel (tan-
//! gentiale Scherung plus radiales Einlaufen, beides ohne Sinus —
//! nur `+ - * / sqrt`, damit der WGSL-Spiegel bitberuhigt mitgeht),
//! dann Drift mit der Weltuhr, dann Dehnung im Windrahmen, dann die
//! Riss-Blende (zweites, quer gestauchtes Noise-Feld: Schwachstellen
//! der Decke, die der Wind auffasert). Auge und Trichter sind
//! Multiplikatoren der Bewoelkung, der Trichter hebt sie im Auge
//! wieder an — der Wolkenkratzer im stormfreien Kern.
//!
//! Spiegel-Pflicht: jeder Kern hier hat eine Zug-fuer-Zug-Kopie in
//! `wolkenform.wgsl` (getrieben von `re_wgpu::WolkenformGpu`); das
//! Parity-Tor `re-wgpu/tests/wolkenform.rs` beweist beides an
//! denselben Werten. Seit dem zweiten Schlag kennt auch die Szene
//! den Wind: der Wolkenzweig von `cs_froxel` spiegelt die Verformung
//! in `wolken_dichte_wind` (Wort `wind_on` in `FogUni`), die
//! CPU-Vollspur ist `FroxelGrid::inject_with_cloud_wind`, und das
//! Parity-Tor `re-wgpu/tests/wolkenwind.rs` haelt beide Zweige auf
//! denselben Werten.

use crate::clouds::{cloud_fbm, cloud_noise, cloud_ss, CloudLayer};
use crate::sdf::V3;

/// Vorgabe des Zugfaktors: die Decke driftet mit 60 % der Windgeschwindigkeit.
pub const ZIEH_VORGABE: f32 = 0.6;
/// Obergrenze der Streckung: dreimal so lang wie quer — mehr Zerfaserung
/// traegt keine Decke.
pub const STRECKUNG_MAX: f32 = 3.0;
/// Vorgabe der Streckung.
pub const STRECKUNG_VORGABE: f32 = 1.2;
/// Obergrenze der Wirbelstaerke (rad): 3.2 rad Kern-Drall sind knapp eine
/// halbe Umdrehung Scherung — die ausserste Zyklone, die das Haus malt.
pub const STAERKE_MAX: f32 = 3.2;
/// Drall-Schwelle des Trichters: ab dieser Wirbelstaerke kann der
/// Tornadowolken-Trichter stehn (linear bis zur Kappe durchgeschaltet).
pub const DRALL_TORNADO: f32 = 2.4;
/// Obergrenze der Windkomponenten (m/s) — hoeher bläst keine Luft.
pub const WIND_MAX: f32 = 80.0;
/// Referenzwind (m/s), ab dem Streckung und Risse voll greifen.
pub const WIND_REFERENZ: f32 = 20.0;
/// Unterhalb dieses Winds (m/s) kennt die Decke keine Richtung mehr —
/// keine Streckung, keine Strassen, keine Risse.
pub const WIND_MIN: f32 = 0.05;
/// Obergrenze der Weltzeit (s) fuer die Drift — hundert Jahre.
pub const ZEIT_MAX: f64 = 1e10;
/// Spanne der Wirbelradius (m).
pub const RADIUS_MIN: f32 = 200.0;
/// Obergrenze des Wirbelradius (m).
pub const RADIUS_MAX: f32 = 50_000.0;
/// Augenradius als Bruch des Wirbelradius — innerhalb blinkt die Blende.
pub const AUGEN_BRUCH: f32 = 0.3;
/// Trichterradius als Bruch des Wirbelradius — die Schlauchbreite.
pub const TRICHTER_BRUCH: f32 = 0.12;
/// Radiales Einlaufen der Decke in den Wirbel (Bruch des Radius bei
/// voller Staerke am Kernrand) — saugt die Spiralarme nach innen.
pub const EINLAUF: f32 = 0.25;
/// Saat-Abstand des Rissfeldes gegen das Wolkenfeld.
pub const RISS_SAMEN: u32 = 913;
/// Bandlaenge der Risse (Bruch der Schicht-Skala): in Windlaenge fein,
/// quer dazu grob — darum werden die Löcher zu Strassen mit dem Winde.
pub const RISS_STRECK: f32 = 8.0;
/// Quetschung des Rissfeldes quer zum Wind.
pub const RISS_QUER: f32 = 0.25;

/// Der Wirbelkern (Tief): Zentrum, Drall, Radius und die zwei Blenden.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wirbel {
    /// Kern-x (m).
    pub x: f32,
    /// Kern-z (m).
    pub z: f32,
    /// Drall (rad, |x| <= [`STAERKE_MAX`]) — positiv dreht gegen den
    /// Uhrzeiger im (x,z)-Plan, wie der Windwechsel des Wetters.
    pub staerke: f32,
    /// Wirbelradius (m, 200..=50000) — ausserhalb ruhrt nichts.
    pub radius: f32,
    /// Augenanteil (0..=1): so viel Bewoelkung frisst der Kern —
    /// 1 legt das stormfreie Auge blank.
    pub auge: f32,
    /// Trichteranteil (0..=1): der Tornadowolken-Trichter, nur ab
    /// [`DRALL_TORNADO`] Drall durchgeschaltet.
    pub trichter: f32,
}

impl Wirbel {
    /// Nimmt Kern, Drall, Radius und Blenden ab — die Wächter halten
    /// die Spannen und die Endlichkeit.
    pub fn neu(
        x: f32,
        z: f32,
        staerke: f32,
        radius: f32,
        auge: f32,
        trichter: f32,
    ) -> Result<Self, String> {
        if !(x.is_finite() && z.is_finite()) {
            return Err("wolkenform: Wirbel-Kern ist nicht endlich".into());
        }
        if !(staerke.is_finite() && staerke.abs() <= STAERKE_MAX) {
            return Err(format!(
                "wolkenform: Wirbel-Staerke muss zwischen -{STAERKE_MAX} und {STAERKE_MAX} rad liegen"
            ));
        }
        if !(radius.is_finite() && (RADIUS_MIN..=RADIUS_MAX).contains(&radius)) {
            return Err(format!(
                "wolkenform: Wirbel-Radius muss zwischen {RADIUS_MIN} und {RADIUS_MAX} Metern liegen"
            ));
        }
        if !(auge.is_finite() && (0.0..=1.0).contains(&auge)) {
            return Err("wolkenform: Augen-Anteil muss zwischen 0 und 1 liegen".into());
        }
        if !(trichter.is_finite() && (0.0..=1.0).contains(&trichter)) {
            return Err("wolkenform: Trichter-Anteil muss zwischen 0 und 1 liegen".into());
        }
        Ok(Wirbel {
            x,
            z,
            staerke,
            radius,
            auge,
            trichter,
        })
    }
}

/// Der Wolkenwind: Windvektor und Weltzeit fuer die Drift, Zugfaktor,
/// Streckung, Rissgrad und der optionale Wirbel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wolkenwind {
    /// Wind-x (m/s).
    pub wx: f32,
    /// Wind-z (m/s).
    pub wz: f32,
    /// Weltzeit (s) — an ihr haengt die Drift, wie an den Wetterketten.
    pub zeit: f64,
    /// Zugfaktor (0..=1): Bruch der Windgeschwindigkeit, den die Decke zieht.
    pub zieh: f32,
    /// Streckung (0..=3): wie sehr Raumwind die Wolken in Windrichtung
    /// zu Strassen walzt.
    pub streckung: f32,
    /// Rissgrad (0..=1): wie tief der Wind Löcher in die Decke reisst.
    pub risse: f32,
    /// Der Wirbelkern, wenn die Zyklone mitzieht.
    pub wirbel: Option<Wirbel>,
}

impl Wolkenwind {
    /// Ein Wind ohne Wirbel — Drift, Streckung und Risse aus flachen
    /// Zahlen; die Wächter halten die Spannen.
    pub fn neu(
        wx: f32,
        wz: f32,
        zeit: f64,
        zieh: f32,
        streckung: f32,
        risse: f32,
    ) -> Result<Self, String> {
        if !(wx.is_finite() && wz.is_finite() && wx.abs() <= WIND_MAX && wz.abs() <= WIND_MAX) {
            return Err(format!(
                "wolkenform: Wind-Komponenten müssen zwischen -{WIND_MAX} und {WIND_MAX} m/s liegen"
            ));
        }
        if !(zeit.is_finite() && (0.0..=ZEIT_MAX).contains(&zeit)) {
            return Err("wolkenform: Weltzeit muss zwischen 0 und 1e10 Sekunden liegen".into());
        }
        if !(zieh.is_finite() && (0.0..=1.0).contains(&zieh)) {
            return Err("wolkenform: Zugfaktor muss zwischen 0 und 1 liegen".into());
        }
        if !(streckung.is_finite() && (0.0..=STRECKUNG_MAX).contains(&streckung)) {
            return Err(format!(
                "wolkenform: Streckung muss zwischen 0 und {STRECKUNG_MAX} liegen"
            ));
        }
        if !(risse.is_finite() && (0.0..=1.0).contains(&risse)) {
            return Err("wolkenform: Rissgrad muss zwischen 0 und 1 liegen".into());
        }
        Ok(Wolkenwind {
            wx,
            wz,
            zeit,
            zieh,
            streckung,
            risse,
            wirbel: None,
        })
    }

    /// Der Wind im Wirbel — derselbe Wächterpfad, ein Kern mehr.
    pub fn mit_wirbel(mut self, wirbel: Wirbel) -> Self {
        self.wirbel = Some(wirbel);
        self
    }
}

/// Das verformte Bild an einem Punkt: woher die Decke hier stammt
/// (`feld`), wie stark sie dreht (`drall`), was der Wind fraß (`loch`,
/// `auge`), was im Kern steht (`trichter`) und was dabei rauskam
/// (`bedeckung`, `bedeckung_roh`, `dichte`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WolkenBild {
    /// Abtast-x des unverformten Feldes (m).
    pub feld_x: f32,
    /// Abtast-z des unverformten Feldes (m).
    pub feld_z: f32,
    /// Lokaler Drall (rad) — 0 ausserhalb des Wirbels.
    pub drall: f32,
    /// Riss-Blende 0..=1 an diesem Punkt.
    pub loch: f32,
    /// Augen-Blende 0..=1 an diesem Punkt.
    pub auge: f32,
    /// Trichter-Dichte 0..=1 an diesem Punkt.
    pub trichter: f32,
    /// Verformte Bewoelkung 0..=1.
    pub bedeckung: f32,
    /// Unverformte Bewoelkung 0..=1 desselben Punktes.
    pub bedeckung_roh: f32,
    /// Dichte der Huelle am Punkt — nie über dem Schichtmaximum.
    pub dichte: f32,
}

/// Prueft die Schichtfelder, die der Kern anfasst.
fn schicht_pruefen(l: &CloudLayer) -> Result<(), String> {
    for v in [l.base_y, l.top_y, l.band, l.coverage, l.density, l.scale] {
        if !v.is_finite() {
            return Err("wolkenform: Schicht-Parameter ist nicht endlich".into());
        }
    }
    if l.scale < 1.0 || l.scale > 1_000_000.0 {
        return Err("wolkenform: Schicht-Skala muss zwischen 1 und 1000000 Metern liegen".into());
    }
    if !(l.coverage >= 0.0 && l.coverage <= 1.0) {
        return Err("wolkenform: Bewoelkungsgrad muss zwischen 0 und 1 liegen".into());
    }
    if !(l.density >= 0.0 && l.density <= 2.0) {
        return Err("wolkenform: Schicht-Dichte muss zwischen 0 und 2 liegen".into());
    }
    if l.top_y <= l.base_y {
        return Err("wolkenform: Schicht-Obergrenze muss ueber der Untergrenze liegen".into());
    }
    Ok(())
}

/// Das verformte Wolkenbild an einem Weltpunkt: Wirbel-Scherung,
/// Drift, Dehnung, Riss-Blende, Auge und Trichter — Zug fuer Zug nach
/// `wolken_ort`/`wolken_dichte` des WGSL-Spiegels.
pub fn wolken_bild(w: &Wolkenwind, schicht: &CloudLayer, p: V3) -> Result<WolkenBild, String> {
    schicht_pruefen(schicht)?;
    for v in [p[0], p[1], p[2]] {
        if !v.is_finite() {
            return Err("wolkenform: Punkt-Eingabe ist nicht endlich".into());
        }
    }
    let samen = schicht.seed;
    let sk = schicht.scale;
    let blende = schicht.coverage.max(0.02);
    // Bewoelkung eines Feldpunktes — dieselbe Blende wie `cloud_density`.
    let decke = |qx: f32, qz: f32| -> f32 {
        let fbm = cloud_fbm(qx / sk, qz / sk, samen);
        ((fbm - (1.0 - schicht.coverage)) / blende).clamp(0.0, 1.0)
    };
    let mut qx = p[0];
    let mut qz = p[2];
    let mut drall = 0.0f32;
    let mut auge = 0.0f32;
    let mut trichter = 0.0f32;
    // 1. Der Wirbel: tangentiale Scherung (Drall faellt mit f^2 zum
    //    Rand — differentielle Drehung, daraus werden Spiralarme) und
    //    radiales Einlaufen; beides ohne Sinus.
    if let Some(wv) = w.wirbel {
        let dx = p[0] - wv.x;
        let dz = p[2] - wv.z;
        let r2 = dx * dx + dz * dz;
        if r2 > 0.0 {
            let r = r2.sqrt();
            let f = (1.0 - r / wv.radius).max(0.0);
            drall = wv.staerke * f * f;
            let h = drall * r;
            let ein = EINLAUF * r * f * (wv.staerke.abs() / STAERKE_MAX);
            let hr = h / r;
            let er = ein / r;
            qx = p[0] - dz * hr - dx * er;
            qz = p[2] + dx * hr - dz * er;
        }
        let a = (1.0 - r2.sqrt() / (wv.radius * AUGEN_BRUCH)).max(0.0);
        auge = wv.auge * a * a;
        let gate =
            ((wv.staerke.abs() - DRALL_TORNADO) / (STAERKE_MAX - DRALL_TORNADO)).clamp(0.0, 1.0);
        let t = (1.0 - r2.sqrt() / (wv.radius * TRICHTER_BRUCH)).max(0.0);
        trichter = wv.trichter * gate * t * t;
    }
    // 2. Der Wind: Drift mit der Weltuhr, Dehnung im Windrahmen, Riss-
    //    blende aus dem gequetschten Zweitfeld.
    let mut loch = 0.0f32;
    let wl = (w.wx * w.wx + w.wz * w.wz).sqrt();
    if wl > WIND_MIN {
        let druck = w.zeit as f32 * w.zieh;
        qx -= w.wx * druck;
        qz -= w.wz * druck;
        let stark = (wl / WIND_REFERENZ).min(1.0);
        let strain = w.streckung * stark;
        if strain > 0.0 || w.risse > 0.0 {
            let ex = w.wx / wl;
            let ez = w.wz / wl;
            let along = ex * qx + ez * qz;
            let quer = -ez * qx + ex * qz;
            if strain > 0.0 {
                let qn = quer / (1.0 + strain);
                qx = ex * along - ez * qn;
                qz = ez * along + ex * qn;
                loch = w.risse
                    * (0.4 + 0.6 * stark)
                    * ((0.5
                        - cloud_noise(
                            along / (sk * RISS_STRECK),
                            qn / (sk * RISS_QUER),
                            samen.wrapping_add(RISS_SAMEN),
                        ))
                        * 2.0)
                        .clamp(0.0, 1.0);
            } else {
                loch = w.risse
                    * (0.4 + 0.6 * stark)
                    * ((0.5
                        - cloud_noise(
                            along / (sk * RISS_STRECK),
                            quer / (sk * RISS_QUER),
                            samen.wrapping_add(RISS_SAMEN),
                        ))
                        * 2.0)
                        .clamp(0.0, 1.0);
            }
        }
    }
    // 3. Decke lesen, Blenden legen, Schicht maschern.
    let bedeckung_roh = decke(p[0], p[2]);
    let bedeckung = (decke(qx, qz) * (1.0 - loch) * (1.0 - auge) + trichter).clamp(0.0, 1.0);
    let e = schicht.band.max(1e-3);
    let lower = cloud_ss(schicht.base_y, schicht.base_y + e, p[1]);
    let upper = 1.0 - cloud_ss(schicht.top_y - e, schicht.top_y, p[1]);
    let shell = lower * upper;
    let dichte = schicht.density * (shell * bedeckung);
    Ok(WolkenBild {
        feld_x: qx,
        feld_z: qz,
        drall,
        loch,
        auge,
        trichter,
        bedeckung,
        bedeckung_roh,
        dichte,
    })
}

/// Die verformte Dichte allein — fuer Injektion und Raster.
pub fn wolken_dichte(w: &Wolkenwind, schicht: &CloudLayer, p: V3) -> Result<f32, String> {
    Ok(wolken_bild(w, schicht, p)?.dichte)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schicht() -> CloudLayer {
        CloudLayer {
            base_y: 18.0,
            top_y: 40.0,
            band: 6.0,
            coverage: 0.5,
            density: 0.8,
            scale: 90.0,
            g: 0.6,
            ms: 0.15,
            albedo: [1.0, 1.0, 1.0],
            seed: 7,
        }
    }

    fn ruhiger_wind() -> Wolkenwind {
        Wolkenwind::neu(0.0, 0.0, 0.0, 0.6, 0.0, 0.0).unwrap()
    }

    #[test]
    fn ohne_wind_und_wirble_ist_alles_beim_alten() {
        // Identitaetsfall: ohne Wind und ohne Wirbel muss die verformte
        // Dichte BITGENAU die Huellendichte des Bestandskerns treffen.
        let w = ruhiger_wind();
        let l = schicht();
        for i in 0..200i32 {
            let x = i as f32 * 11.0 - 1000.0;
            let z = i as f32 * -7.0 + 300.0;
            let p = [x, 29.0, z];
            let b = wolken_bild(&w, &l, p).unwrap();
            assert_eq!(
                b.dichte,
                crate::clouds::cloud_density(&l, p),
                "Dichte bei {x},{z}"
            );
            assert_eq!([b.feld_x, b.feld_z], [x, z], "Abtastpunkt verrueckt");
            assert_eq!((b.drall, b.loch, b.auge, b.trichter), (0.0, 0.0, 0.0, 0.0));
            assert_eq!(b.bedeckung, b.bedeckung_roh);
        }
        // Auch ein Wind unter der Richtungsschwelle veraendert nichts.
        let w = Wolkenwind::neu(0.04, 0.0, 500.0, 0.6, 2.0, 1.0).unwrap();
        let p = [40.0, 29.0, -60.0];
        assert_eq!(
            wolken_dichte(&w, &l, p).unwrap(),
            crate::clouds::cloud_density(&l, p)
        );
    }

    #[test]
    fn wirbel_dreht_gegen_den_uhrzeiger_und_verlauft() {
        let l = schicht();
        let wv = Wirbel::neu(0.0, 0.0, 2.0, 4000.0, 0.0, 0.0).unwrap();
        let w = ruhiger_wind().mit_wirbel(wv);
        // Kern-Naehe dreht stark, Rand schwach, ausserhalb gar nicht.
        let innen = wolken_bild(&w, &l, [800.0, 29.0, 0.0]).unwrap();
        let aussen = wolken_bild(&w, &l, [3600.0, 29.0, 0.0]).unwrap();
        let frei = wolken_bild(&w, &l, [4200.0, 29.0, 0.0]).unwrap();
        assert!(
            innen.drall > aussen.drall && aussen.drall > 0.0,
            "Drall faellt nicht"
        );
        assert_eq!(frei.drall, 0.0, "ausserhalb des Wirbels dreht es");
        // Drehrichtung: das Kreuzprodukt von Radius- und Verschiebungs-
        // vektor steht positiv — gegen den Uhrzeiger, wie der Windwechsel.
        let p = [800.0f32, 29.0, 0.0];
        let b = wolken_bild(&w, &l, p).unwrap();
        let kreuz = p[0] * (b.feld_z - p[2]) - p[2] * (b.feld_x - p[0]);
        assert!(kreuz > 0.0, "Drehrichtung falsch: {kreuz}");
        // Ein gegenlaeufiger Wirbel dreht zurueck.
        let wg = Wirbel::neu(0.0, 0.0, -2.0, 4000.0, 0.0, 0.0).unwrap();
        let bg = wolken_bild(&ruhiger_wind().mit_wirbel(wg), &l, p).unwrap();
        let kreuz_g = p[0] * (bg.feld_z - p[2]) - p[2] * (bg.feld_x - p[0]);
        assert!(kreuz_g < 0.0, "Gegendrehung fehlt: {kreuz_g}");
    }

    #[test]
    fn auge_blank_und_trichter_ab_dem_drall() {
        let l = schicht();
        // Auge bei voller Blende: am Kern bleibt keine Bewoelkung.
        let wv = Wirbel::neu(0.0, 0.0, 1.6, 4000.0, 1.0, 0.0).unwrap();
        let kante = wolken_bild(&ruhiger_wind().mit_wirbel(wv), &l, [0.0, 29.0, 0.0]).unwrap();
        assert_eq!(kante.auge, 1.0);
        assert_eq!(kante.bedeckung, 0.0, "das Auge ist nicht blank");
        assert_eq!(kante.dichte, 0.0, "Auge ohne Trichter doch gefuell");
        // Trichter: unter der Drall-Schwelle steht nichts, bei voller
        // Staerke fuellt er den Kernrand bis auf das Schichtmaximum.
        let m = Wirbel::neu(0.0, 0.0, 1.0, 4000.0, 1.0, 1.0).unwrap();
        let unter = wolken_bild(&ruhiger_wind().mit_wirbel(m), &l, [0.0, 29.0, 0.0]).unwrap();
        assert_eq!(unter.trichter, 0.0, "zu friedlicher Wirbel mit Trichter");
        let v = Wirbel::neu(0.0, 0.0, STAERKE_MAX, 4000.0, 1.0, 1.0).unwrap();
        let kern = wolken_bild(&ruhiger_wind().mit_wirbel(v), &l, [0.0, 29.0, 0.0]).unwrap();
        assert!(
            (kern.trichter - 1.0).abs() < 1e-6,
            "Trichter nicht voll: {}",
            kern.trichter
        );
        assert!(kern.dichte > l.density * 0.5, "der Trichter steht duenn");
        assert!(kern.dichte <= l.density + 1e-6, "Dichte ueber dem Maximum");
        // Der Schlauch ist schmal: weit draussen steht kein Trichter.
        let draussen = wolken_bild(&ruhiger_wind().mit_wirbel(v), &l, [1000.0, 29.0, 0.0]).unwrap();
        assert_eq!(
            draussen.trichter, 0.0,
            "Trichter ueber die Breite des Schlauchs"
        );
    }

    #[test]
    fn zug_schiebt_die_decke_mit_der_weltuhr() {
        // Drift-Identitaet: bei zieh=1 steht an Punkt p zur Zeit T genau
        // das, was bei Windstille an (p - wind*T) stand — auf den Bit.
        let l = schicht();
        let w = Wolkenwind::neu(10.0, -4.0, 500.0, 1.0, 0.0, 0.0).unwrap();
        let b = wolken_bild(&w, &l, [700.0, 29.0, -450.0]).unwrap();
        let ruhe = wolken_bild(&ruhiger_wind(), &l, [-4300.0, 29.0, 1550.0]).unwrap();
        assert_eq!(b.bedeckung, ruhe.bedeckung, "die Drift tanzt aus der Spur");
        assert_eq!(b.dichte, ruhe.dichte);
        // Zug 0: die Decke steht, auch im Sturm.
        let steh = Wolkenwind::neu(10.0, -4.0, 500.0, 0.0, 0.0, 0.0).unwrap();
        let roh = wolken_bild(&ruhiger_wind(), &l, [700.0, 29.0, -450.0]).unwrap();
        let s = wolken_bild(&steh, &l, [700.0, 29.0, -450.0]).unwrap();
        assert_eq!(
            s.bedeckung, roh.bedeckung,
            "ohne Zugfaktor zieht die Decke doch"
        );
    }

    #[test]
    fn risse_reissen_strassen_und_luecken() {
        let l = CloudLayer {
            coverage: 1.0,
            ..schicht()
        };
        let ohne = Wolkenwind::neu(40.0, 0.0, 0.0, 0.0, 0.0, 0.0).unwrap();
        let mit = Wolkenwind::neu(40.0, 0.0, 0.0, 0.0, 0.0, 1.0).unwrap();
        let (mut summe_o, mut summe_m, mut max_loch) = (0.0f32, 0.0f32, 0.0f32);
        let (mut loch_punkt, mut ganz_loch) = ([0.0f32, 0.0], 0);
        for ix in 0..40 {
            for iz in 0..40 {
                let x = ix as f32 * 60.0 - 1200.0;
                let z = iz as f32 * 60.0 - 1200.0;
                let a = wolken_bild(&ohne, &l, [x, 29.0, z]).unwrap();
                let b = wolken_bild(&mit, &l, [x, 29.0, z]).unwrap();
                summe_o += a.bedeckung;
                summe_m += b.bedeckung;
                if b.loch > max_loch {
                    max_loch = b.loch;
                    loch_punkt = [x, z];
                }
                if b.loch > 0.9 {
                    ganz_loch += 1;
                    assert!(b.bedeckung < a.bedeckung, "Loch ohnewirkung an {x},{z}");
                }
            }
        }
        assert!(summe_m < summe_o, "der Risswind hellt die Decke nicht auf");
        assert!(
            max_loch > 0.5,
            "keine nennenswerte Risse: {max_loch} bei {loch_punkt:?}"
        );
        assert!(
            ganz_loch > 3,
            "kein einziges Riss-Loch im Feld: {ganz_loch}"
        );
    }

    #[test]
    fn dehnung_streckt_die_decke_zu_strassen() {
        // Volle Streckung bei Referenzwind: quer zum Wind wird das Feld
        // gequetscht — Muster, die vor der Dehnung offen waren, schliessen
        // sich zu Strassen. Die Blende bleibt in 0..=1 und die Dichte
        // unter dem Maximum.
        let l = schicht();
        let sanft = Wolkenwind::neu(20.0, 0.0, 0.0, 0.0, 0.0, 0.0).unwrap();
        let stramm = Wolkenwind::neu(20.0, 0.0, 0.0, 0.0, STRECKUNG_MAX, 0.0).unwrap();
        let (mut anders, mut ueber) = (0, 0.0f32);
        for i in 0..200 {
            let x = i as f32 * 13.0 - 1300.0;
            let z = i as f32 * -9.0 + 250.0;
            let a = wolken_bild(&sanft, &l, [x, 29.0, z]).unwrap();
            let b = wolken_bild(&stramm, &l, [x, 29.0, z]).unwrap();
            if (a.bedeckung - b.bedeckung).abs() > 1e-6 {
                anders += 1;
            }
            assert!(
                (0.0..=1.0).contains(&b.bedeckung),
                "Bedeckung laeuft ueber: {}",
                b.bedeckung
            );
            ueber = ueber.max(b.dichte - l.density);
        }
        assert!(anders > 50, "die Dehnung veraendert kaum etwas: {anders}");
        assert!(ueber <= 1e-6, "Dichte ueber dem Maximum: {ueber}");
    }

    #[test]
    fn verwegene_proben_bleiben_endlich() {
        let l = schicht();
        let wv = Wirbel::neu(0.0, 0.0, -3.0, 4000.0, 1.0, 1.0).unwrap();
        let w = Wolkenwind::neu(-30.0, 12.0, 4.2e8, 1.0, 3.0, 1.0)
            .unwrap()
            .mit_wirbel(wv);
        for i in 0..400i32 {
            let x = i as f32 * 21.0 - 4000.0;
            let z = (i * i) as f32 * -0.7 + 100.0;
            let b = wolken_bild(&w, &l, [x, 29.0, z]).unwrap();
            for v in [
                b.feld_x,
                b.feld_z,
                b.drall,
                b.loch,
                b.auge,
                b.trichter,
                b.bedeckung,
                b.dichte,
            ] {
                assert!(v.is_finite(), "unendlicher Wert im Bild: {v} bei {x},{z}");
            }
            assert!(b.dichte <= l.density + 1e-6);
        }
    }

    #[test]
    fn die_wchter_wachen() {
        assert!(Wolkenwind::neu(90.0, 0.0, 0.0, 0.6, 0.0, 0.0).is_err());
        assert!(Wolkenwind::neu(0.0, -90.0, 0.0, 0.6, 0.0, 0.0).is_err());
        assert!(Wolkenwind::neu(0.0, 0.0, -1.0, 0.6, 0.0, 0.0).is_err());
        assert!(Wolkenwind::neu(f32::NAN, 0.0, 0.0, 0.6, 0.0, 0.0).is_err());
        assert!(Wolkenwind::neu(0.0, 0.0, 0.0, 1.5, 0.0, 0.0).is_err());
        assert!(Wolkenwind::neu(0.0, 0.0, 0.0, 0.6, 4.0, 0.0).is_err());
        assert!(Wolkenwind::neu(0.0, 0.0, 0.0, 0.6, 0.0, -0.1).is_err());
        assert!(Wirbel::neu(0.0, 0.0, 4.0, 4000.0, 0.5, 0.0).is_err());
        assert!(Wirbel::neu(0.0, 0.0, 0.0, 100.0, 0.5, 0.0).is_err());
        assert!(Wirbel::neu(0.0, 0.0, 0.0, 60_000.0, 0.5, 0.0).is_err());
        assert!(Wirbel::neu(0.0, 0.0, 0.0, 4000.0, 1.2, 0.0).is_err());
        assert!(Wirbel::neu(0.0, 0.0, 0.0, 4000.0, 0.5, f32::NAN).is_err());
        // Schicht-Wächter.
        let kaputt = CloudLayer {
            scale: 0.0,
            ..schicht()
        };
        assert!(wolken_bild(&ruhiger_wind(), &kaputt, [0.0, 29.0, 0.0]).is_err());
        let verkehrt = CloudLayer {
            base_y: 50.0,
            top_y: 40.0,
            ..schicht()
        };
        assert!(wolken_bild(&ruhiger_wind(), &verkehrt, [0.0, 29.0, 0.0]).is_err());
        assert!(wolken_bild(&ruhiger_wind(), &schicht(), [f32::NAN, 29.0, 0.0]).is_err());
    }
}
