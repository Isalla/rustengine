//! Sequential-Impuls-Löser: zwei Pässe —
//!
//! 1. `solve`: Geschwindigkeitsiterationen mit akkumulierten
//!    Normal- und Tangentialimpulsen. Der Normalkontakt verlangt
//!    nur Trennung (Ziel 0), Sprungkraft kommt als Zielgeschwindigkeit
//!    hinzu, wenn die Annäherung über der Schwelle lag. Ein
//!    Penetrations-Aufpreis wäre hier Energieinjektion — das
//!    erledigt der Positionspass.
//! 2. `solve_position`: derselbe Kontaktmathematik-Satz auf
//!    Pseudogeschwindigkeiten (`plin`/`pang` der Körper), die nur
//!    in die Lageintegration gehen und danach verworfen werden.
//!    Die Penetrationstreue (Baumgarte mit Slop) kann so das
//!    echte Tempo nie aufschaukeln.
//!
//! Reibung klemmt den Tangentialimpuls hart in den Kegel
//! `|jt| <= mu · jn` gegen den akkumulierten Normimpuls.
//!
//! Determinismus: feste Kontaktreihenfolge, feste Iterationszahl,
//! nur IEEE-Grundrechenarten plus `sqrt` — jede Iteration ist eine
//! exakt überlieferte Befehlsfolge.

use crate::contact::Contact;
use crate::rigid::Body;
use glam::Vec3;

/// Löser-Parameter (die Welt reicht sie durch).
#[derive(Clone, Copy, Debug)]
pub struct SolverCfg {
    /// Iterationen über den gesamten Kontaktsatz pro Schritt.
    pub iterations: u32,
    /// Iterationen des Positionspasses (Pseudogeschwindigkeit).
    pub position_iterations: u32,
    /// Stehentiefe, die nicht mehr korrigiert wird (Anti-Flattern).
    pub slop: f32,
    /// Anteil der Slop-Überschreitung, die der Positionspass pro
    /// Schritt zurückgewinnt (0.05..0.3 bewährt).
    pub baumgarte: f32,
    /// Annäherung unterhalb derer der Sprungkoeffizient schweigt —
    /// darunter gilt Kontakt als Setzen, nicht als Prall. Die Schwelle
    /// muss deutlich über dem Schwerkraft-Zuwachs eines einzelnen
    /// Schritts liegen (g·dt ≈ 0,16 m/s): sonst federt der Ball vom
    /// eben erlaubten Mikrosprung genau über die Schwelle zurück und
    /// gerät in einen Grenzzyklus aus Sprüngen, die nie verklingen.
    pub restitution_threshold: f32,
}

impl Default for SolverCfg {
    fn default() -> Self {
        Self {
            iterations: 10,
            position_iterations: 4,
            slop: 0.005,
            baumgarte: 0.2,
            restitution_threshold: 1.5,
        }
    }
}

/// Effekte eines Kontaktpunkts auf die beiden Körper: Hebelarme,
/// kombinierte Effektivmassen für Normal- und Tangentialrichtung.
struct Axial {
    ra: glam::Vec3,
    rb: glam::Vec3,
    kn: f32,
    im: f32,
}

fn axial(c: &Contact, a: &Body, b: &Body) -> Axial {
    let ra = c.point - a.pos;
    let rb = c.point - b.pos;
    let n = c.normal;
    let im = a.inv_mass + b.inv_mass;
    let raxn = ra.cross(n);
    let rbxn = rb.cross(n);
    let kn = im + raxn.dot(a.w_inertia(raxn)) + rbxn.dot(b.w_inertia(rbxn));
    Axial { ra, rb, kn, im }
}

/// Geschwindigkeitspass: Normalimpuls (mit Sprungkraft in der
/// ersten Runde) und Reibungskegel auf den echten Tempo.
pub(crate) fn solve(contacts: &mut [Contact], bodies: &mut [Body], cfg: &SolverCfg) {
    // Warmlauf: Die aus dem Vorhalt übernommenen Akkumulatoren sind
    // keine fertige Antwort, sondern ein Startpunkt — ihr Impuls wird
    // zuerst tatsächlich aufs Tempo gegeben. Danach feilen die
    // Iterationen nur noch nach, statt jede Frame die Ruhestützung
    // cold von null zu erraten. Das ist der Unterschied zwischen
    // einem stapelnden Löser und einem, der vor sich hin kriecht.
    for c in contacts.iter_mut() {
        let (lo, hi) = bodies.split_at_mut(c.b);
        let (a, b) = (&mut lo[c.a], &mut hi[0]);
        if a.sleeping || b.sleeping {
            continue;
        }
        // Normale des Vorhalts liegt in c.jn, Reibung in c.jt entlang
        // c.tang (beides vom Vorhalt mitgebracht; sonst null).
        let p = c.normal * c.jn + c.tang * c.jt;
        if p != Vec3::ZERO {
            let ra = c.point - a.pos;
            let rb = c.point - b.pos;
            a.lin -= p * a.inv_mass;
            b.lin += p * b.inv_mass;
            a.ang -= a.w_inertia(ra.cross(p));
            b.ang += b.w_inertia(rb.cross(p));
        }
    }

    // Sprunzziele einmal pro Schritt festlegen — über alle
    // Iterationen gleich. Ein Ziel, das nur in der ersten Iteration
    // gilt, würde der Abbau überschüssiger Impulse in den Folge-
    // runden sogleich wieder tilgen: der Prall verfällt.
    for c in contacts.iter_mut() {
        c.vziel = if c.vn0 < -cfg.restitution_threshold {
            -c.e * c.vn0
        } else {
            0.0
        };
    }

    for _ in 0..cfg.iterations {
        for c in contacts.iter_mut() {
            // a < b ist Konstruktion der Weltpaare — Scheiben erlaubt
            // beide Körper gleichzeitig mutierbar zu machen.
            let (lo, hi) = bodies.split_at_mut(c.b);
            let (a, b) = (&mut lo[c.a], &mut hi[0]);
            if a.sleeping || b.sleeping {
                continue;
            }
            let n = c.normal;
            let ax = axial(c, a, b);

            // ── Normalimpuls: Ziel ist reine Trennung ──
            // Der Löser darf den Akkumulator auch verkleinern (nur
            // nach unten auf null geklemmt): Hat der Warmlauf einen
            // zu großen Stützimpuls gegeben, muss der Überschuss
            // abgebaut werden können — sonst springt der ruhende
            // Körper jeden Frame ein Stück auf und findet nie zur
            // Ruhe. Box2D hält genau diese Konvention.
            let dv = (b.lin + b.ang.cross(ax.rb)) - (a.lin + a.ang.cross(ax.ra));
            let vn = dv.dot(n);
            let target = c.vziel;
            if ax.kn > 0.0 {
                let dj = (target - vn) / ax.kn;
                let old = c.jn;
                c.jn = (old + dj).max(0.0);
                let dj = c.jn - old;
                let p = n * dj;
                a.lin -= p * a.inv_mass;
                b.lin += p * b.inv_mass;
                a.ang -= a.w_inertia(ax.ra.cross(p));
                b.ang += b.w_inertia(ax.rb.cross(p));
            }

            // ── Reibung (Kegel gegen den akkumulierten Normimpuls) ──
            if c.mu > 0.0 && c.jn > 0.0 {
                let dv = (b.lin + b.ang.cross(ax.rb)) - (a.lin + a.ang.cross(ax.ra));
                let vn = dv.dot(n);
                let vt3 = dv - n * vn;
                let vt = vt3.length();
                if vt > 1e-6 {
                    let t = vt3 / vt;
                    c.tang = t; // für den Warmlauf im nächsten Schritt
                    let raxt = ax.ra.cross(t);
                    let rbxt = ax.rb.cross(t);
                    let kt = ax.im + raxt.dot(a.w_inertia(raxt)) + rbxt.dot(b.w_inertia(rbxt));
                    if kt > 0.0 {
                        let dj = -vt / kt;
                        let max_f = c.mu * c.jn;
                        let old = c.jt;
                        c.jt = (old + dj).clamp(-max_f, max_f);
                        let dj = c.jt - old;
                        let p = t * dj;
                        a.lin -= p * a.inv_mass;
                        b.lin += p * b.inv_mass;
                        a.ang -= a.w_inertia(ax.ra.cross(p));
                        b.ang += b.w_inertia(ax.rb.cross(p));
                    }
                }
            }
        }
    }
}

/// Positionspass: drückt die Slop-Überschreitung mit
/// Pseudogeschwindigkeiten auseinander — nie als echtes Tempo.
pub(crate) fn solve_position(
    contacts: &mut [Contact],
    bodies: &mut [Body],
    cfg: &SolverCfg,
    dt: f32,
) {
    for _ in 0..cfg.position_iterations {
        for c in contacts.iter_mut() {
            let (lo, hi) = bodies.split_at_mut(c.b);
            let (a, b) = (&mut lo[c.a], &mut hi[0]);
            if a.sleeping || b.sleeping {
                continue;
            }
            let bias = cfg.baumgarte / dt * (c.depth - cfg.slop).max(0.0);
            if bias <= 0.0 {
                continue;
            }
            let n = c.normal;
            let ax = axial(c, a, b);
            let dv = (b.plin + b.pang.cross(ax.rb)) - (a.plin + a.pang.cross(ax.ra));
            let vn = dv.dot(n);
            if vn < bias && ax.kn > 0.0 {
                let dj = (bias - vn) / ax.kn;
                let old = c.pjn;
                c.pjn = (old + dj).max(0.0);
                let dj = c.pjn - old;
                let p = n * dj;
                a.plin -= p * a.inv_mass;
                b.plin += p * b.inv_mass;
                a.pang -= a.w_inertia(ax.ra.cross(p));
                b.pang += b.w_inertia(ax.rb.cross(p));
            }
        }
    }
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contact::generate;
    use glam::{Quat, Vec3};

    /// Zwei fliegende Kugeln, die sich in die Haare kriegen: der
    /// Löser darf die Summe der Antriebe nicht verändern.
    #[test]
    fn loeser_erhaelt_den_gesamtimpuls() {
        let mut bodies = vec![
            Body::sphere(Vec3::new(-0.3, 0.0, 0.0), 0.5, 1.0),
            Body::sphere(Vec3::new(0.3, 0.0, 0.0), 0.5, 1.0),
        ];
        bodies[0].lin = Vec3::X;
        bodies[1].lin = -Vec3::X;
        for b in bodies.iter_mut() {
            b.sync_inertia();
            b.sync_aabb();
        }
        let mut contacts = generate(&bodies[0], 0, &bodies[1], 1);
        assert!(!contacts.is_empty());
        let p0: Vec3 = bodies.iter().map(|b| b.lin / b.inv_mass).sum();
        solve(&mut contacts, &mut bodies, &SolverCfg::default());
        let p1: Vec3 = bodies.iter().map(|b| b.lin / b.inv_mass).sum();
        assert!((p1 - p0).length() < 1e-4, "Impuls spent: {p0} → {p1}");
        // Aus der Überlappung muss Trennung werden (Normal ≥ 0 Impuls).
        assert!(contacts[0].jn > 0.0);
    }

    #[test]
    fn normimpuls_bleibt_nicht_negativ() {
        // Der Akkumulator darf nie unter null rutschen — sonst
        // würden sich Kontakte gegenseitig ansaugen.
        let mut bodies = vec![
            Body::sphere(Vec3::new(-1.0, 0.0, 0.0), 0.5, 1.0),
            Body::sphere(Vec3::new(1.0, 0.0, 0.0), 0.5, 1.0),
        ];
        bodies[0].lin = Vec3::X;
        bodies[1].lin = -Vec3::X;
        for b in bodies.iter_mut() {
            b.sync_inertia();
            b.sync_aabb();
        }
        let mut contacts = generate(&bodies[0], 0, &bodies[1], 1);
        solve(&mut contacts, &mut bodies, &SolverCfg::default());
        assert!(contacts.iter().all(|c| c.jn >= 0.0 && c.pjn >= 0.0));
    }

    /// Der Positionspass darf echtes Tempo nicht anfassen — er ist
    /// die Ausrede gegen Energieinjektion.
    #[test]
    fn positionspass_laesst_das_tempo_unchanged() {
        let mut bodies = vec![
            Body::sphere(Vec3::new(0.0, 0.0, 0.0), 1.0, 1.0),
            Body::plane(Vec3::Y, -0.4),
        ];
        bodies[0].lin = Vec3::new(2.0, 0.0, 0.0);
        for b in bodies.iter_mut() {
            b.sync_inertia();
            b.sync_aabb();
        }
        let mut contacts = generate(&bodies[0], 0, &bodies[1], 1);
        assert!(!contacts.is_empty());
        solve_position(
            &mut contacts,
            &mut bodies,
            &SolverCfg::default(),
            1.0 / 60.0,
        );
        assert_eq!(bodies[0].lin, Vec3::new(2.0, 0.0, 0.0), "Tempo angefasst");
        assert!(bodies[0].plin.dot(Vec3::Y) > 0.01, "Korrektur bleibt null");
    }

    /// Reibung muss einen gleitenden Körper auf einer Ebene in endlicher
    /// Zeit stilllegen — und zwar ohne dass die Normalkomponente etwas
    /// an der Durchdringung dreht.
    #[test]
    fn reibung_bremst_den_gleiter() {
        let mut bodies = vec![
            Body::cuboid(
                Vec3::new(0.0, 0.4985, 0.0),
                Quat::IDENTITY,
                Vec3::splat(0.5),
                1.0,
            ),
            Body::plane(Vec3::Y, 0.0),
        ];
        bodies[0].lin = Vec3::new(3.0, -0.1, 0.0);
        bodies[0].friction = 0.9;
        for b in bodies.iter_mut() {
            b.sync_inertia();
            b.sync_aabb();
        }
        // Mehrere Schritte wie die Welt: Kontakt halten, Reibung summieren.
        for _ in 0..120 {
            bodies[0].lin += Vec3::new(0.0, -10.0 / 60.0, 0.0);
            let mut contacts = generate(&bodies[0], 0, &bodies[1], 1);
            solve(&mut contacts, &mut bodies, &SolverCfg::default());
            for b in bodies.iter_mut() {
                b.sync_aabb();
            }
            // Lage nur virtuell nachziehen, damit der Kontakt trägt.
            let d = bodies[0].lin * (1.0 / 60.0);
            bodies[0].pos += d;
        }
        assert!(
            bodies[0].lin.x < 0.5,
            "Gleiter kommt nicht zur Ruhe: {}",
            bodies[0].lin.x
        );
        // Die Normale hat die Masse nicht durch die Ebene gedrückt.
        assert!(
            bodies[0].pos.y > -0.05,
            "Kiste versinkt: {}",
            bodies[0].pos.y
        );
    }
}
