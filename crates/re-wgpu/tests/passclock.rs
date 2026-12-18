//! Beweis für M19 Kiste 4 (GPU-Pass-Zeitnehmer, erster Schritt): die
//! Uhr stampelt drei benannte Compute-Pässe, die Runde kommt per
//! `map_async` heim, und der Bericht nennt Name und Millisekunden in
//! Registrierungsreihenfolge. Tor 1: unterwegssein ist ehrlich — die
//! zweite Hebung schlägt fehl, solange die erste Runde heim unterwegs
//! ist. Tor 2: die Zahlen sind echt (endlich, nicht beide Zacken 0,
//! end >= begin). Treiber ohne `TIMESTAMP_QUERY` (Box-AC-Tradition):
//! dasselbe Tor beweist die schweigende Uhr — keine Runde, kein
//! Bericht, kein Panic. Läuft headless auf llvmpipe (devki und CI).

use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use re_wgpu::passclock::{PassClock, MAX_SCHLITZE};

/// Hausscher Spin-poll-Blocker (wie in `re_wgpu`'s eigenem block_on).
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

fn boot() -> (wgpu::Device, wgpu::Queue, bool) {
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
            .expect("adapter");
        let f = adapter.features();
        let required = f.intersection(
            wgpu::Features::MULTI_DRAW_INDIRECT_COUNT
                | wgpu::Features::INDIRECT_FIRST_INSTANCE
                | wgpu::Features::TIMESTAMP_QUERY
                | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS,
        );
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("passclock-test"),
                required_features: required,
                required_limits: adapter.limits(),
                ..Default::default()
            })
            .await
            .expect("device");
        let ts = device.features().contains(wgpu::Features::TIMESTAMP_QUERY);
        (device, queue, ts)
    })
}

/// Ein Pass, der nichts tut — nur die Stempel an den Rändern zählt.
fn blinder_pass(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    runde: &re_wgpu::passclock::Runde,
    schlitz: usize,
) {
    let mut enc = device.create_command_encoder(&Default::default());
    {
        let mut cp = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("blinder-pass"),
            timestamp_writes: runde.stempel_rechnen(schlitz),
        });
        cp.insert_debug_marker("passclock");
        drop(cp);
    }
    queue.submit(Some(enc.finish()));
}

#[test]
fn passclock_stempelt_echt_oder_schweigt_ehrlich() {
    let (device, queue, ts) = boot();
    let namen = ["schal", "gbuffer", "licht"];
    let mut uhr = PassClock::new(&device, &queue, &namen);
    assert_eq!(uhr.bereit(), ts, "Bereitschaft folgt dem Treiber");
    assert_eq!(uhr.schlitze(), if ts { namen.len() } else { 0 });

    // Leere und überzählige Namenslisten bauen immer eine stumme Uhr.
    assert!(!PassClock::new(&device, &queue, &[]).bereit());
    let viel: Vec<&str> = (0..=MAX_SCHLITZE).map(|i| BOX[i % BOX.len()]).collect();
    assert!(!PassClock::new(&device, &queue, &viel).bereit());

    if !ts {
        // Schweigende Uhr: keine Runde, kein Bericht — und kein Panic.
        assert!(uhr.heben().is_none());
        assert!(uhr.letzte().is_none());
        println!("PASSCLOCK: Treiber ohne TIMESTAMP_QUERY — Uhr schweigt ehrlich.");
        return;
    }

    // Erste Runde: heben, drei blinde Pässe stempeln, heimschicken.
    let runde = uhr.heben().expect("erste Runde");
    for i in 0..namen.len() {
        blinder_pass(&device, &queue, &runde, i);
    }
    assert!(
        runde.stempel(99).is_none(),
        "außerhalb der Schlitze: kein Stempel"
    );
    uhr.senden(&runde, &device, &queue);

    // Tor 1: unterwegssein ist ehrlich — niemand hebt eine zweite Runde.
    assert!(uhr.heben().is_none(), "eine Runde darf unterwegs sein");

    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("Poll");
    uhr.heimholen();

    // Tor 2: echte Zahlen in Registrierungsreihenfolge.
    let bericht = uhr.letzte().cloned().expect("Bericht nach Wait");
    assert_eq!(bericht.len(), namen.len());
    for (i, (name, ms)) in bericht.iter().enumerate() {
        assert_eq!(name, &namen[i], "Reihenfolge = Registrierung");
        assert!(ms.is_finite() && *ms >= 0.0, "{name}: {ms} ms");
    }
    // Blindpässe messen near-null; die Summe bleibt unter einer plausiblen
    // Decke (Software-Rasterizer eingeschlossen).
    let summe: f64 = bericht.iter().map(|(_, m)| m).sum();
    assert!(summe < 5000.0, "Summe unplausibel: {summe} ms");

    // Nach dem Heimlauf hebt die Uhr wieder — das Rad darf weiterlaufen.
    assert!(uhr.heben().is_some(), "nach dem Heimlauf ist die Uhr frei");
    println!("PASSCLOCK: Bericht {bericht:?}");
}

const BOX: [&str; 8] = ["a", "b", "c", "d", "e", "f", "g", "h"];
