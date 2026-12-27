//! VSM-Türen — die virtuelle Schattenkarte wird adressierbar
//! (M18, Kiste 5, erste Halbkaelte: „Virtual Shadow Maps als Nachfolger
//! der Kaskadenschatten").
//!
//! Der Kern liegt in [`re_render::vsm`]: Seitenraster, Licht-UV-
//! Adressierung, der deterministische LRU-Einzug und die
//! kachelbegrenzte Seiten-PCF. Der zustandslose Teil — Adressierung
//! und Sicht — hat in `re-wgpu/vsm.wgsl` (`VsmGpu`) einen Zug-für-Zug-
//! Spiegel; diese Türen rechnet der Kern vor, damit Agent und Maus
//! dieselbe Zelle lesen wie das Parity-Tor.
//!
//! * `vsm.stufe` — die Maße der Karte und das Nachfolger-Maß selbst:
//!   Texel/m² der virtuellen Seite gegen die Kaskade (nah wie fern);
//! * `vsm.einzug` — der Pool unter Druck: volle Schar anforderungen
//!   durch den LRU, Nachzüge und Vertreibungen offen protokolliert;
//! * `vsm.sicht` — das Pixel-Urteil: gestellt oder verletzt, welche
//!   Kachel, welcher Texel, wie viel Sicht — Zug für Zug dieselbe
//!   Rechnung wie `cs_vsm`.
//!
//! Alle drei Türen sind zustandslos: zweimal gleiche Parameter,
//! zweimal bitgleiche Welt. Der Einzug ist reine Integer-Arithmetik,
//! die PCF reine f32-Rechnung — kein Transzendenter verfälscht einen
//! Stempel.

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use re_render::vsm::{
    adressieren, dichte_karte, dichte_kaskade, meter_pro_seite, sichtbarkeit, uv_in_seite,
    Seitentabelle, VirtuelleKarte, VERLETZT,
};
use serde_json::{json, Value};

use crate::flachwasser::zahl;
use crate::meer::stempel;
use crate::pcg::hex16;

// ── Helfer ────────────────────────────────────────────────────────────

/// Eine ganze Zahl mit Vorgabe und Hüterbereich.
fn ganzzahl(args: &Value, name: &str, vorgabe: f64, lo: f64, hi: f64) -> Result<u32, String> {
    let v = zahl(args, name, vorgabe)?;
    if !v.is_finite() || v.fract() != 0.0 || v < lo || v > hi {
        return Err(format!(
            "vsm: '{name}' muss eine ganze Zahl zwischen {lo:.0} und {hi:.0} sein"
        ));
    }
    Ok(v as u32)
}

/// Die Prüfkarte der Sicht-Tür: 16er Seiten, Bleed 2, vier Seiten,
/// vier Poolkacheln — klein genug für den Software-Adapter, groß
/// genug für Wand, Fuge und unverletzte Nachbarschaft.
fn pruefkarte() -> VirtuelleKarte {
    let k = VirtuelleKarte {
        seite: 16,
        rand: 2,
        kanten: 2,
        pool: 4,
    };
    k.pruefen().expect("Pruefkarte sitzt");
    k
}

/// Der Analytik-Pool der Sicht-Tür: Seite 0 trägt eine senkrechte
/// Wand bei `anteil` (Tiefe 0.2 links, 0.8 rechts), Seite 1 eine
/// waagrechte bei umgekehrter Teilung (0.7 unten, 0.9 oben); die
/// Seiten 2 und 3 bleiben ungestellt — ihre Empfänger sehen die
/// Himmelskante. Beide Kacheln tragen den Bleed-Rand mit demselben
/// Wandwert, damit die taps an der Seitenkante echtes Nachbarsbild
/// lesen statt Klemm-Müll.
fn analytik_pool(k: &VirtuelleKarte, t: &Seitentabelle, anteil: f32) -> Vec<f32> {
    let mut pool = vec![0.0f32; k.pool_texel()];
    let kk = k.kachel() as usize;
    for (seite, &platz) in t.platz.iter().enumerate() {
        if platz == VERLETZT {
            continue;
        }
        for row in 0..kk {
            for col in 0..kk {
                let d = match seite {
                    0 => {
                        if (col as f32) < kk as f32 * anteil {
                            0.2
                        } else {
                            0.8
                        }
                    }
                    1 => {
                        if (row as f32) >= kk as f32 * (1.0 - anteil) {
                            0.7
                        } else {
                            0.9
                        }
                    }
                    _ => 1.0,
                };
                let i = re_render::vsm::pool_index(k, platz, [col as u32, row as u32]);
                pool[i] = d;
            }
        }
    }
    pool
}

// ── Die drei Türen (Werks) ────────────────────────────────────────────

/// `vsm.stufe` — Maße und das Nachfolger-Maß.
fn stufe_werk(args: &Value) -> Result<Value, String> {
    let k = VirtuelleKarte {
        seite: ganzzahl(args, "seite", 128.0, 8.0, 1024.0)?,
        rand: ganzzahl(args, "rand", 4.0, 0.0, 512.0)?,
        kanten: ganzzahl(args, "kanten", 8.0, 2.0, 256.0)?,
        pool: ganzzahl(args, "pool", 24.0, 1.0, 4096.0)? as usize,
    };
    k.pruefen()?;
    if k.rand > k.seite / 2 {
        return Err("vsm: 'rand' darf die halbe Seitenkante nicht ueberschreiten".into());
    }
    // Die Sonne: eine Kugel von `radius` Metern, von einer 2048er
    // Kaskaden-Map gestreut (viertelgeteilt, Lambda-grob).
    let r = zahl(args, "radius", 160.0)?;
    if !(1.0..=10000.0).contains(&r) {
        return Err("vsm: 'radius' muss zwischen 1 und 10000 liegen".into());
    }
    // Die Nachfolge-Eigenschaft: eine Seite wird je Objekt gezogen,
    // ihre Weltkante ist die gewuenschte Detailtiefe — keine Kugel-
    // Teilung. `detail` ist diese Kante in Metern je Seitenfeld.
    let detail = zahl(args, "detail", 2.0)?;
    if !(0.05..=100.0).contains(&detail) {
        return Err("vsm: 'detail' muss zwischen 0.05 und 100 liegen".into());
    }
    let virtuell = dichte_karte(k.seite, detail as f32);
    let kaskade_nah = dichte_kaskade(2048, r as f32 / 4.0);
    let kaskade_fern = dichte_kaskade(2048, r as f32);
    Ok(json!({
        "seite": k.seite,
        "rand": k.rand,
        "kachel": k.kachel(),
        "kanten": k.kanten,
        "pool": k.pool,
        "virtuelle_seiten": k.virtuelle_seiten(),
        "pool_texel": k.pool_texel(),
        "raster_meter": meter_pro_seite(r as f32, k.kanten),
        "detail": detail,
        "texel_pro_qm": virtuell,
        "kaskade_nah": kaskade_nah,
        "kaskade_fern": kaskade_fern,
        "gewinn_nah": if kaskade_nah > 0.0 { virtuell / kaskade_nah } else { 0.0 },
        "gewinn_fern": if kaskade_fern > 0.0 { virtuell / kaskade_fern } else { 0.0 },
        "stempel": hex16(stempel(&[
            k.seite as f64,
            k.rand as f64,
            k.kanten as f64,
            k.pool as f64,
            detail,
            virtuell as f64,
            kaskade_fern as f64,
        ])),
    }))
}

/// `vsm.einzug` — der Pool unter Druck, das Protokoll offen.
fn einzug_werk(args: &Value) -> Result<Value, String> {
    let kanten = ganzzahl(args, "kanten", 8.0, 2.0, 64.0)?;
    let pool = ganzzahl(args, "pool", 12.0, 1.0, 1024.0)? as usize;
    let runden = ganzzahl(args, "runden", 1.0, 1.0, 16.0)?;
    let seite = ganzzahl(args, "seite", 16.0, 8.0, 1024.0)?;
    let rand = ganzzahl(args, "rand", 2.0, 0.0, 512.0)?;
    let k = VirtuelleKarte {
        seite,
        rand,
        kanten,
        pool,
    };
    k.pruefen()?;
    if k.rand > k.seite / 2 {
        return Err("vsm: 'rand' darf die halbe Seitenkante nicht ueberschreiten".into());
    }
    // Die volle Schar: jede virtuelle Seite, Runde fuer Runde —
    // uebersteigt die Schar den Pool, muss der LRU vertreiben.
    let alle: Vec<u32> = (0..k.virtuelle_seiten() as u32).collect();
    let mut t = Seitentabelle::neu(&k);
    let mut geladene = 0usize;
    let mut vertriebene = 0usize;
    for _ in 0..runden {
        let a = t.einziehen(&k, &alle);
        geladene += a.geladen.len();
        vertriebene += a.vertrieben.len();
    }
    let summe_platz: u64 = t
        .platz
        .iter()
        .map(|&p| if p == VERLETZT { 0 } else { p as u64 + 1 })
        .sum();
    Ok(json!({
        "kanten": kanten,
        "pool": pool,
        "runden": runden,
        "virtuelle_seiten": k.virtuelle_seiten(),
        "geladene": geladene,
        "vertriebene": vertriebene,
        "belegung": t.belegung(),
        "summe_platz": summe_platz,
        "stempel": hex16(stempel(&[
            kanten as f64,
            pool as f64,
            runden as f64,
            geladene as f64,
            vertriebene as f64,
            t.belegung() as f64,
            summe_platz as f64,
        ])),
    }))
}

/// `vsm.sicht` — das Pixel-Urteil, Zug für Zug wie `cs_vsm`.
fn sicht_werk(args: &Value) -> Result<Value, String> {
    let uvx = zahl(args, "uv_x", 0.3)?;
    let uvy = zahl(args, "uv_y", 0.4)?;
    if !uvx.is_finite() || !uvy.is_finite() || uvx < -1.0 || uvx > 2.0 || uvy < -1.0 || uvy > 2.0 {
        return Err("vsm: 'uv_x' und 'uv_y' müssen zwischen -1 und 2 liegen".into());
    }
    let referenz = zahl(args, "referenz", 0.5)?;
    if !((0.0..=1.0).contains(&referenz)) {
        return Err("vsm: 'referenz' muss zwischen 0 und 1 liegen".into());
    }
    let anteil = zahl(args, "anteil", 0.5)?;
    if !((0.05..=0.95).contains(&anteil)) {
        return Err("vsm: 'anteil' muss zwischen 0.05 und 0.95 liegen".into());
    }
    let k = pruefkarte();
    let mut t = Seitentabelle::neu(&k);
    t.einziehen(&k, &[0, 1]); // Seiten 2 und 3 bleiben unverletzt
    let pool = analytik_pool(&k, &t, anteil as f32);
    let uv = [uvx as f32, uvy as f32];
    let ad = adressieren(&k, &t, uv);
    let (gestellt, platz, texel) = match &ad {
        Some(a) => (true, a.platz, a.texel),
        None => (false, VERLETZT, [0, 0]),
    };
    let sicht = match uv_in_seite(&k, uv) {
        Some(u) => sichtbarkeit(&pool, &k, ad.as_ref(), u, referenz as f32),
        None => 1.0,
    };
    Ok(json!({
        "uv": [uvx, uvy],
        "referenz": referenz,
        "anteil": anteil,
        "gestellt": gestellt,
        "platz": platz,
        "texel": texel,
        "sicht": sicht,
        "stempel": hex16(stempel(&[
            platz as f64,
            texel[0] as f64,
            texel[1] as f64,
            sicht as f64,
            anteil,
        ])),
    }))
}

// ── Türen an die Naht ─────────────────────────────────────────────────

/// Hängt die virtuelle Schattenkarte an die Naht — drei Türen unter
/// `vsm.`, alle zustandslos, alle Zwillinge bitgleich.
pub fn register_vsm_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "vsm.stufe",
            "Die Maße der virtuellen Schattenkarte (M18 Kiste 5): 'seite' (8..=1024, Vorgabe 128 Texel je Seitenkante), 'rand' (Bleed, Vorgabe 4), 'kanten' (2..=256 Seiten je Achse, Vorgabe 8), 'pool' (1..=4096 physische Kacheln, Vorgabe 24), 'radius' (Sonnenkugel 1..=10000 m, Vorgabe 160) und 'detail' (Weltkante je gezogener Seite, 0.05..=100 m, Vorgabe 2) — meldet 'kachel', 'virtuelle_seiten', 'pool_texel', 'raster_meter' und das Nachfolger-Maß: 'texel_pro_qm' der seitenweise gezogenen Karte gegen 'kaskade_nah' und 'kaskade_fern' (konstant gegen quadratisch fallend) samt 'gewinn_nah', 'gewinn_fern' und 'stempel'; zweimal gleiche Parameter, zweimal bitgleich",
            json!({ "typ": "object", "felder": {
                "seite": { "typ": "number" },
                "rand": { "typ": "number" },
                "kanten": { "typ": "number" },
                "pool": { "typ": "number" },
                "radius": { "typ": "number" },
                "detail": { "typ": "number" }
            } }),
        ),
        |args| stufe_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "vsm.einzug",
            "Der Pool unter Druck (M18 Kiste 5): 'kanten' (2..=64, Vorgabe 8), 'pool' (1..=1024, Vorgabe 12), 'runden' (1..=16 Sweeps ueber alle Seiten, Vorgabe 1), 'seite'/'rand' wie bei `vsm.stufe` — meldet 'geladene' Nachzuege, 'vertriebene' Seiten (LRU, Index bricht Gleichheit), 'belegung', 'summe_platz' der Endtabellee und 'stempel'; der Verlust steht offen im Protokoll, kein Nachzug bleibt erzaehlt, zweimal gleiche Parameter, zweimal bitgleich",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "pool": { "typ": "number" },
                "runden": { "typ": "number" },
                "seite": { "typ": "number" },
                "rand": { "typ": "number" }
            } }),
        ),
        |args| einzug_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "vsm.sicht",
            "Das Pixel-Urteil der virtuellen Karte (M18 Kiste 5, Zug-fuer-Zug wie `cs_vsm`): 'uv_x'/'uv_y' (Licht-UV 0..1, Vorgabe 0.3/0.4), 'referenz' (Empfaenger-Tiefe 0..=1, Vorgabe 0.5) und 'anteil' (Wandlage der Pruefkachel 0.05..=0.95, Vorgabe 0.5) — auf der Pruefkarte (Seite 16, Rand 2, kanten 2, pool 4; Seiten 0 und 1 gestellt, 2 und 3 unverletzt) meldet die Tuere 'gestellt', 'platz', 'texel' und 'sicht' (kachelbegrenzter 3x3-PCF) samt 'stempel'; dieselbe Rechnung schreibt der Compute-Spiegel in dieselben Zellen, zweimal gleiche Parameter, zweimal bitgleich",
            json!({ "typ": "object", "felder": {
                "uv_x": { "typ": "number" },
                "uv_y": { "typ": "number" },
                "referenz": { "typ": "number" },
                "anteil": { "typ": "number" }
            } }),
        ),
        |args| sicht_werk(&args),
    );
}

/// Der Deskriptor der VSM-Stufe: alle Türen unter `vsm.`.
pub fn vsm_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-vsm".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "vsm.".into(),
        summary: "Türen der virtuellen Schattenkarte: Maße und \
                  Nachfolger-Maß (konstante Texeldichte gegen die \
                  quadratisch fallende Kaskade), der LRU-Einzug mit \
                  offenem Vertreibungs-Protokoll und das Pixel-Urteil \
                  (Adressierung, Kachel-PCF) als Zug-für-Zug-Referenz \
                  des Compute-Spiegels — zustandslos, bitstabil"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): die `vsm.*`-Türen. Reine
/// Rechnungen ohne eigenen Zustand — die Karte lebt in der Anfrage.
pub struct VsmPlugin {
    desc: PluginDescriptor,
}

impl VsmPlugin {
    pub fn new() -> Self {
        Self {
            desc: vsm_descriptor(),
        }
    }
}

impl Default for VsmPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl EnginePlugin for VsmPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_vsm_tools(&mut seam);
        Ok(())
    }
}

// ── Beweise ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hueter_wehren_unfug() {
        assert!(stufe_werk(&json!({ "seite": 4 })).is_err());
        assert!(stufe_werk(&json!({ "kanten": 1 })).is_err());
        assert!(stufe_werk(&json!({ "pool": 0 })).is_err());
        assert!(stufe_werk(&json!({ "rand": 100, "seite": 16 })).is_err());
        assert!(einzug_werk(&json!({ "kanten": 0 })).is_err());
        assert!(einzug_werk(&json!({ "runden": 20 })).is_err());
        assert!(sicht_werk(&json!({ "uv_x": 3.0 })).is_err());
        assert!(sicht_werk(&json!({ "referenz": 1.5 })).is_err());
        assert!(sicht_werk(&json!({ "anteil": 0.0 })).is_err());
    }

    #[test]
    fn zwillinge_bitgleich() {
        type Ruft = (fn(&Value) -> Result<Value, String>, Value);
        let ruft: [Ruft; 6] = [
            (stufe_werk, json!({ "kanten": 6, "pool": 10 })),
            (stufe_werk, json!({})),
            (einzug_werk, json!({ "kanten": 5, "pool": 7, "runden": 2 })),
            (einzug_werk, json!({})),
            (
                sicht_werk,
                json!({ "uv_x": 0.25, "uv_y": 0.75, "referenz": 0.3 }),
            ),
            (sicht_werk, json!({})),
        ];
        for (tuer, args) in ruft {
            let a = tuer(&args).unwrap();
            let b = tuer(&args).unwrap();
            assert_eq!(a.to_string(), b.to_string(), "Zwillinge divergieren: {a}");
        }
    }

    #[test]
    fn sicht_urteilt_wie_der_kern() {
        // Wandhalbierung bei 0.5: tief links in der Wand (uv 0.1 ->
        // Seiten-x 0.2) dunkel, vor ihr hell — Seite 0 liegt bei
        // uv < 0.5.
        let dunkel = sicht_werk(&json!({ "uv_x": 0.1, "uv_y": 0.1, "referenz": 0.5 })).unwrap();
        let hell = sicht_werk(&json!({ "uv_x": 0.1, "uv_y": 0.1, "referenz": 0.1 })).unwrap();
        assert!(dunkel["gestellt"].as_bool().unwrap());
        assert!(
            dunkel["sicht"].as_f64().unwrap() < 0.05,
            "Wand wird durchlaessig: {dunkel}"
        );
        assert!(
            hell["sicht"].as_f64().unwrap() > 0.95,
            "Wand steht im Licht: {hell}"
        );
        // Unverletzte Seite (uv >= 0.5 AND uv_y >= 0.5): Himmelskante.
        let leer = sicht_werk(&json!({ "uv_x": 0.9, "uv_y": 0.9 })).unwrap();
        assert!(!leer["gestellt"].as_bool().unwrap());
        assert_eq!(leer["sicht"].as_f64().unwrap(), 1.0);
        assert_eq!(leer["platz"].as_u64().unwrap(), u32::MAX as u64);
    }

    #[test]
    fn einzug_protokolliert_den_druck() {
        // 8x8 = 64 Seiten durch 12 Kacheln: jede Runde muss vertreiben.
        let v = einzug_werk(&json!({ "kanten": 8, "pool": 12, "runden": 1 })).unwrap();
        assert_eq!(v["geladene"].as_u64().unwrap(), 64);
        assert_eq!(v["vertriebene"].as_u64().unwrap(), 64 - 12);
        assert_eq!(v["belegung"].as_u64().unwrap(), 12);
        // Gemuetlicher Fall: alles passt, kein Vertreibungslaut.
        let v = einzug_werk(&json!({ "kanten": 3, "pool": 12 })).unwrap();
        assert_eq!(v["vertriebene"].as_u64().unwrap(), 0);
    }

    #[test]
    fn goldstempel_sitzen() {
        // Die genagelten Stempel der drei Beweis-Rufe (2026-12-17,
        // x86_64): aendert sich ein Wort, meldet das Tor Alarm.
        let stufe = stufe_werk(&json!({})).unwrap();
        assert_eq!(stufe["stempel"], "e2b0bca05a99267e");
        let einzug = einzug_werk(&json!({})).unwrap();
        assert_eq!(einzug["stempel"], "e8d9237873a14889");
        let sicht = sicht_werk(&json!({})).unwrap();
        assert_eq!(sicht["stempel"], "903ae74a6a02459f");
    }
}
