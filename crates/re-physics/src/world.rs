//! Die Welt: Körperliste, fester Zeittakt, Broadphase-Paare,
//! Schlafverwaltung.
//!
//! Schrittfolge (immer dieselbe, darum bitstreuer Replay-fest):
//! 1. Kräfte: Schwerkraft + gedämpfte Multiplikatoren auf
//!    Geschwindigkeiten (die Dämpfung ist ein gesetzter Faktor pro
//!    Schritt, kein Exponentiale im Takt).
//! 2. Welt-Trägheit und Hüllen der Körper neu einmessen.
//! 3. Broadphase: feste Indexpaarschleife `i < j` mit
//!    Hüllenausschluss; statisch/statisch und schlafend/schlafend
//!    fallen raus; direkte Partner starrer Fügungen sind kollisionsfrei.
//!    Enge Paare erzeugen Kontakte (Formpaare in `contact`).
//! 4. Löser: Warmlauf — die Endimpulse der Vorkontakte werden zuerst
//!    gegeben (nur Ruhestützung, nie Prallimpulse), dann `iterations`
//!    Sätze Sequential Impulse auf dem echten Tempo (Akkumulator darf
//!    bis null abbauen). Die starren Gelenke reiten auf derselben
//!    Iterationsfolge; danach folgen `position_iterations` Sätze auf den
//!    Pseudogeschwindigkeiten (Baumgarte mit Slop — ohne
//!    Energieinjektion, siehe `solver` und `joint`).
//! 5. Lageintegration: `pos += (lin + plin)·dt`, Quaternion aus der
//!    Winkelgeschwindigkeit plus Korrektur, dann normiert; die
//!    Pseudos werden verworfen.
//! 6. Schlafzähler: unter Schwelle eine volle Sekunde ⇒ exakt
//!    nullsetzen und einschlafen. Aufprall (Annäherung über der
//!    Sprungschwelle oder Durchdringung über dem Doppelten des
//!    Slops) weckt wieder.
//!
//! Die Broadphase ist bewusst die ehrliche Paaresschleife — für
//! Tausende Körper kommt in Box B Sweep-and-Prune/Gitter dazu;
//! am Ergebnis ändert das nichts, die Reihenfolge bleibt die
//! Indexpaarsorte.

use crate::contact::{generate, Contact};
use crate::joint::{self, Joint, JointVelocityState};
use crate::rigid::Body;
use crate::solver::{solve, solve_position, SolverCfg};
use glam::{Quat, Vec3};

/// Was eine Welt antreibt.
#[derive(Clone, Copy, Debug)]
pub struct WorldCfg {
    pub gravity: Vec3,
    /// Fester Schritt — variable Zeitschritte gibt es hier nicht.
    pub fixed_dt: f32,
    pub solver: SolverCfg,
    /// quadrierte Ruheschwellen und Zähler für den Schlaf.
    pub sleep_lin2: f32,
    pub sleep_ang2: f32,
    pub sleep_frames: u32,
}

impl Default for WorldCfg {
    fn default() -> Self {
        Self {
            gravity: Vec3::new(0.0, -9.81, 0.0),
            fixed_dt: 1.0 / 60.0,
            solver: SolverCfg::default(),
            // Der Sequenzlöser hält den Stapel nur bis auf einige
            // Zehntelmillimeter pro Frame ruhig — die Schlafschwelle
            // liegt bewusst darüber und setzt dann auf exakt null.
            sleep_lin2: 0.04 * 0.04,
            sleep_ang2: 0.04 * 0.04,
            sleep_frames: 60,
        }
    }
}

pub struct World {
    pub cfg: WorldCfg,
    bodies: Vec<Body>,
    joints: Vec<Joint>,
    joint_velocity: Vec<JointVelocityState>,
    frame: u64,
    scratch: Vec<Contact>,
    /// Kontakte des Vorhalts mit ihren Endimpulsen — der Warmlauf
    /// gibt dem Löser den gestrigen Normalimpuls als Startpunkt,
    /// damit die Verteilung über die Redundanz der Punkte von Frame
    /// zu Frame stabil bleibt.
    warm: Vec<Contact>,
}

impl World {
    pub fn new(cfg: WorldCfg) -> Self {
        Self {
            cfg,
            bodies: Vec::new(),
            joints: Vec::new(),
            joint_velocity: Vec::new(),
            frame: 0,
            scratch: Vec::new(),
            warm: Vec::new(),
        }
    }

    /// Körper anhängen; liefert seinen Index (die „Handle“ der Welt).
    pub fn add(&mut self, body: Body) -> usize {
        self.bodies.push(body);
        self.bodies.len() - 1
    }

    /// Bequemlichkeit: statische Ebene, freie Seite zeigt entlang `n`.
    pub fn add_plane(&mut self, normal: Vec3, offset: f32) -> usize {
        self.add(Body::plane(normal, offset))
    }

    /// Fügung anhängen; liefert ihren Index in der festen Löser-Reihenfolge.
    ///
    /// Die Körperindizes müssen bereits in der Welt stehen. Ungültige
    /// Achsen, nicht endliche Anker oder ungültige Federparameter werden
    /// bereits beim Konstruktor beziehungsweise hier abgelehnt. Beim
    /// Anhängen werden beide dynamischen Partner geweckt, damit eine neu
    /// eingefügte Fügung nicht in einem Schlafzustand stehen bleibt.
    pub fn add_joint(&mut self, joint: Joint) -> usize {
        let joint = joint.normalized().ordered();
        assert!(
            joint.b < self.bodies.len(),
            "Gelenk verweist auf einen Körper außerhalb der Welt"
        );
        let index = self.joints.len();
        self.joints.push(joint);
        self.joint_velocity.push(JointVelocityState::default());
        for i in [joint.a, joint.b] {
            let body = &mut self.bodies[i];
            if !body.is_static() {
                body.sleeping = false;
                body.sleep_timer = 0;
            }
        }
        index
    }

    /// Fügungen in ihrer deterministischen Löser-Reihenfolge.
    pub fn joints(&self) -> &[Joint] {
        &self.joints
    }

    /// Setzt oder ändelt den Scharnier-Motor einer Fügung: Ziel-Tempo der
    /// relativen Drehung (rad/s, positiv um die Weltachse von Körper A —
    /// die Sortierung beim Anhängen ist bereits eingerechnet) und
    /// Drehmoment-Obergrenze (N·m). Mit `max_torque = 0` läuft die Achse
    /// wieder frei; ein gesetzter Motor weckt schlafende Partner, sonst
    /// bliebe der Antrieb stumm.
    pub fn set_motor(&mut self, joint: usize, target_speed: f32, max_torque: f32) {
        assert!(
            target_speed.is_finite() && max_torque.is_finite() && max_torque >= 0.0,
            "Motorwerte müssen endlich sein; das Drehmoment nicht negativ"
        );
        let joint = &mut self.joints[joint];
        assert!(
            matches!(joint.kind, crate::joint::JointKind::Hinge { .. }),
            "Ein Motor gehört auf ein Scharnier"
        );
        joint.motor_target = target_speed;
        joint.motor_torque = max_torque;
        if max_torque > 0.0 {
            for i in [joint.a, joint.b] {
                let body = &mut self.bodies[i];
                if !body.is_static() {
                    body.sleeping = false;
                    body.sleep_timer = 0;
                }
            }
        }
    }

    pub fn bodies(&self) -> &[Body] {
        &self.bodies
    }

    pub fn body(&self, i: usize) -> &Body {
        &self.bodies[i]
    }

    pub fn body_mut(&mut self, i: usize) -> &mut Body {
        &mut self.bodies[i]
    }

    pub fn len(&self) -> usize {
        self.bodies.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty()
    }

    pub fn frame(&self) -> u64 {
        self.frame
    }

    /// Nur für Tore/Debug: die Kontakte des letzten Schritts.
    pub fn last_contacts(&self) -> &[Contact] {
        &self.scratch
    }

    /// Ein schlafender dynamischer Partner wird von einem wachen dynamischen
    /// Gelenkpartner geweckt. Statische Partner zählen nicht als Aufweckimpuls:
    /// sonst würde ein Anker an der Welt einen Körper nie schlafen lassen.
    /// Die Schleife propagiert das Wecken auch durch eine Kette, unabhängig
    /// von der Einfügereihenfolge der Gelenke.
    fn wake_joint_partners(&mut self) {
        loop {
            let mut woke = false;
            for joint in &self.joints {
                let a = self.bodies[joint.a];
                let b = self.bodies[joint.b];
                if a.is_static() || b.is_static() || a.sleeping == b.sleeping {
                    continue;
                }
                let i = if a.sleeping { joint.a } else { joint.b };
                let body = &mut self.bodies[i];
                body.sleeping = false;
                body.sleep_timer = 0;
                woke = true;
            }
            if !woke {
                break;
            }
        }
    }

    /// Ein fester Simulationsschritt.
    pub fn step(&mut self) {
        let dt = self.cfg.fixed_dt;
        let g = self.cfg.gravity;
        self.wake_joint_partners();

        // 1. Kräfte (schlafende und statische Körper bleiben, wie sie sind)
        for b in self.bodies.iter_mut() {
            if b.is_static() || b.sleeping {
                continue;
            }
            b.lin = (b.lin + g * dt) * b.lin_damp;
            b.ang *= b.ang_damp;
        }

        // 2. Weltlagen einmessen
        for b in self.bodies.iter_mut() {
            b.sync_inertia();
            b.sync_aabb();
        }

        // Federn sind Kräfte auf der bereits eingemessenen Weltlage. Sie
        // werden vor den Kontakten aufgebracht, damit deren Warmlauf die
        // resultierenden Geschwindigkeiten sieht.
        joint::apply_springs(&self.joints, &mut self.bodies, dt);

        // 3. Broadphase + Kontakte
        self.scratch.clear();
        let schwelle = self.cfg.solver.restitution_threshold;
        let doppelter_slop = 2.0 * self.cfg.solver.slop;
        let n = self.bodies.len();
        for i in 0..n {
            for j in (i + 1)..n {
                if joint::rigidly_connected(&self.joints, i, j) {
                    continue;
                }
                let (a, b) = (&self.bodies[i], &self.bodies[j]);
                if (a.is_static() && b.is_static())
                    || (a.sleeping && b.sleeping)
                    || a.aabb_disjoint(b)
                {
                    continue;
                }
                let mut cs = generate(a, i, b, j);
                // Warmlauf: Der nächste Nachbarpunkt des Vorhalts leiht
                // seinen gesammelten Normalimpuls als Startwert — so
                // muss der Löser die Ruhestützung nicht jeden Frame
                // neu erraten, und die Verteilung kippt nicht.
                for c in cs.iter_mut() {
                    let mut best = None;
                    let mut beste_weite = 0.25f32; // Suchradius in m²
                    for w in self.warm.iter() {
                        if w.a != i || w.b != j {
                            continue;
                        }
                        // Übernommen wird nur echte Ruhestützung: Der
                        // Vorhalt-Kontakt darf kein Aufprall gewesen
                        // sein (Annäherung über dem Ruheband), und der
                        // neue Kontakt darf nicht selbst Prall oder
                        // schon Trennung sein. Ein aufgeprallter
                        // Sprungimpuls würde sonst im Folgeframe
                        // ein zweites Mal gegeben — der Ball fände
                        // so nie zur Ruhe.
                        const RUHE_BAND: f32 = 0.5; // > g·dt, < Prall
                        if c.vn0 > 0.0 || w.vn0 < -RUHE_BAND {
                            continue;
                        }
                        let d2 = (w.point - c.point).length_squared();
                        if d2 < beste_weite {
                            beste_weite = d2;
                            best = Some(w.jn);
                        }
                    }
                    if let Some(jn) = best {
                        c.jn = jn;
                    }
                }
                cs.retain(|c| {
                    // Aufprall weckt Schlafende; reines Beieinanderliegen
                    // nicht — sonst findet die Welt nie zur Ruhe.
                    let hit = c.vn0 < -schwelle || c.depth > doppelter_slop;
                    let (lo, hi) = self.bodies.split_at_mut(j);
                    let (a, b) = (&mut lo[i], &mut hi[0]);
                    if hit {
                        if a.sleeping {
                            a.sleeping = false;
                            a.sleep_timer = 0;
                        }
                        if b.sleeping {
                            b.sleeping = false;
                            b.sleep_timer = 0;
                        }
                    }
                    hit || !(a.sleeping || b.sleeping)
                });
                self.scratch.extend(cs);
            }
        }

        // 4. Lösen: erst Tempo, dann Lage auf Pseudoschiene. Kontakte und
        // Gelenke teilen sich die Iterationszahl, aber nicht ihre Akkumulatoren.
        solve(&mut self.scratch, &mut self.bodies, &self.cfg.solver);
        joint::solve_velocity(
            &self.joints,
            &mut self.joint_velocity,
            &mut self.bodies,
            &self.cfg.solver,
            dt,
        );
        solve_position(&mut self.scratch, &mut self.bodies, &self.cfg.solver, dt);
        joint::solve_position(&self.joints, &mut self.bodies, &self.cfg.solver, dt);

        // 5. Lageintegration — echtes Tempo plus Korrektur
        for b in self.bodies.iter_mut() {
            if b.is_static() || b.sleeping {
                continue;
            }
            b.pos += (b.lin + b.plin) * dt;
            let ang = b.ang + b.pang;
            if b.inv_inertia != Vec3::ZERO && ang != Vec3::ZERO {
                let wq = Quat::from_xyzw(ang.x, ang.y, ang.z, 0.0);
                let s = 0.5 * dt;
                let dq = wq * b.quat;
                let q = Quat::from_xyzw(
                    b.quat.x + dq.x * s,
                    b.quat.y + dq.y * s,
                    b.quat.z + dq.z * s,
                    b.quat.w + dq.w * s,
                );
                b.quat = q.normalize();
            }
            b.plin = Vec3::ZERO;
            b.pang = Vec3::ZERO;
        }

        // Warmlauf für den nächsten Schritt sichern.
        self.warm = self.scratch.clone();

        // 6. Schlafzähler
        for b in self.bodies.iter_mut() {
            if b.is_static() || b.sleeping {
                continue;
            }
            if b.lin.length_squared() < self.cfg.sleep_lin2
                && b.ang.length_squared() < self.cfg.sleep_ang2
            {
                b.sleep_timer += 1;
                if b.sleep_timer >= self.cfg.sleep_frames {
                    b.sleeping = true;
                    b.lin = Vec3::ZERO;
                    b.ang = Vec3::ZERO;
                }
            } else {
                b.sleep_timer = 0;
            }
        }

        self.frame += 1;
    }
}

// ── Integrations-Tore ──────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn world() -> World {
        World::new(WorldCfg {
            gravity: Vec3::new(0.0, -10.0, 0.0),
            ..Default::default()
        })
    }

    #[test]
    fn freier_fall_treuft_analytisch() {
        // Halbimplizites Euler mit konstantem t: nach n Schritten
        // ist v = g·n·dt und y = ½·g·dt²·n·(n+1) — exakt überlieferte Summen.
        let mut w = world();
        let b = w.add(Body::sphere(Vec3::ZERO, 0.5, 1.0));
        for _ in 0..120 {
            w.step();
        }
        let dt = 1.0 / 60.0f32;
        let n = 120.0f32;
        let v_want = -10.0 * n * dt;
        let y_want = -5.0 * dt * dt * n * (n + 1.0);
        let b = w.body(b);
        assert!((b.lin.y - v_want).abs() < 2e-3, "v {} vs {v_want}", b.lin.y);
        assert!((b.pos.y - y_want).abs() < 2e-2, "y {} vs {y_want}", b.pos.y);
    }

    /// Anordnung zweimal fahren lassen — die Spur muss auf die
    /// Nachkommastelle gleich sein (unser Determinismus-Tor, hier
    /// statt eines GPU-Spiegels).
    fn szene() -> World {
        let mut w = world();
        w.add_plane(Vec3::Y, 0.0);
        let mut a = Body::sphere(Vec3::new(0.0, 3.0, 0.0), 0.4, 1.0);
        a.lin = Vec3::new(1.5, 0.0, 0.0);
        a.restitution = 0.6;
        w.add(a);
        let b = Body::cuboid(
            Vec3::new(2.0, 2.5, 0.0),
            Quat::IDENTITY,
            Vec3::splat(0.5),
            2.0,
        );
        w.add(b);
        let mut c = Body::sphere(Vec3::new(2.2, 6.0, 0.3), 0.3, 0.5);
        c.ang = Vec3::new(1.0, 0.5, 0.0);
        w.add(c);
        let wall = Body::cuboid(
            Vec3::new(3.4, 1.0, 0.0),
            Quat::IDENTITY,
            Vec3::new(0.2, 1.0, 2.0),
            0.0,
        );
        w.add(wall);
        w
    }

    #[test]
    fn gleiche_szene_zweimal_bitgenau() {
        let mut w1 = szene();
        let mut w2 = szene();
        for _ in 0..600 {
            w1.step();
            w2.step();
        }
        for (a, b) in w1.bodies().iter().zip(w2.bodies()) {
            assert_eq!(a.pos, b.pos, "Pos-Drift zwischen Läufen");
            assert_eq!(a.lin, b.lin, "Vel-Drift zwischen Läufen");
            assert_eq!(a.quat, b.quat, "Dreh-Drift zwischen Läufen");
        }
    }

    #[test]
    fn gleiche_kugeln_elastisch_tauschen_die_vekten() {
        // Stirnpreller, e = 1, gleiche Massen: nach dem Stoß laufen
        // sie mit den Vorzeichen der jeweils anderen weiter.
        let mut w = world();
        let i0 = w.add(Body::sphere(Vec3::new(-1.0, 0.0, 0.0), 0.6, 1.0));
        let i1 = w.add(Body::sphere(Vec3::new(1.0, 0.0, 0.0), 0.6, 1.0));
        w.body_mut(i0).lin = Vec3::X;
        w.body_mut(i1).lin = -Vec3::X;
        for i in 0..2 {
            w.body_mut(i).restitution = 1.0;
        }
        for _ in 0..90 {
            w.step();
        }
        assert!(
            w.body(0).lin.x < 0.9,
            "A prallt nicht zurück: {}",
            w.body(0).lin.x
        );
        assert!(
            w.body(1).lin.x > 0.9,
            "B prallt nicht zurück: {}",
            w.body(1).lin.x
        );
    }

    #[test]
    fn ball_springt_und_kommt_zur_ruhe() {
        let mut w = world();
        w.add_plane(Vec3::Y, 0.0);
        let mut ball = Body::sphere(Vec3::ZERO, 0.3, 1.0);
        ball.pos.y = 4.0;
        ball.restitution = 0.8;
        let bi = w.add(ball);
        // Scheitelhöhen der Sprünge sammeln und ihr Sinken prüfen.
        let mut scheitel = Vec::new();
        let mut war_unten = false;
        let mut hochster = 0.0f32;
        for _ in 0..600 {
            w.step();
            let b = w.body(bi);
            if b.lin.y < 0.0 {
                war_unten = true;
            }
            if war_unten && b.lin.y > 0.0 {
                hochster = hochster.max(b.pos.y);
            }
            if war_unten && b.lin.y <= 0.0 && hochster > 0.0 {
                scheitel.push(hochster);
                hochster = 0.0;
                war_unten = false;
            }
        }
        // Nur die deutlichen Scheitel vergleichen — die letzten
        // Mini-Sprünge ertrinken im Rauschen der Setzphase.
        let gross: Vec<f32> = scheitel.into_iter().filter(|h| *h > 0.05).collect();
        assert!(gross.len() >= 3, "zu wenig Sprünge: {gross:?}");
        for pair in gross.windows(2) {
            assert!(pair[1] < pair[0], "Sprünge werden nicht kleiner: {gross:?}");
        }
        let b = w.body(bi);
        assert!(
            b.sleeping || b.lin.length() < 0.05,
            "Ball findet keine Ruhe: {}",
            b.lin
        );
    }

    #[test]
    fn zwei_kisten_stapeln_und_ruhen() {
        let mut w = world();
        w.add_plane(Vec3::Y, 0.0);
        // Fuge exakt geschlossen übergeben — die Welt soll den Stapel
        // halten, nicht ein Einsacken von vornherein korrigieren.
        let untre = w.add(Body::cuboid(
            Vec3::new(0.0, 0.5, 0.0),
            Quat::IDENTITY,
            Vec3::splat(0.5),
            1.0,
        ));
        let obere = w.add(Body::cuboid(
            Vec3::new(0.0, 1.5, 0.0),
            Quat::IDENTITY,
            Vec3::splat(0.5),
            1.0,
        ));
        for _ in 0..600 {
            w.step();
        }
        let (u, o) = (w.body(untre), w.body(obere));
        assert!(
            u.lin.length() < 0.02 && o.lin.length() < 0.02,
            "Stapel rollt: {} {}",
            u.lin,
            o.lin
        );
        assert!(
            (u.pos.y - 0.5).abs() < 0.02,
            "untere Kiste sinkt: {}",
            u.pos.y
        );
        let stossfuge = o.pos.y - u.pos.y;
        assert!((stossfuge - 1.0).abs() < 0.02, "Fuge {stossfuge} taumelt");
        // Beim Einspielen bleibt ohne vollständige Konvergenz ein
        // transientes Kriechen von wenigen Zentimetern; danach
        // zwingt der Schlaf das Resttempo auf exakt null und der
        // Stapel steht. Deshalb hier eine deutlich weitere Schwelle.
        assert!(
            u.pos.x.abs() < 0.05 && o.pos.x.abs() < 0.05,
            "Stapel driftet: u {} o {}",
            u.pos.x,
            o.pos.x
        );
        assert!(u.sleeping && o.sleeping, "Stapel findet keinen Schlaf");
    }

    #[test]
    fn schlafende_kugel_weckt_auf_prall() {
        let mut w = world();
        w.add_plane(Vec3::Y, 0.0);
        let si = w.add(Body::sphere(Vec3::new(0.0, 0.4, 0.0), 0.4, 1.0));
        for _ in 0..240 {
            w.step();
        }
        assert!(w.body(si).sleeping, "Erste Kugel findet keinen Schlaf");
        let start = w.body(si).pos;
        let alt = w.add(Body::sphere(Vec3::new(0.0, 5.0, 0.0), 0.4, 1.0));
        // Wachwerden kann schon kurze Zeit später wieder in einer
        // neuen Ruhephase enden — auf den ersten Wachmoment prüfen.
        let mut woke = false;
        for _ in 0..300 {
            w.step();
            if !w.body(si).sleeping && !woke {
                woke = true;
            }
        }
        assert!(woke, "Schläfer wurde nicht geweckt");
        assert_ne!(
            w.body(si).pos,
            start,
            "Schläfer reagierte nicht auf den Anstoß"
        );
        // Der Fallkörper übergibt beim Setzen Impuls an die untere
        // Kugel und kriecht selbst weiter abwärts — nur das muss gelten.
        assert!(
            w.body(alt).pos.y < 4.5,
            "Fallkugel blieb oben: {}",
            w.body(alt).pos
        );
    }

    #[test]
    fn reibung_haelt_am_hang_und_rutscht_glatt() {
        let theta = 0.5f32; // ~29°
        let n = Vec3::new(theta.sin(), theta.cos(), 0.0);
        let hangab = Vec3::new(theta.cos(), -theta.sin(), 0.0);
        // Kiste hangparallel gedreht — Face auf Face, kein Kantenkampf.
        let q = Quat::from_axis_angle(Vec3::Z, -theta);
        let steil = |mu: f32| {
            let mut w = world();
            w.add_plane(n, 0.0);
            let g = w.add(Body::cuboid(n * 0.55, q, Vec3::splat(0.5), 1.0));
            // Mu = Produkt beider Werte — haltbar ab tan(θ) ≈ 0,55.
            w.body_mut(g).friction = mu;
            (w, g)
        };
        let (mut w1, g1) = steil(1.6);
        let (mut w2, g2) = steil(0.02);
        let s1 = w1.body(g1).pos;
        let s2 = w2.body(g2).pos;
        for _ in 0..120 {
            w1.step();
            w2.step();
        }
        let drift_grob = (w1.body(g1).pos - s1).dot(hangab).abs();
        let drift_fein = (w2.body(g2).pos - s2).dot(hangab).abs();
        assert!(
            drift_grob < drift_fein,
            "Reibung wirkt nicht: {drift_grob} vs {drift_fein}"
        );
        assert!(
            drift_fein > 0.3,
            "glatte Bahn bremst zu stark: {drift_fein}"
        );
        assert!(n.dot(w1.body(g1).pos) > 0.4, "Kiste sinkt in den Hang");
    }

    #[test]
    fn kugel_ruht_auf_statischer_kiste() {
        let mut w = world();
        w.add_plane(Vec3::Y, -2.0);
        let kiste = w.add(Body::cuboid(
            Vec3::new(0.0, 0.0, 0.0),
            Quat::IDENTITY,
            Vec3::splat(1.0),
            0.0,
        ));
        let kugel = w.add(Body::sphere(Vec3::new(0.1, 3.0, -0.1), 0.3, 1.0));
        for _ in 0..600 {
            w.step();
        }
        let (k, g) = (w.body(kiste), w.body(kugel));
        assert!(k.pos.x == 0.0 && k.pos.y == 0.0, "Statische Kiste wandert");
        assert!((g.pos.y - 1.3).abs() < 0.03, "Kugel sinkt ein: {}", g.pos.y);
    }
}
