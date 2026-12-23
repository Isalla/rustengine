//! Deterministische Gelenk-Fügung für die Rigid-Body-Welt (M22, Kiste 1).
//!
//! Eine Fügung verbindet zwei Körper über lokale Ankerpunkte. Die Welt
//! sortiert die Körperindizes beim Anhängen und löst die Fügungen immer in
//! ihrer Einfügereihenfolge. Damit ist eine Kette nicht von einer
//! Hashmap- oder parallelen Abarbeitung abhängig.
//!
//! * [`JointKind::BallSocket`] hält die beiden Ankerpunkte zusammen und lässt
//!   drei Drehfreiheitsgrade.
//! * [`JointKind::Hinge`] hält zusätzlich die beiden senkrecht zur
//!   Scharnierachse stehenden relativen Drehgeschwindigkeiten. Die Drehung
//!   um die Achse selbst bleibt frei.
//! * [`JointKind::Spring`] ist eine gedämpfte Feder zwischen den Ankern.
//!   Ihre Kraft wird vor dem Kontaktlöser als Impuls mit `dt` aufgebracht;
//!   die Integrationsregel ist das bereits verwendete semiimplizite Euler.
//!
//! Der Geschwindigkeits- und Positionspass benutzen dieselbe
//! Effektivmassen-Rechnung wie die Kontakte. Der Positionspass schreibt nur
//! in `plin`/`pang` und injiziert dadurch keine Energie in das echte Tempo.
//! Es gibt keine transzendenten Funktionen im Simulationsschritt.

use crate::rigid::Body;
use crate::solver::SolverCfg;
use glam::{Quat, Vec3};

/// Art und Parameter einer Fügung.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JointKind {
    /// Drei Translations-Zwänge an den Ankerpunkten.
    BallSocket,
    /// Punkt-Anker plus eine frei drehbare Scharnierachse.
    ///
    /// `axis_a` und `axis_b` sind lokale Achsen der beiden Körper. Bei einer
    /// bereits ausgerichteten Ausgangslage sind beide gleich; mit
    /// [`Joint::hinge_with_axes`] lassen sich auch verschiedene Bind-Poses
    /// beschreiben.
    Hinge { axis_a: Vec3, axis_b: Vec3 },
    /// Gedämpfte Feder zwischen den Ankern.
    ///
    /// `rest_length` ist der Ruheabstand der Anker in Metern,
    /// `stiffness` die Federkonstante und `damping` der relative
    /// Geschwindigkeitsdämpfer. Alle Werte müssen endlich und nicht negativ
    /// sein; `rest_length` darf null sein.
    Spring {
        rest_length: f32,
        stiffness: f32,
        damping: f32,
    },
}

/// Eine Fügung zwischen den Weltindizes `a` und `b`.
///
/// Die Konstruktoren normalisieren Achsen und prüfen die Parameter. Die Welt
/// sortiert `a < b` beim Anhängen; dabei werden auch Anker und Scharnierachsen
/// vertauscht, damit die physikalische Bedeutung unverändert bleibt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Joint {
    pub a: usize,
    pub b: usize,
    /// Ankerpunkt im lokalen Koordinatensystem von Körper A.
    pub anchor_a: Vec3,
    /// Ankerpunkt im lokalen Koordinatensystem von Körper B.
    pub anchor_b: Vec3,
    pub kind: JointKind,
    /// Scharnier-Motor: Ziel der relativen Winkelgeschwindigkeit um die
    /// Achse (rad/s, positiv um die Weltachse von Körper A), in Schritten
    /// mit `b − a` gemessen. Nur für [`JointKind::Hinge`] wirksam.
    pub motor_target: f32,
    /// Höchstes Drehmoment des Motors (N·m). Die world rechnet daraus pro
    /// Schritt den Impulsobergrenzwert `motor_torque · dt`.
    pub motor_torque: f32,
}

impl Joint {
    /// Kugelgelenk: Die Weltpunkte der beiden lokalen Anker sollen zusammenfallen.
    pub fn ball_socket(a: usize, b: usize, anchor_a: Vec3, anchor_b: Vec3) -> Self {
        Self {
            a,
            b,
            anchor_a,
            anchor_b,
            kind: JointKind::BallSocket,
            motor_target: 0.0,
            motor_torque: 0.0,
        }
    }

    /// Scharnier mit derselben lokalen Achse auf beiden Seiten.
    ///
    /// Für eine bereits gedrehte Bind-Pose ist [`Joint::hinge_with_axes`]
    /// die genauere Konstruktorvariante.
    pub fn hinge(a: usize, b: usize, anchor_a: Vec3, anchor_b: Vec3, axis: Vec3) -> Self {
        Self::hinge_with_axes(a, b, anchor_a, anchor_b, axis, axis)
    }

    /// Scharnier mit getrennt angegebenen lokalen Achsen.
    pub fn hinge_with_axes(
        a: usize,
        b: usize,
        anchor_a: Vec3,
        anchor_b: Vec3,
        axis_a: Vec3,
        axis_b: Vec3,
    ) -> Self {
        Self {
            a,
            b,
            anchor_a,
            anchor_b,
            kind: JointKind::Hinge {
                axis_a: unit_axis(axis_a),
                axis_b: unit_axis(axis_b),
            },
            motor_target: 0.0,
            motor_torque: 0.0,
        }
    }

    /// Legt den Scharnier-Motor fest: relative Ziel-Winkelgeschwindigkeit
    /// (rad/s, positiv um die Weltachse von Körper A) und höchstes
    /// Drehmoment (N·m). Nur für Scharniere erlaubt — Räder, Winden und
    /// Propeller drehen an Achsen, nicht an Punkten.
    pub fn with_motor(mut self, target_speed: f32, max_torque: f32) -> Self {
        assert!(
            matches!(self.kind, JointKind::Hinge { .. }),
            "Ein Motor gehört auf ein Scharnier"
        );
        assert!(
            target_speed.is_finite() && max_torque.is_finite() && max_torque >= 0.0,
            "Motorwerte müssen endlich sein; das Drehmoment nicht negativ"
        );
        self.motor_target = target_speed;
        self.motor_torque = max_torque;
        self
    }

    /// Gedämpfte Feder zwischen zwei Ankerpunkten.
    pub fn spring(
        a: usize,
        b: usize,
        anchor_a: Vec3,
        anchor_b: Vec3,
        rest_length: f32,
        stiffness: f32,
        damping: f32,
    ) -> Self {
        assert!(
            rest_length.is_finite() && rest_length >= 0.0,
            "Feder-Ruheabstand muss endlich und nicht negativ sein"
        );
        assert!(
            stiffness.is_finite() && stiffness >= 0.0,
            "Federkonstante muss endlich und nicht negativ sein"
        );
        assert!(
            damping.is_finite() && damping >= 0.0,
            "Federdämpfung muss endlich und nicht negativ sein"
        );
        Self {
            a,
            b,
            anchor_a,
            anchor_b,
            kind: JointKind::Spring {
                rest_length,
                stiffness,
                damping,
            },
            motor_target: 0.0,
            motor_torque: 0.0,
        }
    }

    /// Prüft auch direkt konstruierte Werte und normalisiert die Achsen.
    pub(crate) fn normalized(mut self) -> Self {
        assert_ne!(
            self.a, self.b,
            "Ein Gelenk braucht zwei verschiedene Körper"
        );
        assert!(
            finite_vec(self.anchor_a) && finite_vec(self.anchor_b),
            "Gelenkanker müssen endlich sein"
        );
        assert!(
            self.motor_target.is_finite()
                && self.motor_torque.is_finite()
                && self.motor_torque >= 0.0,
            "Motorwerte müssen endlich sein; das Drehmoment nicht negativ"
        );
        if self.motor_target != 0.0 || self.motor_torque != 0.0 {
            assert!(
                matches!(self.kind, JointKind::Hinge { .. }),
                "Ein Motor gehört auf ein Scharnier"
            );
        }
        match &mut self.kind {
            JointKind::BallSocket => {}
            JointKind::Hinge { axis_a, axis_b } => {
                *axis_a = unit_axis(*axis_a);
                *axis_b = unit_axis(*axis_b);
            }
            JointKind::Spring {
                rest_length,
                stiffness,
                damping,
            } => {
                assert!(
                    rest_length.is_finite() && *rest_length >= 0.0,
                    "Feder-Ruheabstand muss endlich und nicht negativ sein"
                );
                assert!(
                    stiffness.is_finite() && *stiffness >= 0.0,
                    "Federkonstante muss endlich und nicht negativ sein"
                );
                assert!(
                    damping.is_finite() && *damping >= 0.0,
                    "Federdämpfung muss endlich und nicht negativ sein"
                );
            }
        }
        self
    }

    /// Bringt die Weltindizes in die für den Löser notwendige Sortierung.
    pub(crate) fn ordered(mut self) -> Self {
        if self.a > self.b {
            std::mem::swap(&mut self.a, &mut self.b);
            std::mem::swap(&mut self.anchor_a, &mut self.anchor_b);
            // Das Ziel ist `b − a` um A's Achse; vertauscht man die Körper,
            // kehrt sich das Vorzeichen um, die Bedeutung bleibt.
            self.motor_target = -self.motor_target;
            if let JointKind::Hinge { axis_a, axis_b } = &mut self.kind {
                std::mem::swap(axis_a, axis_b);
            }
        }
        self
    }
}

fn finite_vec(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fn unit_axis(axis: Vec3) -> Vec3 {
    assert!(finite_vec(axis), "Gelenkachse muss endlich sein");
    let len2 = axis.length_squared();
    assert!(
        len2.is_finite() && len2 > 1e-12,
        "Gelenkachse muss endlich und nicht null sein"
    );
    let unit = axis / len2.sqrt();
    assert!(
        finite_vec(unit) && unit.length_squared() > 0.5,
        "Gelenkachse konnte nicht normalisiert werden"
    );
    unit
}

fn axes() -> [Vec3; 3] {
    [Vec3::X, Vec3::Y, Vec3::Z]
}

/// Die beiden Körper eines sortierten Gelenks mutable gleichzeitig holen.
fn pair<'a>(bodies: &'a mut [Body], joint: &Joint) -> (&'a mut Body, &'a mut Body) {
    debug_assert!(joint.a < joint.b);
    let (lo, hi) = bodies.split_at_mut(joint.b);
    (&mut lo[joint.a], &mut hi[0])
}

fn world_anchor(body: &Body, local: Vec3) -> Vec3 {
    body.pos + body.quat * local
}

/// Lage nach dem nächsten Integrationsschritt, aber ohne den noch nicht
/// aufgelösten Positionspass. So enthält der Bias die zweite Ordnung der
/// rotierenden Hebelarme, ohne die Pseudo-Geschwindigkeiten doppelt zu zählen.
fn predicted_body(body: &Body, dt: f32) -> Body {
    let mut predicted = *body;
    if predicted.is_static() || predicted.sleeping {
        return predicted;
    }
    predicted.pos += predicted.lin * dt;
    let ang = predicted.ang;
    if predicted.inv_inertia != Vec3::ZERO && ang != Vec3::ZERO {
        let wq = Quat::from_xyzw(ang.x, ang.y, ang.z, 0.0);
        let dq = wq * predicted.quat;
        let s = 0.5 * dt;
        predicted.quat = Quat::from_xyzw(
            predicted.quat.x + dq.x * s,
            predicted.quat.y + dq.y * s,
            predicted.quat.z + dq.z * s,
            predicted.quat.w + dq.w * s,
        )
        .normalize();
    }
    predicted
}

fn effective_point_mass(a: &Body, b: &Body, ra: Vec3, rb: Vec3, n: Vec3) -> f32 {
    let raxn = ra.cross(n);
    let rbxn = rb.cross(n);
    a.inv_mass + b.inv_mass + raxn.dot(a.w_inertia(raxn)) + rbxn.dot(b.w_inertia(rbxn))
}

/// Impulsp `p` auf B, `-p` auf A; Hebelarme sind bereits worldspezifisch.
fn velocity_impulse(a: &mut Body, b: &mut Body, ra: Vec3, rb: Vec3, p: Vec3) {
    a.lin -= p * a.inv_mass;
    b.lin += p * b.inv_mass;
    a.ang -= a.w_inertia(ra.cross(p));
    b.ang += b.w_inertia(rb.cross(p));
}

fn position_impulse(a: &mut Body, b: &mut Body, ra: Vec3, rb: Vec3, p: Vec3) {
    a.plin -= p * a.inv_mass;
    b.plin += p * b.inv_mass;
    a.pang -= a.w_inertia(ra.cross(p));
    b.pang += b.w_inertia(rb.cross(p));
}

fn angular_impulse(a: &mut Body, b: &mut Body, p: Vec3) {
    a.ang -= a.w_inertia(p);
    b.ang += b.w_inertia(p);
}

fn angular_position_impulse(a: &mut Body, b: &mut Body, p: Vec3) {
    a.pang -= a.w_inertia(p);
    b.pang += b.w_inertia(p);
}

fn effective_angular_mass(a: &Body, b: &Body, n: Vec3) -> f32 {
    n.dot(a.w_inertia(n)) + n.dot(b.w_inertia(n))
}

/// Zwei deterministische, senkrecht zur Achse stehende Basisvektoren.
fn perpendicular_basis(axis: Vec3) -> (Vec3, Vec3) {
    let helper = if axis.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let u = axis.cross(helper);
    let u = u / u.length_squared().sqrt();
    let v = axis.cross(u);
    let v = v / v.length_squared().sqrt();
    (u, v)
}

fn normalized_world_axis(body: &Body, local: Vec3) -> Vec3 {
    let v = body.quat * local;
    let len2 = v.length_squared();
    if len2 > 1e-12 {
        v / len2.sqrt()
    } else {
        local
    }
}

fn sleeping_dynamic(body: &Body) -> bool {
    !body.is_static() && body.sleeping
}

fn active(joint: &Joint, bodies: &[Body]) -> bool {
    let a = &bodies[joint.a];
    let b = &bodies[joint.b];
    !(a.is_static() && b.is_static()) && !sleeping_dynamic(a) && !sleeping_dynamic(b)
}

/// Starre Fügungen schalten die Kollision ihrer direkten Partner ab. Sonst
/// würde ein Kontakt am Gelenkanker dem Zwang entgegengesetzt arbeiten.
/// Federn bleiben kollisionsfähig, da sie keine starre Achse erzwingen.
pub(crate) fn rigidly_connected(joints: &[Joint], a: usize, b: usize) -> bool {
    joints.iter().any(|joint| {
        joint.a == a
            && joint.b == b
            && matches!(joint.kind, JointKind::BallSocket | JointKind::Hinge { .. })
    })
}

/// Akkumulierte Impulszeilen eines starren Gelenks. Die Werte bleiben über
/// Schritte erhalten; sie werden beim Warmstart tatsächlich auf das Tempo
/// aufgebracht und in der nächsten Iterationsrunde weiter korrigiert.
///
/// Der Punktimpuls ist weltständig. Der Scharnierimpuls wird zusätzlich in
/// dem lokalen Frame von Körper A aufbewahrt, damit er mit der Achse mitdreht,
/// statt nach einer Drehung in einer neuen Basis alte Skalarwerte zu verwenden.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct JointVelocityState {
    point: Vec3,
    hinge_world: Vec3,
    hinge_local: Vec3,
    hinge_u: Vec3,
    hinge_v: Vec3,
    /// Aufgebrachter Motorimpuls dieses Schritts (pro Schritt neu).
    motor_accum: f32,
}

impl JointVelocityState {
    fn prepare_hinge(&mut self, body: &Body, axis_a: Vec3) {
        let axis = normalized_world_axis(body, axis_a);
        let (u, v) = perpendicular_basis(axis);
        let local = body.quat * self.hinge_local;
        self.hinge_u = u;
        self.hinge_v = v;
        // Numerische Reste entlang der Achse sind kein zulässiger
        // Scharnierimpuls und werden deshalb verworfen.
        self.hinge_world = u * local.dot(u) + v * local.dot(v);
        self.hinge_local = body.quat.conjugate() * self.hinge_world;
    }
}

fn point_velocity_row(a: &mut Body, b: &mut Body, joint: &Joint, n: Vec3, accumulated: &mut Vec3) {
    let pa = world_anchor(a, joint.anchor_a);
    let pb = world_anchor(b, joint.anchor_b);
    let ra = pa - a.pos;
    let rb = pb - b.pos;
    let dv = (b.lin + b.ang.cross(rb)) - (a.lin + a.ang.cross(ra));
    let kn = effective_point_mass(a, b, ra, rb, n);
    if kn <= 1e-12 {
        return;
    }
    let old = accumulated.dot(n);
    let next = old - dv.dot(n) / kn;
    let delta = n * (next - old);
    *accumulated += delta;
    velocity_impulse(a, b, ra, rb, delta);
}

fn angular_velocity_row(a: &mut Body, b: &mut Body, n: Vec3, accumulated: &mut Vec3) {
    let kn = effective_angular_mass(a, b, n);
    if kn <= 1e-12 {
        return;
    }
    let relative = b.ang - a.ang;
    let old = accumulated.dot(n);
    let next = old - relative.dot(n) / kn;
    let delta = n * (next - old);
    *accumulated += delta;
    angular_impulse(a, b, delta);
}

fn warm_start(joints: &[Joint], states: &mut [JointVelocityState], bodies: &mut [Body]) {
    for (joint, state) in joints.iter().zip(states.iter_mut()) {
        if !matches!(joint.kind, JointKind::BallSocket | JointKind::Hinge { .. })
            || !active(joint, bodies)
        {
            *state = JointVelocityState::default();
            continue;
        }
        if let JointKind::Hinge { axis_a, .. } = joint.kind {
            state.prepare_hinge(&bodies[joint.a], axis_a);
        }
        let (a, b) = pair(bodies, joint);
        let pa = world_anchor(a, joint.anchor_a);
        let pb = world_anchor(b, joint.anchor_b);
        let ra = pa - a.pos;
        let rb = pb - b.pos;
        velocity_impulse(a, b, ra, rb, state.point);
        if let JointKind::Hinge { .. } = joint.kind {
            angular_impulse(a, b, state.hinge_world);
        }
    }
}

/// Scharnier-Motoren: jede aktive Achse wird einmal pro Schritt Richtung
/// Ziel-Tempo geschoben, der Impuls ist auf `motor_torque · dt` gedeckelt.
/// Die Achse ist der einzige freie Freiheitsgrad des Scharniers — die
/// Zwangsreihen darunter und die Kontakte sehen das neue Radtempo und
/// übersetzen es in Vortrieb.
fn motor_pass(joints: &[Joint], states: &mut [JointVelocityState], bodies: &mut [Body], dt: f32) {
    for (joint, state) in joints.iter().zip(states.iter_mut()) {
        state.motor_accum = 0.0;
        let JointKind::Hinge { .. } = joint.kind else {
            continue;
        };
        if joint.motor_torque == 0.0 || !active(joint, bodies) {
            continue;
        }
        // `prepare_hinge` hat die Warmstart-Achse schon auf die aktuelle
        // Lage von A gedreht; `u × v` zeigt längs dieser Achse.
        let axis = state.hinge_u.cross(state.hinge_v);
        let kn = {
            let a = &bodies[joint.a];
            let b = &bodies[joint.b];
            effective_angular_mass(a, b, axis)
        };
        if kn <= 1e-12 {
            continue;
        }
        let (a, b) = pair(bodies, joint);
        let rel = (b.ang - a.ang).dot(axis);
        let delta = (joint.motor_target - rel) / kn;
        let grenze = joint.motor_torque * dt;
        let old = state.motor_accum;
        let next = (old + delta).clamp(-grenze, grenze);
        state.motor_accum = next;
        angular_impulse(a, b, axis * (next - old));
    }
}

/// Sequenzieller Geschwindigkeitslöser für alle starren Fügungen.
pub(crate) fn solve_velocity(
    joints: &[Joint],
    states: &mut [JointVelocityState],
    bodies: &mut [Body],
    cfg: &SolverCfg,
    dt: f32,
) {
    warm_start(joints, states, bodies);
    motor_pass(joints, states, bodies, dt);
    for _ in 0..cfg.iterations {
        for (joint, state) in joints.iter().zip(states.iter_mut()) {
            if !matches!(joint.kind, JointKind::BallSocket | JointKind::Hinge { .. })
                || !active(joint, bodies)
            {
                continue;
            }
            let (a, b) = pair(bodies, joint);
            for n in axes() {
                point_velocity_row(a, b, joint, n, &mut state.point);
            }
            if let JointKind::Hinge { .. } = joint.kind {
                angular_velocity_row(a, b, state.hinge_u, &mut state.hinge_world);
                angular_velocity_row(a, b, state.hinge_v, &mut state.hinge_world);
            }
        }
    }
    // Der nächste Warmstart rotiert den Scharnierimpuls mit Körper A.
    for (joint, state) in joints.iter().zip(states.iter_mut()) {
        if let JointKind::Hinge { .. } = joint.kind {
            if active(joint, bodies) {
                let a = &bodies[joint.a];
                state.hinge_local = a.quat.conjugate() * state.hinge_world;
            }
        }
    }
}

/// Pro Schritt festgelegter Bias und akkumulierter Pseudo-Impuls einer
/// Gelenkzeile. Der Bias wird vor den Iterationen aus der Ausgangslage
/// berechnet; er wandert während der Iterationen nicht mit der Korrektur.
struct PositionState {
    point_bias: [f32; 3],
    point_impulse: [f32; 3],
    hinge_u: Vec3,
    hinge_v: Vec3,
    hinge_target: [f32; 2],
    hinge_impulse: [f32; 2],
}

impl PositionState {
    fn new(joint: &Joint, bodies: &[Body], cfg: &SolverCfg, dt: f32) -> Self {
        let mut state = Self {
            point_bias: [0.0; 3],
            point_impulse: [0.0; 3],
            hinge_u: Vec3::ZERO,
            hinge_v: Vec3::ZERO,
            hinge_target: [0.0; 2],
            hinge_impulse: [0.0; 2],
        };
        if matches!(joint.kind, JointKind::BallSocket | JointKind::Hinge { .. }) {
            let a = predicted_body(&bodies[joint.a], dt);
            let b = predicted_body(&bodies[joint.b], dt);
            let pa = world_anchor(&a, joint.anchor_a);
            let pb = world_anchor(&b, joint.anchor_b);
            for (i, n) in axes().into_iter().enumerate() {
                let error = (pa - pb).dot(n);
                let correction = if error.abs() > cfg.slop {
                    error - error.signum() * cfg.slop
                } else {
                    0.0
                };
                state.point_bias[i] = cfg.baumgarte / dt * correction;
            }
        }
        if let JointKind::Hinge { axis_a, axis_b } = joint.kind {
            let a = predicted_body(&bodies[joint.a], dt);
            let b = predicted_body(&bodies[joint.b], dt);
            let world_a = normalized_world_axis(&a, axis_a);
            let world_b = normalized_world_axis(&b, axis_b);
            let (u, v) = perpendicular_basis(world_a);
            // `world_b × world_a` zeigt in die Richtung, mit der B die
            // Achse A wieder einnimmt. Die Länge sin(θ) macht den Bias
            // ohne atan/acos; bei exakter Deckung ist er null.
            let error = world_b.cross(world_a) * (cfg.baumgarte / dt);
            state.hinge_u = u;
            state.hinge_v = v;
            state.hinge_target = [error.dot(u), error.dot(v)];
            if world_a.dot(world_b) < 0.0 && world_b.cross(world_a).length_squared() <= 1e-12 {
                // Exakt antiparallele Achsen haben kein Kreuzprodukt. Eine
                // feste Senkrechte wählt eine deterministische Richtung.
                let target = u * (cfg.baumgarte / dt);
                state.hinge_target = [target.dot(u), target.dot(v)];
            }
        }
        state
    }
}

fn point_position_row(
    a: &mut Body,
    b: &mut Body,
    joint: &Joint,
    n: Vec3,
    bias: f32,
    accumulated: &mut f32,
) {
    let pa = world_anchor(a, joint.anchor_a);
    let pb = world_anchor(b, joint.anchor_b);
    let ra = pa - a.pos;
    let rb = pb - b.pos;
    let dv = (b.plin + b.pang.cross(rb)) - (a.plin + a.pang.cross(ra));
    let kn = effective_point_mass(a, b, ra, rb, n);
    if kn <= 1e-12 {
        return;
    }
    let old = *accumulated;
    let next = old + (bias - dv.dot(n)) / kn;
    *accumulated = next;
    position_impulse(a, b, ra, rb, n * (next - old));
}

fn angular_position_row(a: &mut Body, b: &mut Body, n: Vec3, target: f32, accumulated: &mut f32) {
    let kn = effective_angular_mass(a, b, n);
    if kn <= 1e-12 {
        return;
    }
    let relative = b.pang - a.pang;
    let old = *accumulated;
    let next = old + (target - relative.dot(n)) / kn;
    *accumulated = next;
    angular_position_impulse(a, b, n * (next - old));
}

/// Positionskorrektur auf den Pseudogeschwindigkeiten, in fester Reihenfolge.
pub(crate) fn solve_position(joints: &[Joint], bodies: &mut [Body], cfg: &SolverCfg, dt: f32) {
    let mut states: Vec<PositionState> = joints
        .iter()
        .map(|joint| PositionState::new(joint, bodies, cfg, dt))
        .collect();
    for _ in 0..cfg.position_iterations {
        for (joint, state) in joints.iter().zip(states.iter_mut()) {
            if !matches!(joint.kind, JointKind::BallSocket | JointKind::Hinge { .. })
                || !active(joint, bodies)
            {
                continue;
            }
            let (a, b) = pair(bodies, joint);
            for (i, n) in axes().into_iter().enumerate() {
                point_position_row(
                    a,
                    b,
                    joint,
                    n,
                    state.point_bias[i],
                    &mut state.point_impulse[i],
                );
            }
            if let JointKind::Hinge { .. } = joint.kind {
                angular_position_row(
                    a,
                    b,
                    state.hinge_u,
                    state.hinge_target[0],
                    &mut state.hinge_impulse[0],
                );
                angular_position_row(
                    a,
                    b,
                    state.hinge_v,
                    state.hinge_target[1],
                    &mut state.hinge_impulse[1],
                );
            }
        }
    }
}

/// Federkräfte vor den Kontakten aufbringen. Positive Kraft zieht A zu B
/// und B zu A; die Vorzeichen sind deshalb gegenüber dem Kontaktimpuls
/// vertauscht.
pub(crate) fn apply_springs(joints: &[Joint], bodies: &mut [Body], dt: f32) {
    for joint in joints {
        let JointKind::Spring {
            rest_length,
            stiffness,
            damping,
        } = joint.kind
        else {
            continue;
        };
        if !active(joint, bodies) {
            continue;
        }
        let (a, b) = pair(bodies, joint);
        let pa = world_anchor(a, joint.anchor_a);
        let pb = world_anchor(b, joint.anchor_b);
        let delta = pb - pa;
        let len2 = delta.length_squared();
        // Bei exakter Deckung ist die Richtung physikalisch mehrdeutig.
        // Vec3::X ist eine feste, deterministische Ausweichrichtung.
        let len = len2.sqrt();
        let n = if len2 > 1e-12 { delta / len } else { Vec3::X };
        let ra = pa - a.pos;
        let rb = pb - b.pos;
        let va = a.lin + a.ang.cross(ra);
        let vb = b.lin + b.ang.cross(rb);
        let relative_speed = (vb - va).dot(n);
        let force = stiffness * (len - rest_length) + damping * relative_speed;
        let impulse = n * (force * dt);
        a.lin += impulse * a.inv_mass;
        b.lin -= impulse * b.inv_mass;
        a.ang += a.w_inertia(ra.cross(impulse));
        b.ang -= b.w_inertia(rb.cross(impulse));
    }
}
