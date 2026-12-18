//! Beweis für M19 Kiste 4, zweiten Schritt: die Deferred-Kette
//! stampelt ihre Stufen und meldet echte Millisekunden je Pass heim.
//! Zwei Ketten-Frames mit dazwischenliegendem Readback-Poll — der
//! Bericht nennt die gestempelten Stufen in Graphausfuehrungsordnung,
//! jeder Wert echt (endlich, >= 0, unter einer Decke) und die Namen
//! sind genau die der Kette (`KETTEN_NAMEN`). Danach hebt die Uhr
//! wieder: das Rad laeuft weiter. Ohne Adapter oder ohne
//! `TIMESTAMP_QUERY` wird ehrlich übersprungen bzw. die Uhr muss
//! schweigen — Rendering wie Bild-Pins bleiben dann Bit für Bit gleich.

use re_core::mesh::Mesh;
use re_render::{Camera, GfxBackend, Surface, ToneCurve};
use re_wgpu::{passclock::KETTEN_NAMEN, DeferredBatch, DeferredHdr, DeferredLight, WgpuBackend};
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

/// Hausscher Spin-poll-Blocker (wie in `re_wgpu`).
fn block_on<F: Future>(future: F) -> F::Output {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut future = pin!(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(v) => return v,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

/// Kann dieser Adapter Stempel? Der Bericht darf nur ausbleiben, wenn
/// NEIN — bleibt er trotz Faehigkeit aus, ist das ein Verklemmen, kein
/// ehrliches Schweigen.
fn treiber_kann_stempeln() -> bool {
    block_on(async {
        let instance = wgpu::Instance::default();
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: None,
                apply_limit_buckets: false,
            })
            .await
            .ok()?;
        Some(adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY))
    })
    .unwrap_or(false)
}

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

fn frame(be: &mut WgpuBackend, mesh: &Mesh, surf: &Surface) {
    let cam = Camera::perspective(
        glam::Vec3::new(0.0, 0.0, 2.0),
        glam::Vec3::ZERO,
        glam::Vec3::Y,
        std::f32::consts::FRAC_PI_3,
        1.0,
    );
    let batches = [DeferredBatch {
        mesh,
        world: glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, -4.0)),
        albedo: surf.albedo,
        metallic: surf.metallic,
        roughness: surf.roughness,
        material_id: surf.material_id,
        bones: None,
    }];
    let lights = [DeferredLight {
        position: [0.0, 0.0, 1.0],
        range: 6.0,
        color: [1.0, 0.8, 0.6],
        intensity: 5.0,
        cast_shadow: false,
    }];
    let hdr = DeferredHdr {
        exposure: 1.0,
        light_intensity: 5.0,
        curve: ToneCurve::Aces,
    };
    be.render_deferred(
        &cam, &batches, hdr, &lights, None, None, None, None, None, None, None,
    )
    .expect("render_deferred");
}

#[test]
fn kette_stempelt_echte_millisekunden_je_pass() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test uebersprungen");
        return;
    }
    be.resize(32, 32);
    let mesh = quad([0.0, 0.0, 1.0], 30.0);
    let surf = Surface {
        albedo: [0.2, 0.6, 0.4],
        metallic: 0.0,
        roughness: 0.7,
        normal: glam::Vec3::new(0.0, 0.0, 1.0),
        material_id: 9,
        velocity: [0.0, 0.0],
    };

    // Frame 1 hob eine Runde und schickte sie heim; der Readback-Poll
    // zwingt wgpu, das Mapping zu verarbeiten; Frame 2 hebt erneut und
    // holt dabei Frame 1s Bericht ab.
    frame(&mut be, &mesh, &surf);
    let _ = be.read_deferred_rgba().expect("readback 1");
    frame(&mut be, &mesh, &surf);
    let _ = be.read_deferred_rgba().expect("readback 2");

    let kann = treiber_kann_stempeln();
    let Some(bericht) = be.gpu_passbericht() else {
        assert!(
            !kann,
            "Treiber kann Stempel — der Kettenbericht muss heimkommen (Verdrahtung verklemmt?)"
        );
        println!("PASSBERICHT: Uhr schweigt (Treiber ohne TIMESTAMP_QUERY) — ehrlich.");
        return;
    };
    assert!(
        !bericht.is_empty(),
        "die Kette stempelt mindestens eine Stufe"
    );
    let summe: f64 = bericht.iter().map(|(_, ms)| ms).sum();
    let mut gesehen = Vec::new();
    for (name, ms) in &bericht {
        assert!(
            KETTEN_NAMEN.contains(&name.as_str()),
            "fremder Name im Kettenbericht: {name}"
        );
        assert!(!gesehen.contains(name), "Stufe {name} doppelt im Bericht");
        gesehen.push(name.clone());
        assert!(ms.is_finite() && *ms >= 0.0, "{name}: {ms} ms");
    }
    // Dasselbe Stammbuch, derselbe Plan: Folge-Frames melden dieselbe
    // Stufenliste (der Graph ist fuer diese Konfiguration fix).
    assert!(
        gesehen.contains(&"d-light".to_string()) && gesehen.contains(&"d-tonemap".to_string()),
        "Licht- und Tonemap-Stufe sind immer im Plan: {gesehen:?}"
    );
    assert!(summe < 60_000.0, "Summe unplausibel: {summe} ms");
    println!("PASSBERICHT: {bericht:?}");

    // Und weiter: Frame 3 mit Poll, Frame 4 hebt — die Uhr radelt erneut.
    frame(&mut be, &mesh, &surf);
    let _ = be.read_deferred_rgba().expect("readback 3");
    frame(&mut be, &mesh, &surf);
    let _ = be.read_deferred_rgba().expect("readback 4");
    let zweiter = be
        .gpu_passbericht()
        .expect("zweiter Bericht — Uhr bleibt bereit");
    assert_eq!(
        zweiter.len(),
        bericht.len(),
        "derselbe Plan, dieselbe Stufenanzahl"
    );
    for ((a, _), (b, _)) in bericht.iter().zip(&zweiter) {
        assert_eq!(a, b, "Stufenfolge bleibt gleich");
    }
}
