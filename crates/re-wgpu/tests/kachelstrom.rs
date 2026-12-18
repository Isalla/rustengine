//! Beweis für M19 Kiste 5: der Seiten-Palast. Dieselbe Palette, zwei
//! Residency-Wege — Vollvorrat (alle Seiten synchron auf der Karte,
//! Zug um Zug zum alten Weg) und Kachelstrom (bestellte Seiten wandern
//! rahmenweise ein, Unbeliebteste weichen) — malen das **Endbild Byte
//! für Byte gleich**, während der Strom nachweislich nur den Bedarf
//! resident hält.
//!
//! Das Tor prüft drei Dinge:
//! 1. **Parität.** Bei Budget über dem Bedarf ist das Stream-Bild nach
//!    dem Einlaufen bytegleich zum Vollvorrat — und der Strom hat
//!    dabei nur die Bedarfsseiten hochgeladen, nicht die ganze Palette
//!    (gegen die Vollvorrat-Bilanz gerechnet: die Palette „kostet
//!    nicht mehr Residenz", docs/vram.md).
//! 2. **Wirksamkeit.** Ein Budget unter dem Bedarf muß das Bild auf
//!    tausenden Bytes ändern (Fehlseiten bleiben weiß wie einst die
//!    1×1-Attrappe) — sonst wäre das Paritätstor hohl.
//! 3. **Ab- und Zugezogen.** Wandert der Bedarf von einer Ecke in die
//!    andere, entlässt der Strom die ungeliebte Seite und füllt den
//!    Slot neu; das eingelaufene Bild bleibt bytegleich zum
//!    Vollvorrat derselben Filmfolge.
//!
//! Ohne Adapter wird ehrlich übersprungen (Hausdoktrin); in der CI
//! läuft das Tor auf llvmpipe.

use re_core::mesh::Mesh;
use re_render::{
    meshlet as msl_core,
    sichtpuffer::{TextureArray, VisMaterial, VIS_NO_TEXTURE},
    Camera, GfxBackend, ToneCurve,
};
use re_wgpu::{DeferredHdr, DeferredLight, GdrFrame, GdrInstance, WgpuBackend};

const W: u32 = 128;
const H: u32 = 128;

/// Die Wand: 3×3-Quad in der xy-Ebene, Normale +Z, UV 0..1 — wie in
/// `zweipfad.rs`.
fn wall() -> Mesh {
    let s = 1.5f32;
    Mesh {
        positions: vec![[-s, -s, 0.0], [s, -s, 0.0], [s, s, 0.0], [-s, s, 0.0]],
        normals: Some(vec![[0.0, 0.0, 1.0]; 4]),
        uvs: Some(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]),
        indices: Some(vec![0, 1, 2, 0, 2, 3]),
        ..Default::default()
    }
}

/// Palette 512×512, vier Schichten, je ein anderes deterministisches
/// Muster: 4 × 8 × 8 Seiten à 16384 Bytes = 4 MB Vollvorrat. Die
/// Muster sind Kanal für Kanal bunt, damit Fehlseiten (weiß) auf
/// möglichst vielen Bytes auffallen.
fn palette() -> TextureArray {
    let (w, h, l) = (512u32, 512u32, 4usize);
    let layers = (0..l)
        .map(|la| {
            let mut v = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h {
                for x in 0..w {
                    let a = x.wrapping_mul(73) ^ y.wrapping_mul(151) ^ (la as u32).wrapping_mul(97);
                    let b = a.rotate_left(7).wrapping_mul(0x9E37_79B1);
                    v.extend_from_slice(&[
                        (a & 0xFF) as u8,
                        ((a >> 8) ^ (b >> 3)) as u8,
                        ((b >> 11) ^ (a >> 5)) as u8,
                        255,
                    ]);
                }
            }
            v
        })
        .collect();
    TextureArray::new(w, h, layers).expect("Palette")
}

fn inst(x: f32) -> GdrInstance {
    GdrInstance {
        world: glam::Mat4::from_translation(glam::Vec3::new(x, 0.0, -3.2)),
        albedo: [1.0, 1.0, 1.0, 0.0],
        params: [0.5, 0.0, 0.0, 0.0],
        mesh: 0,
    }
}

fn rec(base_layer: u32, uv_scale: [f32; 2], uv_offset: [f32; 2]) -> VisMaterial {
    VisMaterial {
        albedo: [1.0, 1.0, 1.0, 0.0],
        params: [0.5, 0.0, 0.0, 0.0],
        uv_scale,
        uv_offset,
        base_layer,
        graph_mix: 0.0,
    }
}

fn kamera() -> Camera {
    let view = glam::Mat4::look_at_rh(
        glam::Vec3::new(0.0, 0.0, 2.0),
        glam::Vec3::new(0.0, 0.0, -6.0),
        glam::Vec3::Y,
    );
    let proj = glam::Mat4::perspective_rh(1.2f32, 1.0, 0.5, 50.0);
    Camera {
        view,
        proj,
        clear_color: [0.02, 0.03, 0.05, 1.0],
    }
}

const HDR: DeferredHdr = DeferredHdr {
    exposure: 1.0,
    light_intensity: 5.0,
    curve: ToneCurve::Aces,
};

fn lichter() -> Vec<DeferredLight> {
    vec![DeferredLight {
        position: [0.0, 0.0, 1.0],
        range: 9.0,
        color: [1.0, 1.0, 1.0],
        intensity: 8.0,
        cast_shadow: false,
    }]
}

const SEITE: u64 = 64 * 64 * 4;
const SEITEN_TOTAL: u64 = 4 * 8 * 8; // vier Schichten à 8×8 Seiten

/// Ein Film: je Rahmen die Material-Platte (und damit der UV-Bedarf),
/// immer dieselbe Buehne. Rückgabe: Endbild plus Palast-Bilanz
/// (hochgeladen, entlassen, resident).
fn fahre(
    pal: &TextureArray,
    budget: Option<u64>,
    insts: &[GdrInstance],
    folge: &[Vec<VisMaterial>],
) -> (u32, u32, Vec<u8>, (u64, u64, u64)) {
    let mut be = WgpuBackend::new();
    assert!(be.init().is_ok(), "Adapter war da, geht jetzt nicht mehr?");
    be.resize(W, H);
    let meshes = [wall()];
    let refs_: Vec<&Mesh> = meshes.iter().collect();
    let geo = msl_core::build(&refs_);
    let l = lichter();
    for mats in folge {
        let mut g = GdrFrame::new(&refs_, insts)
            .with_meshlets(&geo)
            .with_vis()
            .with_vis_materials(mats)
            .with_vis_palette(pal);
        if let Some(b) = budget {
            g = g.with_vis_budget(b);
        }
        be.render_deferred(
            &kamera(),
            &[],
            HDR,
            &l,
            None,
            None,
            None,
            None,
            Some(&g),
            None,
            None,
        )
        .expect("Stream-Rahmen");
    }
    let (w, h, bild) = be.read_deferred_rgba().expect("readback");
    let bilanz = be.vis_palast_bilanz().expect("Palast laeuft");
    (w, h, bild, bilanz)
}

fn unterschied(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).filter(|(x, y)| x != y).count()
}

fn adapter_da() -> bool {
    let mut probe = WgpuBackend::new();
    if probe.init().is_ok() {
        true
    } else {
        eprintln!("kein Adapter — Test uebersprungen");
        false
    }
}

/// Matte des Doppel-Wand-Films: beide Waende skalierten ihre UV auf
/// 0..0.4 — ihr Bedarf ist je eine 4×4-Seiten-Insel in der unteren
/// linken Ecke der Schicht, zusammen 32 von 256 Seiten.
fn zwei_matte() -> Vec<VisMaterial> {
    vec![
        rec(0, [0.4, 0.4], [0.0, 0.0]),
        rec(1, [0.4, 0.4], [0.0, 0.0]),
    ]
}

#[test]
fn gestreamte_palette_malt_wie_der_vollvorrat() {
    if !adapter_da() {
        return;
    }
    let pal = palette();
    let insts = vec![inst(-1.55), inst(1.55)];
    let folge = vec![zwei_matte(); 5];
    let (fw, fh, voll, voll_bilanz) = fahre(&pal, None, &insts, &folge);
    assert_eq!((fw, fh), (W, H), "Vollbild-Mass");
    assert_eq!(
        voll_bilanz.0, SEITEN_TOTAL,
        "Vollvorrat haelt die ganze Palette"
    );
    assert_eq!(voll_bilanz.2, SEITEN_TOTAL);

    // Bedarfs-Budget: 32 Seiten — exakt die zwei Bedarfsecken.
    let (sw, sh, schwer, s_bilanz) = fahre(&pal, Some(32 * SEITE), &insts, &folge);
    assert_eq!((sw, sh), (W, H), "Stream-Bildmaß");
    let anders = unterschied(&voll, &schwer);
    assert_eq!(anders, 0, "gestreamt != Vollvorrat: {anders} Byte");
    assert_eq!(s_bilanz.2, 32, "nur der Bedarf ist resident");
    assert_eq!(s_bilanz.0, 32, "nur der Bedarf wurde hochgeladen");
    assert_eq!(s_bilanz.1, 0, "ohne Druck wird nichts entlassen");
    assert!(
        s_bilanz.0 * 4 < voll_bilanz.0,
        "der Strom lud {} Seiten gegen {} im Vollvorrat — keine Ersparnis bewiesen",
        s_bilanz.0,
        voll_bilanz.0
    );
}

#[test]
fn zu_kleines_budget_zaehlt_sichtbar() {
    if !adapter_da() {
        return;
    }
    let pal = palette();
    let insts = vec![inst(-1.55), inst(1.55)];
    let folge = vec![zwei_matte(); 5];
    let (_, _, voll, _) = fahre(&pal, None, &insts, &folge);
    // Vier Slots, 32 gefordert: drei Viertel des Bedarfs bleiben weiß —
    // das muß auf tausenden Bytes sichtbar sein (Gegenprobe gegen ein
    // hohles Paritaetstor).
    let (_, _, knapp, bilanz) = fahre(&pal, Some(4 * SEITE), &insts, &folge);
    assert_eq!(bilanz.2, 4, "Slot-Decke haelt bei vier Seiten");
    assert_eq!(bilanz.0, 4, "ueberforderter Bedarf bestellt nicht nach");
    assert_eq!(bilanz.1, 0, "ueberforderter Bedarf schaukelt nicht");
    let anders = unterschied(&voll, &knapp);
    assert!(
        anders > 2000,
        "fehlende Seiten aendern nur {anders} Byte — das Tor wäre hohl"
    );
}

/// Matte des Wandwander-Films: linke Wand mit einer 1-Seiten-Insel
/// (Skala 0.125 = genau eine 64er-Seite), rechte Wand auf Konstante.
fn matte_reich(lage: u32, offset: [f32; 2]) -> Vec<VisMaterial> {
    vec![
        rec(lage, [0.125, 0.125], offset),
        rec(VIS_NO_TEXTURE, [1.0, 1.0], [0.0, 0.0]),
    ]
}

#[test]
fn wandert_der_bedarf_ziehen_seiten_ab_und_ein() {
    if !adapter_da() {
        return;
    }
    let pal = palette();
    let insts = vec![inst(-1.55), inst(1.55)];
    // Frames 0..3 hungern nach Schicht 0 unten-links (Seite 0,0),
    // Frames 4.. nach Schicht 1 oben-rechts (Seite 4,4: Versatz 0.5 =
    // Texel 256 = exakt ein Seitenanfang). Ein Slot — die alte Seite
    // muss der neuen weichen.
    let mut folge = vec![matte_reich(0, [0.0, 0.0]); 4];
    folge.extend(std::iter::repeat_n(matte_reich(1, [0.5, 0.5]), 4));
    let (fw, fh, voll, _) = fahre(&pal, None, &insts, &folge);
    assert_eq!((fw, fh), (W, H));
    let (sw, sh, schwer, bilanz) = fahre(&pal, Some(SEITE), &insts, &folge);
    assert_eq!((sw, sh), (W, H));
    assert_eq!(bilanz.0, 2, "zwei Seiten wanderten ein");
    assert_eq!(bilanz.1, 1, "die ungeliebte Seite wurde entlassen");
    assert_eq!(bilanz.2, 1, "ein Slot bleibt resident");
    let anders = unterschied(&voll, &schwer);
    assert_eq!(anders, 0, "nach dem Einlaufen: {anders} Byte anders");
}
