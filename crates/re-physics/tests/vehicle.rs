//! Fahrzeuge auf der Gelenk-Naht (M22, Kiste 3).
//!
//! Ein Kart fährt, weil der Scharnier-Motor das Rad-Tempo schiebt und
//! die Bodenreibung es in Vortrieb übersetzt — alles innerhalb der
//! deterministischen Löser-Naht. Lenken ist Schiebe-Lenkung.

use glam::{Quat, Vec3};
use re_physics::{Body, World, WorldCfg};

/// Ebene bei y = 0 mit griffigem Grund.
fn ground() -> World {
    let mut world = World::new(WorldCfg::default());
    let mut boden = Body::plane(Vec3::Y, 0.0);
    boden.friction = 1.0;
    world.add(boden);
    world
}

const RADIUS: f32 = 0.3;

#[test]
fn das_kart_faehrt_geradeaus() {
    let mut world = ground();
    let kart = world.add_kart(Vec3::ZERO, 0.0, RADIUS, 120.0);
    let start = world.body(kart.chassis).pos;

    world.kart_drive(&kart, 10.0, 10.0, 60.0);
    for _ in 0..240 {
        world.step();
    }

    let fahrt = world.body(kart.chassis).pos - start;
    assert!(fahrt.x > 1.5, "Das Kart kommt nicht voran: {fahrt}");
    assert!(fahrt.z.abs() < 0.4, "Das Kart läuft nicht gerade: {fahrt}");
    for &rad in &kart.wheels {
        let rad = world.body(rad);
        assert!(rad.pos.is_finite() && rad.lin.length() < 50.0);
    }
}

#[test]
fn schiebe_lenkung_dreht_um_hochachse() {
    let mut world = ground();
    let kart = world.add_kart(Vec3::ZERO, 0.0, RADIUS, 120.0);

    // Steuerbord schneller als Backbord — das Kart zieht nach Backbord
    // (negative Z-Seite der Fahrtrichtung nach vorn, also dreht die
    // Hochachse im Uhrzeigersinn von oben).
    world.kart_drive(&kart, 12.0, 4.0, 60.0);
    for _ in 0..180 {
        world.step();
    }

    let pos = world.body(kart.chassis).pos;
    assert!(pos.x > 0.5, "Vorwärts kommt das Kart: {pos}");
    assert!(pos.z < -0.15, "Das Kart lenkt nicht: {pos}");
}

#[test]
fn ohne_motor_bleibt_es_stehen() {
    let mut world = ground();
    let kart = world.add_kart(Vec3::ZERO, 0.0, RADIUS, 120.0);

    // Nur die Schwerkraft setzt die Aufhängung, kein Antrieb.
    for _ in 0..120 {
        world.step();
    }

    let pos = world.body(kart.chassis).pos;
    assert!(
        pos.x.abs() < 0.05 && pos.z.abs() < 0.05,
        "Ohne Motor rollt das Kart davon: {pos}"
    );
    let rad = world.body(kart.wheels[0]);
    assert!(
        rad.ang.length() < 0.05,
        "Die Räder drehen ohne Antrieb: {}",
        rad.ang
    );
}

#[test]
fn bremsen_mit_motor_ziel_null() {
    let mut world = ground();
    let kart = world.add_kart(Vec3::ZERO, 0.0, RADIUS, 120.0);

    world.kart_drive(&kart, 12.0, 12.0, 60.0);
    for _ in 0..120 {
        world.step();
    }
    let flott = world.body(kart.chassis).lin.length();
    assert!(flott > 0.5, "Erst muss es fahren: {flott}");

    // Ziel 0 bei vollem Drehmoment bremst die Achsen aktiv ab.
    world.kart_drive(&kart, 0.0, 0.0, 80.0);
    for _ in 0..120 {
        world.step();
    }
    let still = world.body(kart.chassis).lin.length();
    assert!(
        still < 0.25 * flott,
        "Der Bremsmotor bremst nicht: {still} gegen {flott}"
    );
}

#[test]
fn zweillauf_ist_bitgenau() {
    /// Ein Stand-Eintrag: alle Körper in Bitmustern.
    fn spuren(world: &World) -> Vec<[u32; 24]> {
        world
            .bodies()
            .iter()
            .map(|b| {
                let mut brocken = [0u32; 24];
                brocken[0..3].copy_from_slice(&b.pos.to_array().map(f32::to_bits));
                brocken[3..6].copy_from_slice(&b.lin.to_array().map(f32::to_bits));
                brocken[6..9].copy_from_slice(&b.ang.to_array().map(f32::to_bits));
                brocken[9..13].copy_from_slice(&b.quat.to_array().map(f32::to_bits));
                brocken
            })
            .collect()
    }

    /// Zwei Karts auf einer Welt, abwechselnd beschleunigt und gelenkt.
    fn laeuft() -> Vec<[u32; 24]> {
        let mut world = ground();
        let erstes = world.add_kart(Vec3::ZERO, 0.0, RADIUS, 120.0);
        let zweites = world.add_kart(Vec3::new(0.0, 0.0, 4.0), 0.6, RADIUS, 90.0);
        let mut abdruck = Vec::new();
        for i in 0..360u64 {
            let links = 6.0 + ((i * 7919) % 13) as f32;
            let rechts = 6.0 + ((i * 104729) % 11) as f32;
            if i % 90 == 0 {
                world.kart_drive(&erstes, links, rechts, 60.0);
            }
            if i % 40 == 7 {
                world.kart_drive(&zweites, -rechts, links, 45.0);
            }
            world.step();
            abdruck.extend(spuren(&world));
        }
        abdruck
    }

    let erster = laeuft();
    let zweiter = laeuft();
    assert_eq!(erster.len(), zweiter.len());
    assert!(
        erster
            .iter()
            .any(|brocken| brocken[3] | brocken[4] | brocken[5] != 0),
        "Die Szene bewegt sich nie"
    );
    for (nummer, (a, b)) in erster.iter().zip(&zweiter).enumerate() {
        assert_eq!(a, b, "Zwillingslauf weicht in Spur {nummer} ab");
    }
}

#[test]
fn boot_koppelt_ans_meer() {
    /// Der Rumpf: ein flacher Quader, schwerer als Wasser verdrängt,
    /// aber mitkielnd — die Kopplung hält ihn über die Wasserlinie.
    fn rumpf(world: &mut World) -> usize {
        world.add(Body::cuboid(
            Vec3::new(0.0, -0.4, 0.0),
            Quat::IDENTITY,
            Vec3::new(1.6, 0.35, 0.7),
            900.0,
        ))
    }

    /// Die See: ein stehender Wellenkamm längs X (rein lesend).
    fn wasser(x: f32, _z: f32, zeit: f32) -> f32 {
        (x * 0.5 + zeit).sin() * 0.25
    }

    /// Die M14-Form: die Schleife liest die Oberfläche und schreibt
    /// Auftrieb und Dämpfung als Kraft auf den Körper — `world.step()`
    /// bleibt unverändert und der Takt nutzt nur Grundrechenarten.
    fn schwimme(zeit: &mut f32, welt: &mut World, rumpf: usize) {
        let dt = welt.cfg.fixed_dt;
        *zeit += dt;
        let koerper = welt.body_mut(rumpf);
        let mitte = koerper.pos;
        let tide = wasser(mitte.x, mitte.z, *zeit);
        let grund = koerper.quat * Vec3::Y;
        let kiel = mitte.y - 0.35;
        let eintauch = (tide - kiel).clamp(0.0, 0.7);
        // Auftrieb: gleichgewichtig bei halber Rumpfhöhe im Wasser.
        let kraft = grund * (19_620.0 * eintauch / 0.7);
        koerper.lin += kraft * (koerper.inv_mass * dt);
        // Wellen-Dämpfung: Wasser reibt am Rumpf, nicht an der Luft.
        let dampf = if eintauch > 0.0 { 0.9 } else { 1.0 };
        koerper.lin *= dampf;
        koerper.ang *= dampf;
    }

    fn laeuft() -> Vec<f32> {
        let mut welt = World::new(WorldCfg::default());
        let rumpf = rumpf(&mut welt);
        let mut zeit = 0.0f32;
        let mut spur = Vec::new();
        for _ in 0..600 {
            schwimme(&mut zeit, &mut welt, rumpf);
            welt.step();
            let koerper = welt.body(rumpf);
            spur.push(koerper.pos.y);
            spur.push(koerper.quat.z);
        }
        spur
    }

    let erster = laeuft();
    let zweiter = laeuft();
    assert_eq!(erster, zweiter, "Der Zwillingslauf weicht ab");

    // Nach dem Einschießen muss der Rumpf schwimmend bleiben: nahe an
    // der Wasserlinie, nicht gesunken, nicht ausgeworfen.
    let ende_y = *erster.last().unwrap();
    assert!(
        ende_y > -0.3 && ende_y < 0.6,
        "Der Rumpf schwimmt nicht, sondern {ende_y}"
    );
    let hoehe = erster
        .iter()
        .step_by(2)
        .skip(300)
        .copied()
        .fold(f32::MIN, f32::max);
    let tiefe = erster
        .iter()
        .step_by(2)
        .skip(300)
        .copied()
        .fold(f32::MAX, f32::min);
    assert!(
        hoehe - tiefe > 0.01,
        "Die Welle schaukelt den Rumpf nicht: {hoehe} gegen {tiefe}"
    );
}
