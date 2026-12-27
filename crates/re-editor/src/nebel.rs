//! Nebel-Türen — die Volumetrics-Stufe wird adressierbar
//! (M18, Kiste 2: „Volumetrischer Nebel mit Lichtschächten").
//!
//! Der Kern liegt längst im Land: [`re_render::froxel`] (Raster,
//! Injektion, Marsch, Kegel-Schächte, Zeitmittelung) und seit dieser
//! Kiste [`re_render::godrays`] (der Radial-Tritt als Web-Boden) samt
//! Zug-für-Zug-Spiegeln in `re-wgpu`. Was fehlte, war die Ansprache:
//! * die **Treppen-Regel** — volle Stufe auf dem Desktop, halbes
//!   Raster plus Zeitmittelung im Browser, God-Rays als Boden — jetzt
//!   reine Funktion [`re_render::froxel::stufe_fuer`] unter der Tür
//!   `nebel.stufe`;
//! * **Feld, Strahl, Schacht** — `nebel.feld` gültet das Nebelfeld,
//!   `nebel.strahl` marschiert einen Kamerastrahl durch die CPU-
//!   Referenz, `nebel.schacht` stellt einen Kegel-Produzenten daneben
//!   und misst den Gewinn;
//! * das **Leuchten** — `nebel.godrays` rechnet den Radial-Tritt auf
//!   einem verdeckten Himmelsschirm.
//!
//! Kupplung an die Weltuhr (Kiste 1): gibt der Anfrager `zeit`, holt
//! sich der Strahl die Sonnenrichtung von [`crate::weltuhr::sonne`]
//! und dimmt die Sonnenglut mit der Höhe — nachts stirbt der
//! Sonnenanteil ehrlich auf null.
//!
//! Wie das Meer sind alle fünf Türen zustandslos: zweimal gleiche
//! Parameter, zweimal bitgleiche Welt. Die f64 der JSON-Welt fallen
//! für die Kern-Spur zu f32 — dieselbe Rundung, dieselbe Tür.

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use re_render::camera::Camera;
use re_render::froxel::{FogField, FogSpot, FroxelGrid, Stufe};
use re_render::godrays::{gluhen, Glow};
use serde_json::{json, Value};

use crate::flachwasser::zahl;
use crate::meer::stempel;
use crate::pcg::hex16;
use crate::wetter::TAGE_SEK;

/// Sekunden im Schaltjahr — dieselbe Frist wie die Weltuhr; auch der
/// Nebel altert nicht jenseits des Jahres.
const ZEIT_MAX_S: f64 = 366.0 * TAGE_SEK;

// ── Helfer ────────────────────────────────────────────────────────────

/// Drei Zahlen aus dem Anfrage-Objekt (Vektor oder fehlt → Vorgabe).
fn drei(args: &Value, name: &str, vorgabe: [f64; 3]) -> Result<[f64; 3], String> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(vorgabe),
        Some(v) => {
            let a = v
                .as_array()
                .ok_or_else(|| format!("nebel: '{name}' braucht drei Zahlen"))?;
            if a.len() != 3 {
                return Err(format!("nebel: '{name}' braucht drei Zahlen"));
            }
            let mut out = [0.0f64; 3];
            for (slot, w) in out.iter_mut().zip(a) {
                *slot = w
                    .as_f64()
                    .ok_or_else(|| format!("nebel: '{name}' keine Zahl"))?;
            }
            if !out.iter().all(|v| v.is_finite()) {
                return Err(format!("nebel: '{name}' nicht endlich"));
            }
            Ok(out)
        }
    }
}

/// Eine Farbe (drei Kanäle, je 0..=4) — Vorgabe oder Anfrage.
fn farbe(args: &Value, name: &str, vorgabe: [f32; 3]) -> Result<[f32; 3], String> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(vorgabe),
        Some(_) => {
            let raw = drei(
                args,
                name,
                [vorgabe[0] as f64, vorgabe[1] as f64, vorgabe[2] as f64],
            )?;
            let out = [raw[0] as f32, raw[1] as f32, raw[2] as f32];
            if out.iter().any(|v| !(0.0..=4.0).contains(v)) {
                return Err(format!("nebel: '{name}' außer 0..=4"));
            }
            Ok(out)
        }
    }
}

/// Ein logischer Schalter mit Vorgabe.
fn schalter(args: &Value, name: &str, vorgabe: bool) -> Result<bool, String> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(vorgabe),
        Some(v) => v
            .as_bool()
            .ok_or_else(|| format!("nebel: '{name}' kein logischer Wert")),
    }
}

/// Normieren für die GPU-Spur — Nullvektor wird die Vorgabe-Richtung.
fn norm(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l.is_finite() && l > 1e-7 {
        [v[0] / l, v[1] / l, v[2] / l]
    } else {
        [0.0, 1.0, 0.0]
    }
}

/// Das Nebelfeld aus der Anfrage — Grenzen mit Meldung, Vorgabe ist
/// ein klares Meereslicht-Feld (Ebene 0, dunstig, sanft nach vorn
/// streuend).
fn feld_aus(args: &Value) -> Result<FogField, String> {
    let ebene = zahl(args, "ebene", 0.0)?;
    let dichte = zahl(args, "dichte", 0.05)?;
    let falloff = zahl(args, "falloff", 0.1)?;
    let extinktion = zahl(args, "extinktion", 1.0)?;
    let phase = zahl(args, "phase_g", 0.3)?;
    let sonne = zahl(args, "sonnenkraft", 2.0)?;
    let anfang = zahl(args, "anfang", 0.0)?;
    let ende = zahl(args, "ende", 2000.0)?;
    for (name, wert) in [
        ("ebene", ebene),
        ("dichte", dichte),
        ("falloff", falloff),
        ("extinktion", extinktion),
        ("phase_g", phase),
        ("sonnenkraft", sonne),
        ("anfang", anfang),
        ("ende", ende),
    ] {
        if !wert.is_finite() {
            return Err(format!("nebel: '{name}' nicht endlich"));
        }
    }
    if !(0.0..=10.0).contains(&dichte) {
        return Err("nebel: 'dichte' muss zwischen 0 und 10 liegen".into());
    }
    if !(0.0..=10.0).contains(&falloff) {
        return Err("nebel: 'falloff' muss zwischen 0 und 10 liegen".into());
    }
    if !(0.0..=10.0).contains(&extinktion) {
        return Err("nebel: 'extinktion' muss zwischen 0 und 10 liegen".into());
    }
    if !(-0.95..=0.95).contains(&phase) {
        return Err("nebel: 'phase_g' muss zwischen -0.95 und 0.95 liegen".into());
    }
    if !(0.0..=100.0).contains(&sonne) {
        return Err("nebel: 'sonnenkraft' muss zwischen 0 und 100 liegen".into());
    }
    if !(0.0..=100_000.0).contains(&ebene) || !(0.0..=100_000.0).contains(&(-ebene)) {
        return Err("nebel: 'ebene' außer Rahmen (±100000)".into());
    }
    if !(0.0..=100_000.0).contains(&anfang) || !(0.0..=100_000.0).contains(&ende) || ende <= anfang
    {
        return Err("nebel: 'anfang' < 'ende', beide in 0..=100000".into());
    }
    Ok(FogField {
        plane_y: ebene as f32,
        base_density: dichte as f32,
        falloff: falloff as f32,
        extinction: extinktion as f32,
        albedo: farbe(args, "albedo", [0.8, 0.85, 0.9])?,
        ambient: farbe(args, "ambient", [0.05, 0.06, 0.08])?,
        phase_g: phase as f32,
        sun_intensity: sonne as f32,
        fog_start: anfang as f32,
        fog_end: ende as f32,
    })
}

/// Die Kamera der Kern-Spur: Auge, Blickpunkt, Öffnung, Format —
/// Achsen wie im Editor (x Ost, y Oben, z Nord).
fn kamera_aus(args: &Value) -> Result<Camera, String> {
    let eye = drei(args, "auge", [0.0, 1.7, 6.0])?;
    let target = drei(args, "blick", [0.0, 1.0, -10.0])?;
    let dx = eye[0] - target[0];
    let dy = eye[1] - target[1];
    let dz = eye[2] - target[2];
    if dx * dx + dy * dy + dz * dz < 1e-6 {
        return Err("nebel: 'blick' darf nicht auf dem 'auge' sitzen".into());
    }
    let fovy = zahl(args, "fov", std::f64::consts::FRAC_PI_3)?;
    if !(0.2..=2.5).contains(&fovy) {
        return Err("nebel: 'fov' (Bogenmaß) muss zwischen 0.2 und 2.5 liegen".into());
    }
    let aspect = zahl(args, "format", 16.0 / 9.0)?;
    if !(0.1..=10.0).contains(&aspect) {
        return Err("nebel: 'format' muss zwischen 0.1 und 10 liegen".into());
    }
    Ok(Camera::perspective(
        glam::Vec3::new(eye[0] as f32, eye[1] as f32, eye[2] as f32),
        glam::Vec3::new(target[0] as f32, target[1] as f32, target[2] as f32),
        glam::Vec3::Y,
        fovy as f32,
        aspect as f32,
    ))
}

/// Raster-Achsen und Sichttiefe der Referenz — klein genug für jeden
/// Anfrager, groß genug für eine echte Marsch-Spur.
fn raster_aus(args: &Value) -> Result<(u32, u32, u32, f32), String> {
    let fx = zahl(args, "raster_x", 24.0)?;
    let fy = zahl(args, "raster_y", 14.0)?;
    let fz = zahl(args, "raster_z", 24.0)?;
    let fern = zahl(args, "fern", 1000.0)?;
    for (name, wert) in [("raster_x", fx), ("raster_y", fy), ("raster_z", fz)] {
        if !(2.0..=128.0).contains(&wert) {
            return Err(format!("nebel: '{name}' muss zwischen 2 und 128 liegen"));
        }
    }
    if !(10.0..=20_000.0).contains(&fern) {
        return Err("nebel: 'fern' muss zwischen 10 und 20000 liegen".into());
    }
    Ok((fx as u32, fy as u32, fz as u32, fern as f32))
}

/// Die Sonne des Strahls: Vorgabe-Richtung oder — mit `zeit` — der
/// Sonnenstrahl der Weltuhr, dessen Höhe die Sonnenglut dimmt.
fn sonne_aus(args: &Value, feld: &mut FogField) -> Result<([f32; 3], &'static str), String> {
    match args.get("zeit") {
        None | Some(Value::Null) => {
            let raw = drei(args, "sonne_richtung", [0.45, 0.82, 0.35])?;
            Ok((
                norm([raw[0] as f32, raw[1] as f32, raw[2] as f32]),
                "vorgabe",
            ))
        }
        Some(v) => {
            let zeit = v.as_f64().ok_or("nebel: 'zeit' keine Zahl")?;
            if !zeit.is_finite() || zeit.abs() > ZEIT_MAX_S {
                return Err("nebel: 'zeit' außerhalb des Schaltjahres".into());
            }
            let so = crate::weltuhr::sonne(zeit, &crate::weltuhr::Satz::default())?;
            let richtung = [
                so.richtung[0] as f32,
                so.richtung[1] as f32,
                so.richtung[2] as f32,
            ];
            let dimmung = so.hoehe.max(0.0) as f32;
            feld.sun_intensity *= dimmung;
            Ok((richtung, "weltuhr"))
        }
    }
}

// ── Die fünf Türen (Werks) ────────────────────────────────────────────

/// `nebel.stufe` — die Treppen-Regel als Antwort.
fn stufe_werk(args: &Value) -> Result<Value, String> {
    let browser = schalter(args, "browser", false)?;
    let volumen = schalter(args, "volumen", true)?;
    let breit = zahl(args, "breit", 1920.0)?;
    let hoch = zahl(args, "hoch", 1080.0)?;
    if !breit.is_finite() || !hoch.is_finite() || breit < 1.0 || breit > 1_000_000.0 {
        return Err("nebel: 'breit' muss zwischen 1 und 1000000 liegen".into());
    }
    if hoch < 1.0 || hoch > 1_000_000.0 {
        return Err("nebel: 'hoch' muss zwischen 1 und 1000000 liegen".into());
    }
    let n = re_render::froxel::stufe_fuer(browser, volumen, breit as u32, hoch as u32);
    let name = match n.stufe {
        Stufe::Voll => "voll",
        Stufe::Halb => "halb",
        Stufe::Boden => "boden",
    };
    let werte = [
        n.grid[0] as f64,
        n.grid[1] as f64,
        n.grid[2] as f64,
        n.alpha as f64,
    ];
    Ok(json!({
        "stufe": name,
        "grid": [n.grid[0], n.grid[1], n.grid[2]],
        "zeit": n.zeit,
        "alpha": n.alpha,
        "godrays": n.godrays,
        "stempel": hex16(stempel(&werte)),
    }))
}

/// `nebel.feld` — das Nebelfeld gültig echoen.
fn feld_werk(args: &Value) -> Result<Value, String> {
    let f = feld_aus(args)?;
    let werte: Vec<f64> = vec![
        f.plane_y as f64,
        f.base_density as f64,
        f.falloff as f64,
        f.extinction as f64,
        f.albedo[0] as f64,
        f.albedo[1] as f64,
        f.albedo[2] as f64,
        f.ambient[0] as f64,
        f.ambient[1] as f64,
        f.ambient[2] as f64,
        f.phase_g as f64,
        f.sun_intensity as f64,
        f.fog_start as f64,
        f.fog_end as f64,
    ];
    Ok(json!({
        "feld": {
            "ebene": f.plane_y, "dichte": f.base_density, "falloff": f.falloff,
            "extinktion": f.extinction,
            "albedo": [f.albedo[0], f.albedo[1], f.albedo[2]],
            "ambient": [f.ambient[0], f.ambient[1], f.ambient[2]],
            "phase_g": f.phase_g, "sonnenkraft": f.sun_intensity,
            "anfang": f.fog_start, "ende": f.fog_end,
        },
        "stempel": hex16(stempel(&werte)),
    }))
}

/// `nebel.strahl` — ein Marsch durch die CPU-Referenz.
fn strahl_werk(args: &Value) -> Result<Value, String> {
    let mut feld = feld_aus(args)?;
    let cam = kamera_aus(args)?;
    let (fx, fy, fz, fern) = raster_aus(args)?;
    let abstand = zahl(args, "abstand", 0.4 * fern as f64)?;
    if !abstand.is_finite() || !(0.05..=fern as f64).contains(&abstand) {
        return Err(format!(
            "nebel: 'abstand' muss zwischen 0.05 und {fern} liegen"
        ));
    }
    let (sonne, quelle) = sonne_aus(args, &mut feld)?;
    let mut g = FroxelGrid::new(fx, fy, fz, fern);
    g.inject(&feld, &[], &cam, sonne);
    let (sc, t) = g.march((0.0, 0.0), abstand as f32);
    let werte = [sc[0] as f64, sc[1] as f64, sc[2] as f64, t as f64];
    Ok(json!({
        "inscatter": [sc[0], sc[1], sc[2]],
        "transmittanz": t,
        "sonne": quelle,
        "raster": [fx, fy, fz],
        "fern": fern,
        "abstand": abstand,
        "stempel": hex16(stempel(&werte)),
    }))
}

/// `nebel.schacht` — derselbe Marsch mit einem Kegel-Produzenten,
/// dazu der Betrag ohne ihn: der Gewinn ist die Lichtschacht-Post.
fn schacht_werk(args: &Value) -> Result<Value, String> {
    let mut feld = feld_aus(args)?;
    let cam = kamera_aus(args)?;
    let (fx, fy, fz, fern) = raster_aus(args)?;
    let abstand = zahl(args, "abstand", 0.4 * fern as f64)?;
    if !abstand.is_finite() || !(0.05..=fern as f64).contains(&abstand) {
        return Err(format!(
            "nebel: 'abstand' muss zwischen 0.05 und {fern} liegen"
        ));
    }
    let (sonne, quelle) = sonne_aus(args, &mut feld)?;
    let pos = drei(args, "schacht_pos", [0.0, 18.0, -40.0])?;
    let roh = drei(args, "schacht_richtung", [0.0, -0.35, -1.0])?;
    let inner = zahl(args, "schacht_inner", 0.965)?;
    let aussen = zahl(args, "schacht_aussen", 0.90)?;
    let reichweite = zahl(args, "schacht_reichweite", 80.0)?;
    let sterke = zahl(args, "schacht_sterke", 300.0)?;
    if !(0.5..=0.999).contains(&inner) {
        return Err("nebel: 'schacht_inner' muss zwischen 0.5 und 0.999 liegen".into());
    }
    if !(0.0..=0.999).contains(&aussen) || aussen >= inner {
        return Err(
            "nebel: 'schacht_aussen' muss in 0..=0.999 und unter 'schacht_inner' liegen".into(),
        );
    }
    if !(1.0..=5000.0).contains(&reichweite) {
        return Err("nebel: 'schacht_reichweite' muss zwischen 1 und 5000 liegen".into());
    }
    if !(0.0..=100_000.0).contains(&sterke) {
        return Err("nebel: 'schacht_sterke' muss zwischen 0 und 100000 liegen".into());
    }
    let spot = FogSpot {
        pos: [pos[0] as f32, pos[1] as f32, pos[2] as f32],
        dir: norm([roh[0] as f32, roh[1] as f32, roh[2] as f32]),
        cos_inner: inner as f32,
        cos_outer: aussen as f32,
        range: reichweite as f32,
        color: farbe(args, "schacht_farbe", [1.0, 0.85, 0.6])?,
        intensity: sterke as f32,
    };
    // Zweimal marschieren: mit und ohne Kegel — die Differenz ist der
    // Schacht, den die Tür verspricht.
    let mut mit = FroxelGrid::new(fx, fy, fz, fern);
    mit.inject_with_spots(&feld, &[], &[spot], &cam, sonne);
    let mut leer = FroxelGrid::new(fx, fy, fz, fern);
    leer.inject(&feld, &[], &cam, sonne);
    let (sc, t) = mit.march((0.0, 0.0), abstand as f32);
    let (sc0, _) = leer.march((0.0, 0.0), abstand as f32);
    let werte = [
        sc[0] as f64,
        sc[1] as f64,
        sc[2] as f64,
        t as f64,
        sc0[0] as f64,
        sc0[1] as f64,
        sc0[2] as f64,
    ];
    Ok(json!({
        "inscatter": [sc[0], sc[1], sc[2]],
        "transmittanz": t,
        "ohne_schacht": [sc0[0], sc0[1], sc0[2]],
        "sonne": quelle,
        "schacht": {
            "pos": spot.pos, "richtung": spot.dir,
            "cos_inner": spot.cos_inner, "cos_outer": spot.cos_outer,
            "reichweite": spot.range,
            "farbe": [spot.color[0], spot.color[1], spot.color[2]],
            "sterke": spot.intensity,
        },
        "stempel": hex16(stempel(&werte)),
    }))
}

/// `nebel.godrays` — der Radial-Tritt auf einem Verstellschirm.
fn glueh_werk(args: &Value) -> Result<Value, String> {
    let breit = zahl(args, "breit", 64.0)?;
    let hoch = zahl(args, "hoch", 48.0)?;
    if !breit.is_finite()
        || !hoch.is_finite()
        || !(1.0..=256.0).contains(&breit)
        || !(1.0..=256.0).contains(&hoch)
    {
        return Err("nebel: 'breit' und 'hoch' müssen zwischen 1 und 256 liegen".into());
    }
    let (w, h) = (breit as u32, hoch as u32);
    let sx = zahl(args, "sonne_x", (w / 2) as f64)?;
    let sy = zahl(args, "sonne_y", (h / 2) as f64)?;
    let g = Glow {
        breit: w,
        hoch: h,
        sonne: [sx as f32, sy as f32],
        stiche: zahl(args, "stiche", 12.0)? as u32,
        dichte: zahl(args, "dichte", 0.6)? as f32,
        entscheid: zahl(args, "entscheid", 0.9)? as f32,
        gewicht: zahl(args, "gewicht", 1.0)? as f32,
    };
    g.pruefen().map_err(|e| e.replace("godrays:", "nebel"))?;
    let n = (w * h) as usize;
    let mut maske = vec![1.0f32; n];
    if let Some(liste) = args.get("balken") {
        let liste = liste
            .as_array()
            .ok_or("nebel: 'balken' braucht Listen [x0, y0, x1, y1]")?;
        for b in liste {
            let a = b
                .as_array()
                .ok_or("nebel: 'balken' braucht Listen [x0, y0, x1, y1]")?;
            if a.len() != 4 {
                return Err("nebel: 'balken' braucht Listen [x0, y0, x1, y1]".into());
            }
            let mut k = [0.0f64; 4];
            for (slot, x) in k.iter_mut().zip(a) {
                *slot = x
                    .as_f64()
                    .ok_or("nebel: 'balken' keine Zahl")?
                    .clamp(0.0, f64::from(w.max(h)));
            }
            let x0 = k[0].min(k[2]).floor().clamp(0.0, f64::from(w)) as u32;
            let x1 = k[2].max(k[0]).ceil().clamp(0.0, f64::from(w)) as u32;
            let y0 = k[1].min(k[3]).floor().clamp(0.0, f64::from(h)) as u32;
            let y1 = k[3].max(k[1]).ceil().clamp(0.0, f64::from(h)) as u32;
            for y in y0..y1 {
                for x in x0..x1 {
                    maske[(y * w + x) as usize] = 0.0;
                }
            }
        }
    }
    let aus = gluhen(&maske, &g).map_err(|e| e.replace("godrays:", "nebel"))?;
    let summe: f64 = aus.iter().map(|v| *v as f64).sum();
    let mittel = summe / n as f64;
    let groesster = aus.iter().fold(0.0f32, |a, v| a.max(*v));
    // Mittelstreife: 16 Tasten über die Bildschirmmitte — kompakte
    // Handschrift des Schirms.
    let y = h / 2;
    let streife: Vec<f32> = (0..16u32)
        .map(|i| {
            let x = if w > 1 { (i * (w - 1)) / 15 } else { 0 };
            aus[(y * w + x) as usize]
        })
        .collect();
    let mut werte = vec![mittel, groesster as f64];
    werte.extend(streife.iter().map(|v| *v as f64));
    Ok(json!({
        "schirm": [w, h],
        "sonne": [g.sonne[0], g.sonne[1]],
        "stiche": g.stiche,
        "mittel": mittel,
        "groesster": groesster,
        "streife": streife,
        "stempel": hex16(stempel(&werte)),
    }))
}

// ── Türen an die Naht ─────────────────────────────────────────────────

/// Hängt den Nebel an die Naht — fünf Türen unter `nebel.`, alle
/// zustandslos, alle Zwillinge bitgleich.
pub fn register_nebel_tools(seam: &mut Seam) {
    let feld_schema = json!({ "typ": "object", "felder": {
        "ebene": { "typ": "number" },
        "dichte": { "typ": "number" },
        "falloff": { "typ": "number" },
        "extinktion": { "typ": "number" },
        "phase_g": { "typ": "number" },
        "sonnenkraft": { "typ": "number" },
        "anfang": { "typ": "number" },
        "ende": { "typ": "number" }
    } });
    seam.register(
        ToolSpec::new(
            "nebel.stufe",
            "Die Treppen-Regel der Volumetrics (M18 Kiste 2): 'browser' (Vorgabe false) und 'volumen' (Speicher-Textur-Raster verfuegbar, Vorgabe true) samt Fenstermass 'breit'/'hoch' (1..=1e6, Vorgaben 1920/1080) — meldet 'stufe' (voll | halb | boden), 'grid' (Foxel-Raster; [0,0,0] auf dem Boden), 'zeit' plus 'alpha' (Zeitmittelung mit Viertel-Gewicht auf der halben Stufe) und 'godrays' (Radial-Tritt als Web-Boden) samt 'stempel' — reine Ganzzahl-Arithmetik, zweimal gleiche Knöpfe, zweimal bitgleich dieselbe Stufe",
            json!({ "typ": "object", "felder": {
                "browser": { "typ": "boolean" },
                "volumen": { "typ": "boolean" },
                "breit": { "typ": "number" },
                "hoch": { "typ": "number" }
            } }),
        ),
        |args| stufe_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "nebel.feld",
            "Das Nebelfeld gueltig echoen (M18 Kiste 2): exponentielle Ebene 'ebene' (±100000, Vorgabe 0) mit Grunddichte 'dichte' (0..=10, Vorgabe 0.05) und Hoehen-'falloff' (0..=10, Vorgabe 0.1), 'extinktion' (0..=10), 'albedo'/'ambient' (je drei Kanale 0..=4), HG-Vorwaertsstreuung 'phase_g' (±0.95), 'sonnenkraft' (0..=100) und Nahe-Blende 'anfang' < 'ende' (0..=100000) — meldet das kanonische Feld samt 'stempel'; Grenzen mit Meldung, zustandslos wie das Meer",
            feld_schema.clone(),
        ),
        |args| feld_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "nebel.strahl",
            "Ein Kamerastrahl marschiert durch die CPU-Referenz des Foxel-Rasters (M18 Kiste 2, Zug-fuer-Zug-Spiegel von `re-wgpu`): Feld wie bei `nebel.feld`, Kamera 'auge'/'blick' (x Ost, y Oben, z Nord), 'fov' (0.2..=2.5 rad), 'format', Raster 'raster_x/y/z' (2..=128, Vorgaben 24/14/24), 'fern' (10..=20000) und 'abstand' (0.05..=fern) — meldet 'inscatter' (RGB), 'transmittanz' (0..=1) samt 'stempel'. Mit 'zeit' (Weltsekunden bis 366 Tage) holt sich der Strahl die Sonnenrichtung von `weltuhr.abfrage` und dimmt die Sonnenglut mit der Hoehe — sonst 'sonne_richtung' (Vorgabe 0.45/0.82/0.35); zustandslos, zweimal gleiche Parameter, zweimal bitgleich",
            {
                let mut s = feld_schema.as_object().unwrap().clone();
                s.insert(
                    "auge".into(),
                    json!({ "typ": "array", "element": { "typ": "number" } }),
                );
                s.insert("zeit".into(), json!({ "typ": "number" }));
                s.insert("abstand".into(), json!({ "typ": "number" }));
                s.insert("fern".into(), json!({ "typ": "number" }));
                json!({ "typ": "object", "felder": s })
            },
        ),
        |args| strahl_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "nebel.schacht",
            "Lichtschacht auf demselben Raster (M18 Kiste 2): Parameter wie `nebel.strahl`, dazu ein Kegel-Produzent — 'schacht_pos', 'schacht_richtung' (wird normiert), Blende 'schacht_inner' (0.5..=0.999) ueber 'schacht_aussen' (darunter), 'schacht_reichweite' (1..=5000), 'schacht_farbe', 'schacht_sterke' (0..=100000) — meldet 'inscatter' und 'transmittanz' MIT dem Schacht, 'ohne_schacht' dagegen (die Differenz ist der Schacht) samt 'stempel'; Kegel und Marsch laufen Zug-fuer-Zug wie in der GPU-Kette",
            {
                let mut s = feld_schema.as_object().unwrap().clone();
                s.insert("abstand".into(), json!({ "typ": "number" }));
                s.insert("schacht_pos".into(), json!({ "typ": "array" }));
                s.insert("schacht_inner".into(), json!({ "typ": "number" }));
                s.insert("schacht_aussen".into(), json!({ "typ": "number" }));
                json!({ "typ": "object", "felder": s })
            },
        ),
        |args| schacht_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "nebel.godrays",
            "Screen-Space-God-Rays, der billige Web-Boden (M18 Kiste 2, Zug-fuer-Zug-Spiegel `cs_glow`): offener Himmelsschirm 'breit'/'hoch' (1..=256, Vorgaben 64/48) mit Sonnenort 'sonne_x'/'sonne_y' (Pixel, darf ausserhalb liegen), Radial-Tritt 'stiche' (1..=64), Wanderung 'dichte' (0.05..=1), 'entscheid' (0..=1) und Belichtung 'gewicht' (0..=8); Verdeckungen als 'balken' (Listen [x0, y0, x1, y1], werden auf 0 gesetzt) — meldet 'mittel', 'groesster', die 1er-Tastung 'streife' ueber die Bildschirmmitte samt 'stempel'; der Kern laeuft in festgelegter f32-Spur, zweimal gleiche Parameter, zweimal bitgleich",
            json!({ "typ": "object", "felder": {
                "breit": { "typ": "number" },
                "hoch": { "typ": "number" },
                "sonne_x": { "typ": "number" },
                "sonne_y": { "typ": "number" },
                "stiche": { "typ": "number" },
                "dichte": { "typ": "number" },
                "entscheid": { "typ": "number" },
                "gewicht": { "typ": "number" }
            } }),
        ),
        |args| glueh_werk(&args),
    );
}

/// Der Deskriptor der Nebel-Stufe: alle Türen unter `nebel.`.
pub fn nebel_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-nebel".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "nebel.".into(),
        summary: "Nebel-Türen der Volumetrics-Treppe: Treppen-Regel (voll / halbe \
                  Aufloesung mit Zeitmittelung / God-Rays-Boden), gueltige Nebelfelder, \
                  Marsch-Referenz von Strahl und Lichtschacht und der Radial-Tritt \
                  — zustandslos, bitstabil, Zug-fuer-Zug gespiegelt auf der GPU"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): die `nebel.*`-Türen. Reine
/// Rechnungen ohne eigenen Zustand — das Feld lebt in der Anfrage.
pub struct NebelPlugin {
    desc: PluginDescriptor,
}

impl NebelPlugin {
    pub fn new() -> Self {
        Self {
            desc: nebel_descriptor(),
        }
    }
}

impl Default for NebelPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl EnginePlugin for NebelPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_nebel_tools(&mut seam);
        Ok(())
    }
}

// ── Beweise ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn zweimal(f: &dyn Fn(&Value) -> Result<Value, String>, args: &Value) -> Value {
        let a = f(args).expect("erster Ruf");
        let b = f(args).expect("zweiter Ruf");
        assert_eq!(a.to_string(), b.to_string(), "Zwillinge divergieren");
        a
    }

    #[test]
    fn zwillinge_bitgleich() {
        zweimal(
            &stufe_werk,
            &json!({ "browser": true, "breit": 1280, "hoch": 720 }),
        );
        zweimal(&feld_werk, &json!({ "dichte": 0.1, "phase_g": -0.4 }));
        zweimal(&strahl_werk, &json!({ "abstand": 250.0, "zeit": 43_200.0 }));
        zweimal(
            &schacht_werk,
            &json!({ "abstand": 200.0, "schacht_sterke": 500.0 }),
        );
        zweimal(
            &glueh_werk,
            &json!({ "breit": 32, "hoch": 24, "balken": [[4, 4, 20, 10]] }),
        );
    }

    #[test]
    fn hueter_wehren_unfug() {
        assert!(feld_werk(&json!({ "phase_g": 0.99 })).is_err());
        assert!(feld_werk(&json!({ "anfang": 500.0, "ende": 100.0 })).is_err());
        assert!(
            strahl_werk(&json!({ "auge": [1.0, 2.0, 3.0], "blick": [1.0, 2.0, 3.0] })).is_err()
        );
        assert!(strahl_werk(&json!({ "raster_x": 1.0 })).is_err());
        assert!(strahl_werk(&json!({ "raster_x": 129.0 })).is_err());
        assert!(schacht_werk(&json!({ "schacht_inner": 0.9, "schacht_aussen": 0.95 })).is_err());
        assert!(glueh_werk(&json!({ "breit": 512 })).is_err());
        assert!(glueh_werk(&json!({ "stiche": 0 })).is_err());
        assert!(stufe_werk(&json!({ "breit": 0.0 })).is_err());
        assert!(strahl_werk(&json!({ "zeit": 400.0 * TAGE_SEK })).is_err());
    }

    #[test]
    fn schacht_hellt_den_strahl_auf() {
        // Vor dem Kegel (Blick die Achse hinunter) muss der Schacht
        // das Streulicht mehren — das ist die Lichtschacht-Post.
        let args = json!({
            "auge": [0.0, 2.0, 0.0], "blick": [0.0, 0.0, -40.0],
            "abstand": 300.0, "sonnenkraft": 0.0, "ambient": [0.0, 0.0, 0.0],
            "schacht_pos": [0.0, 22.0, -30.0], "schacht_richtung": [0.0, -1.0, -0.35],
            "schacht_sterke": 900.0
        });
        let v = schacht_werk(&args).unwrap();
        let mit: f64 = v["inscatter"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_f64().unwrap())
            .sum();
        let ohne: f64 = v["ohne_schacht"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_f64().unwrap())
            .sum();
        assert!(mit > ohne, "Schacht mehrt nicht: {mit} vs {ohne}");
    }

    #[test]
    fn weltuhr_dimmt_die_sonnenglut() {
        // Mittag brennt die Sonne ins Streulicht, Mitternacht nicht —
        // die Kupplung an Kiste 1 dimmt auf exakt null.
        let mittag = strahl_werk(&json!({ "zeit": 43_200.0, "abstand": 250.0 })).unwrap();
        let mitternacht = strahl_werk(&json!({
            "zeit": 0.0, "abstand": 250.0, "ambient": [0.0, 0.0, 0.0]
        }))
        .unwrap();
        assert_eq!(mittag["sonne"], "weltuhr");
        let summe = |v: &Value| -> f64 {
            v["inscatter"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_f64().unwrap())
                .sum()
        };
        assert!(summe(&mittag) > summe(&mitternacht));
        assert!(
            summe(&mitternacht) < 1e-6,
            "nachts bleibt Glut: {mitternacht}"
        );
    }

    #[test]
    fn treppe_und_schirm_lesen_wahr() {
        let desktop = stufe_werk(&json!({})).unwrap();
        assert_eq!(desktop["stufe"], "voll");
        assert_eq!(desktop["grid"], json!([120, 68, 32]));
        let browser = stufe_werk(&json!({ "browser": true })).unwrap();
        assert_eq!(browser["stufe"], "halb");
        assert_eq!(browser["zeit"], true);
        let boden = stufe_werk(&json!({ "browser": true, "volumen": false })).unwrap();
        assert_eq!(boden["stufe"], "boden");
        assert_eq!(boden["grid"], json!([0, 0, 0]));
        assert_eq!(boden["godrays"], true);
        // Freier Himmel leuchtet vor der Sonne, Verstellschirm dämpft.
        let hell = glueh_werk(&json!({ "breit": 32, "hoch": 24 })).unwrap();
        let duster = glueh_werk(&json!({
            "breit": 32, "hoch": 24,
            "balken": [[0.0, 12.0, 16.0, 24.0]]
        }))
        .unwrap();
        assert!(hell["groesster"].as_f64().unwrap() > 0.99);
        assert!(duster["mittel"].as_f64().unwrap() < hell["mittel"].as_f64().unwrap());
    }

    #[test]
    fn goldstempel_sitzen() {
        // Die genagelten Stempel der drei Beweis-Rufe (2026-12-17,
        // x86_64): aendert sich ein Wort, meldet das Tor Alarm.
        let stufe = stufe_werk(&json!({ "browser": true, "breit": 1920, "hoch": 1080 })).unwrap();
        assert_eq!(stufe["stempel"], "6b31c57c3ed3e8c3");
        let strahl = strahl_werk(&json!({ "zeit": 43_200.0, "abstand": 250.0 })).unwrap();
        assert_eq!(strahl["stempel"], "09a56e3694bc04db");
        let glow = glueh_werk(&json!({
            "breit": 32, "hoch": 24, "stiche": 12,
            "balken": [[4.0, 4.0, 20.0, 10.0]]
        }))
        .unwrap();
        assert_eq!(glow["stempel"], "d5ac2a62f7a05dcd");
    }
}
