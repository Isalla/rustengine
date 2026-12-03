//! Beweis für M5 Box 2 (temporaler Upscaler, Desktop-Stufe): der
//! GPU-Pass `d-temporal` in `deferred.wgsl` ist die Zug-fuer-Zug-
//! Spiegelung des CPU-Kerns `re_render::tupscale` — zuerst hart
//! durchgereicht (Frame 0 ohne History), dann über mehrere Frames mit
//! Phasenkorrektur und YCoCg-Box-Clamp akkumuliert — und die
//! Akkumulation schlägt beim 2×-Hochskalieren die naive bilineare
//! Skalierung gegen den nativ gerenderten Referenzframe (Qualitätstor
//! wie beim FSR1-Test; die Kette endet display-groß in der
//! RCAS-Schärfe). Läuft headless auf dem Pi und in der CI
//! (Software-Adapter llvmpipe).

use re_core::mesh::Mesh;
use re_render::{
    Camera, GfxBackend, JitterPattern, TemporalUpscaleCfg, TemporalUpscaler, ToneCurve,
};
use re_wgpu::{
    DeferredBatch, DeferredHdr, DeferredLight, DeferredTemporal, HdrReadback, WgpuBackend,
};

fn quad(normal: [f32; 3], half: f32) -> Mesh {
    Mesh {
        positions: vec![
            [-half, -half, 0.0],
            [half, -half, 0.0],
            [half, half, 0.0],
            [-half, half, 0.0],
        ],
        normals: Some(vec![normal; 4]),
        uvs: Some(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]),
        indices: Some(vec![0, 1, 2, 0, 2, 3]),
        ..Default::default()
    }
}

/// 0.6-Wuerfel mit harten Kanten (Face-Normalen) — wie im Deferred-Test.
fn cube() -> Mesh {
    let c = 0.3f32;
    let mut pos: Vec<[f32; 3]> = Vec::with_capacity(24);
    let mut nrm: Vec<[f32; 3]> = Vec::with_capacity(24);
    let mut idx: Vec<u32> = Vec::with_capacity(36);
    let faces: [([f32; 3], [[f32; 3]; 4]); 6] = [
        (
            [0.0, 0.0, 1.0],
            [[-c, -c, c], [c, -c, c], [c, c, c], [-c, c, c]],
        ),
        (
            [0.0, 0.0, -1.0],
            [[c, -c, -c], [-c, -c, -c], [-c, c, -c], [c, c, -c]],
        ),
        (
            [1.0, 0.0, 0.0],
            [[c, -c, c], [c, -c, -c], [c, c, -c], [c, c, c]],
        ),
        (
            [-1.0, 0.0, 0.0],
            [[-c, -c, -c], [-c, -c, c], [-c, c, c], [-c, c, -c]],
        ),
        (
            [0.0, 1.0, 0.0],
            [[-c, c, c], [c, c, c], [c, c, -c], [-c, c, -c]],
        ),
        (
            [0.0, -1.0, 0.0],
            [[-c, -c, -c], [c, -c, -c], [c, -c, c], [-c, -c, c]],
        ),
    ];
    for (n, corners) in faces {
        let base = pos.len() as u32;
        pos.extend_from_slice(&corners);
        nrm.extend_from_slice(&[n; 4]);
        idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    Mesh {
        positions: pos,
        normals: Some(nrm),
        uvs: None,
        indices: Some(idx),
        ..Default::default()
    }
}

/// Scene-Aufbau wie im FSR1-Test: Hintergrund-Quad + Würfel, zwei
/// Punktlichter — harte Kanten und Lichtabfall als Alias-Quelle.
fn scene() -> (Mesh, Mesh, Vec<DeferredLight>, DeferredHdr) {
    let bg = quad([0.0, 0.0, 1.0], 30.0);
    let cb = cube();
    let lights = vec![
        DeferredLight {
            position: [0.0, 0.0, 1.0],
            range: 1.0,
            color: [1.0, 0.6, 0.3],
            intensity: 8.0,
            cast_shadow: false,
        },
        DeferredLight {
            position: [-10.9, 10.9, -19.5],
            range: 1.0,
            color: [0.3, 0.5, 1.0],
            intensity: 8.0,
            cast_shadow: false,
        },
    ];
    let hdr = DeferredHdr {
        exposure: 1.0,
        light_intensity: 5.0,
        curve: ToneCurve::Aces,
    };
    (bg, cb, lights, hdr)
}

fn batches<'m>(bg: &'m Mesh, cb: &'m Mesh) -> Vec<DeferredBatch<'m>> {
    vec![
        DeferredBatch {
            mesh: bg,
            world: glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, -20.0)),
            albedo: [0.2, 0.6, 0.4],
            metallic: 0.0,
            roughness: 0.7,
            material_id: 9,
            bones: None,
        },
        DeferredBatch {
            mesh: cb,
            world: glam::Mat4::IDENTITY,
            albedo: [0.5, 0.5, 0.5],
            metallic: 0.0,
            roughness: 0.37,
            material_id: 173,
            bones: None,
        },
    ]
}

fn temporal_cfg() -> DeferredTemporal {
    DeferredTemporal {
        scale: 2,
        blend: 0.1,
        box_k: 1.25,
        box_extend: 0.6,
        jitter_frames: 16,
        sharpness_stops: 2.0,
    }
}

const DW: u32 = 64;
const DH: u32 = 64;
const IW: u32 = 32;
const IH: u32 = 32;

/// Punkttexel im internen HDR-Readback — Zug-fuer-Zug wie `tup_texel`
/// im Shader: naechstes Texel der Float-Koordinate (Kaufmaennische
/// Rundung ueber `floor(g + 0.5)`), ueber den Rand geklemmt.
fn texel_at(h: &HdrReadback, gx: f32, gy: f32) -> [f32; 3] {
    let sx = (gx + 0.5).floor().clamp(0.0, h.width as f32 - 1.0) as u32;
    let sy = (gy + 0.5).floor().clamp(0.0, h.height as f32 - 1.0) as u32;
    let p = h.pixel(sx, sy);
    [p[0], p[1], p[2]]
}

/// Der eine CPU-Schritt des Kerns fuer ein Display-Pixel: Quelle und
/// Nachbarschaft werden exakt so gesampelt wie im Shader — r = interne
/// Pixel je Display-Pixel, naechstes Texel als Tap, 3×3-Texel-
/// Nachbarschaft drumherum, alles mit der absoluten Jitter-Phase `off`
/// auf die unjitterte Akkumulations-Rasterung gezogen (y gegenlaeufig,
/// Framebuffer-Regel).
fn cpu_step(u: &mut TemporalUpscaler, h: &HdrReadback, x: u32, y: u32, r: f32, off: [f32; 2]) {
    let gx = (x as f32 + 0.5) * r - 0.5 + off[0];
    let gy = (y as f32 + 0.5) * r - 0.5 - off[1];
    let current = texel_at(h, gx, gy);
    // Welches interne Texel der Shader punktet, ergibt sich aus seiner
    // Rundung — hier dieselbe, in Ganzzahl-Schritten weitergetastet.
    let tx = (gx + 0.5).floor() as i32;
    let ty = (gy + 0.5).floor() as i32;
    let mut nb = [[0.0f32; 3]; 9];
    for dy in -1..=1i32 {
        for dx in -1..=1i32 {
            let i = ((dy + 1) * 3 + (dx + 1)) as usize;
            nb[i] = texel_at(h, (tx + dx) as f32, (ty + dy) as f32);
        }
    }
    // Velocity: der Geometrie-Pass schreibt statisch 0 — in der
    // unjitterten Rasterung traegt die Reprojektion dann nichts.
    u.step(x, y, current, &nb, [0.0, 0.0]);
}

#[test]
fn temporal_kette_im_plan_und_erster_frame_hart_durch() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test uebersprungen");
        return;
    }
    be.resize(DW, DH);
    let cam = Camera::perspective(
        glam::Vec3::new(0.0, 0.0, 2.0),
        glam::Vec3::ZERO,
        glam::Vec3::Y,
        std::f32::consts::FRAC_PI_3,
        1.0,
    );
    let (bg, cb, lights, hdr) = scene();
    let bs = batches(&bg, &cb);
    let t = temporal_cfg();

    be.render_deferred(
        &cam,
        &bs,
        hdr,
        &lights,
        None,
        None,
        None,
        Some(t),
        None,
        None,
        None,
    )
    .expect("render_deferred mit temporalem Upscaler");
    assert_eq!(
        be.deferred_pass_order().expect("Pass-Folge"),
        [
            "d-cull",
            "d-geometry",
            "d-light",
            "d-temporal",
            "d-tonemap",
            "d-rcas"
        ],
        "der Temporal-Pass liegt zwischen Lighting und Tone-Mapping, \
         die RCAS-Schaerfe dahinter"
    );

    // Frame 0: keine gültige History — der akkumulierte Wert ist der
    // phasenkorrigiert gepunktete interne Texel, Pixel für Pixel
    // (auch Frame 0 rendert bereits mit Jitter-Phase).
    let h = be.read_hdr().expect("read_hdr");
    assert_eq!((h.width, h.height), (IW, IH), "intern = display/scale");
    let (dw, dh, hist) = be.read_deferred_temporal().expect("History-Readback");
    assert_eq!((dw, dh), (DW, DH), "History in Display-Groesse");
    let r = IW as f32 / DW as f32;
    let off = JitterPattern::new(t.jitter_frames).offset(0);
    for y in 0..DH {
        for x in 0..DW {
            let want = texel_at(
                &h,
                (x as f32 + 0.5) * r - 0.5 + off[0],
                (y as f32 + 0.5) * r - 0.5 - off[1],
            );
            let got = hist[(y * DW + x) as usize];
            for k in 0..3 {
                assert!(
                    (got[k] - want[k]).abs() < 1e-5,
                    "frame-0-History ({x},{y})[{k}]: gpu {} vs cpu {}",
                    got[k],
                    want[k]
                );
            }
            assert_eq!(got[3], 1.0, "Alpha deckend");
        }
    }
}

#[test]
fn akkumulation_matcht_cpu_kern_ueber_mehrere_frames() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test uebersprungen");
        return;
    }
    be.resize(DW, DH);
    let cam = Camera::perspective(
        glam::Vec3::new(0.0, 0.0, 2.0),
        glam::Vec3::ZERO,
        glam::Vec3::Y,
        std::f32::consts::FRAC_PI_3,
        1.0,
    );
    let (bg, cb, lights, hdr) = scene();
    let bs = batches(&bg, &cb);
    let t = temporal_cfg();
    let pattern = JitterPattern::new(t.jitter_frames);
    let mut u = TemporalUpscaler::new(DW, DH);
    u.cfg = TemporalUpscaleCfg {
        blend: t.blend,
        box_k: t.box_k,
        box_extend: t.box_extend,
    };
    let r = IW as f32 / DW as f32;

    // Vier Frames derselben Szene — die Kamera jittert pro Frame, die
    // GPU akkumuliert; der CPU-Kern bekommt dieselbe Frame-Folge,
    // dasselbe Jitter-Delta und dieselbe Nachbarschaft.
    for frame in 0..4u32 {
        be.render_deferred(
            &cam,
            &bs,
            hdr,
            &lights,
            None,
            None,
            None,
            Some(t),
            None,
            None,
            None,
        )
        .expect("temporaler Frame");
        let h = be.read_hdr().expect("read_hdr");
        // Dieselbe Phasenkorrektur wie der Shader: absolute Jitter-
        // Phase des Frames, y gegen das Framebuffer-Raster gekehrt.
        let off = pattern.offset(frame);
        for y in 0..DH {
            for x in 0..DW {
                cpu_step(&mut u, &h, x, y, r, off);
            }
        }
        u.commit();
    }

    let (_dw, _dh, got) = be.read_deferred_temporal().expect("History-Readback");
    let want = u.history();
    for y in 0..DH {
        for x in 0..DW {
            let g = got[(y * DW + x) as usize];
            let wpx = want.pixels[(y * DW + x) as usize];
            for k in 0..3 {
                // Relative Latte: HDR-Werte liegen bis ~40 hoch, FMA-
                // Kontraktion und 1/9-Gewichte kosten wenige Ulps.
                let tol = 1e-4 * (1.0 + wpx[k].abs());
                assert!(
                    (g[k] - wpx[k]).abs() < tol,
                    "Akkumulation ({x},{y})[{k}]: gpu {} vs cpu {}",
                    g[k],
                    wpx[k]
                );
            }
        }
    }
}

/// Mittlere Absolutdifferenz (MAE) zweier RGBA8-Bilder über RGB.
fn mae(a: &[u8], b: &[u8]) -> f32 {
    assert_eq!(a.len(), b.len());
    let mut sum = 0.0f64;
    let mut n = 0u64;
    for (pa, pb) in a.as_chunks::<4>().0.iter().zip(b.chunks_exact(4)) {
        for k in 0..3 {
            sum += (pa[k] as f64 - pb[k] as f64).abs();
            n += 1;
        }
    }
    (sum / n as f64) as f32
}

/// Bilineares Hochskalieren von RGBA8-Bytes (sw×sh -> dw×dh) mit
/// Halbpixel-Zentren — der naive Vergleichspfad fuer das Qualitaetstor.
fn bilinear(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    let at = |x: u32, y: u32, k: usize| -> f32 {
        src[((y.min(sh - 1) * sw + x.min(sw - 1)) * 4 + k as u32) as usize] as f32
    };
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let mut out = Vec::with_capacity((dw * dh * 4) as usize);
    for y in 0..dh {
        for x in 0..dw {
            let u = (x as f32 + 0.5) * sw as f32 / dw as f32 - 0.5;
            let v = (y as f32 + 0.5) * sh as f32 / dh as f32 - 0.5;
            let (x0, y0) = (u.floor().max(0.0) as u32, v.floor().max(0.0) as u32);
            let (fx, fy) = (u - x0 as f32, v - y0 as f32);
            for k in 0..4 {
                let a = lerp(at(x0, y0, k), at(x0 + 1, y0, k), fx);
                let b = lerp(at(x0, y0 + 1, k), at(x0 + 1, y0 + 1, k), fx);
                out.push(lerp(a, b, fy).round().clamp(0.0, 255.0) as u8);
            }
        }
    }
    out
}

#[test]
fn temporal_akkumulation_schlaegt_bilinear_gegen_native() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test uebersprungen");
        return;
    }
    be.resize(DW, DH);
    // Leicht verkuhrte Kamera: die Wurfelkanten laufen diagonal ueber
    // das Raster. Auf Achsen-Kante haette der bilineare Vergleichspfad
    // einen unfairen Gitter-Vorteil (internal- und Display-Texel
    // quantisieren dieselbe Kante identisch); diagonal alias-t das
    // interne Raster — genau dort gewinnt die Phasen-Mittelung.
    let cam = Camera::perspective(
        glam::Vec3::new(0.35, 0.25, 2.0),
        glam::Vec3::ZERO,
        glam::Vec3::Y,
        std::f32::consts::FRAC_PI_3,
        1.0,
    );
    let (bg, cb, lights, hdr) = scene();
    let bs = batches(&bg, &cb);
    let t = temporal_cfg();

    // ── Temporalpfad: 48 Frames akkumulieren (blend 0.1 -> der
    // Anfangsfehler wiegt 0.9^48 < 1 %, die Jitter-Phasen sind dreimal
    // komplett durchgelaufen). ───────────────────────────────────────
    for _ in 0..48 {
        be.render_deferred(
            &cam,
            &bs,
            hdr,
            &lights,
            None,
            None,
            None,
            Some(t),
            None,
            None,
            None,
        )
        .expect("temporaler Frame");
    }
    let (dw, dh, temporal) = be.read_deferred_rgba().expect("read display");
    assert_eq!((dw, dh), (DW, DH));

    // ── Referenz: nativ in Display-Groesse (ohne Jitter, ohne Kette).
    let mut nat = WgpuBackend::new();
    nat.init().expect("Adapter fuer Native-Frame");
    nat.resize(DW, DH);
    nat.render_deferred(
        &cam, &bs, hdr, &lights, None, None, None, None, None, None, None,
    )
    .expect("render_deferred nativ");
    let (nw, nh, native) = nat.read_deferred_rgba().expect("read native");
    assert_eq!((nw, nh), (DW, DH));

    // ── Vergleichspfad: naive bilineare Skalierung eines nativen
    // internen Frames (32×32 -> 64×64), identische Kamera.
    let mut low = WgpuBackend::new();
    low.init().expect("Adapter fuer internen Frame");
    low.resize(IW, IH);
    low.render_deferred(
        &cam, &bs, hdr, &lights, None, None, None, None, None, None, None,
    )
    .expect("render_deferred intern");
    let (lw, lh, lowres) = low.read_deferred_rgba().expect("read low");
    assert_eq!((lw, lh), (IW, IH));
    let bilin = bilinear(&lowres, lw, lh, DW, DH);

    let m_temp = mae(&temporal, &native);
    let m_bilin = mae(&bilin, &native);
    // Messlage (Pi/llvmpipe, Default-Konfiguration): temporal ~0.241
    // gegen bilinear ~0.257 — der Gewinn kommt aus der
    // Phasen-Mittelung ueber den Jitter-Zyklus, nicht aus der
    // RCAS-Schaerfe (die bei harten Overlays gegen den ungeschaerften
    // Native-Referenzframe sogar straft: stops 0 → ~0.363).
    assert!(
        m_temp < m_bilin,
        "temporale Akkumulation muss naeher am nativen Frame liegen als bilinear: \
         temporal {m_temp} vs bilin {m_bilin}"
    );
}

#[test]
fn zweimal_derselbe_lauf_ist_identisch_und_umschalten_baut_neu() {
    let run = || -> Vec<[f32; 4]> {
        let mut be = WgpuBackend::new();
        if be.init().is_err() {
            eprintln!("kein Adapter — Test uebersprungen");
            return Vec::new();
        }
        be.resize(DW, DH);
        let cam = Camera::perspective(
            glam::Vec3::new(0.0, 0.0, 2.0),
            glam::Vec3::ZERO,
            glam::Vec3::Y,
            std::f32::consts::FRAC_PI_3,
            1.0,
        );
        let (bg, cb, lights, hdr) = scene();
        let bs = batches(&bg, &cb);
        let t = temporal_cfg();
        for _ in 0..3 {
            be.render_deferred(
                &cam,
                &bs,
                hdr,
                &lights,
                None,
                None,
                None,
                Some(t),
                None,
                None,
                None,
            )
            .expect("temporaler Frame");
        }
        let (_dw, _dh, hist) = be.read_deferred_temporal().expect("History-Readback");
        // Und zurueck auf den reinen Pfad: Graph ohne Temporal-Knoten,
        // der History-Readback meldet honest „kein Upscaler“.
        be.render_deferred(
            &cam, &bs, hdr, &lights, None, None, None, None, None, None, None,
        )
        .expect("Frame ohne Temporal");
        assert_eq!(
            be.deferred_pass_order().expect("Pass-Folge nativ"),
            ["d-cull", "d-geometry", "d-light", "d-tonemap"],
            "ohne Konfiguration faellt der Knoten aus dem Plan"
        );
        assert!(
            be.read_deferred_temporal().is_err(),
            "keine History ohne Temporal"
        );
        hist
    };
    let a = run();
    if a.is_empty() {
        return;
    }
    let b = run();
    assert_eq!(
        a, b,
        "derselbe Frame-Ablauf muss bitgenau dieselbe History liefern"
    );
}
