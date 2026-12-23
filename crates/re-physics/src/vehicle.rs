//! Fahrzeuge auf der Gelenk-Naht (M22, Kiste 3).
//!
//! Ein Kart ist ein Fahrgestell mit vier kugeligen Rädern, jedes durch
//! ein Scharnier mit Motor ans Fahrgestell gehängt. Der Antrieb nutzt
//! genau dieselbe Löser-Naht wie die Kontakte: der Motor schiebt das
//! Rad-Tempo, die Bodenreibung übersetzt es in Vortrieb. Lenken heißt
//! hier Schiebe-Lenkung (skid steer) — links und rechts fahren
//! verschiedene Tempos, das Fahrgestell dreht sich um die Hochachse.
//!
//! Boote koppeln wie die M14-Wasser-Kästen außerhalb des Physik-Takts:
//! die Schleife liest Wasserstand und Rad-Tempo und schreibt Auftrieb,
//! Dämpfung und Schub als Kräfte auf die Körper; `world.step()` bleibt
//! unverändert bitgenau. Ein Beweis dieser Form liegt in
//! `tests/vehicle.rs`.

use crate::joint::Joint;
use crate::rigid::Body;
use crate::world::World;
use glam::{Quat, Vec3};

/// Ein Schiebe-Lenk-Fahrzeug: die Körper- und Fügungs-Indizes der Seiten.
#[derive(Clone, Debug)]
pub struct Kart {
    /// Körperindex des Fahrgestells.
    pub chassis: usize,
    /// Fügungs-Indizes der Steuerbord-Räder (positive Z-Seite der
    /// Fahrtrichtung).
    pub left_joints: Vec<usize>,
    /// Fügungs-Indizes der Backbord-Räder.
    pub right_joints: Vec<usize>,
    /// Alle Radkörper, in Bau-Reihenfolge.
    pub wheels: Vec<usize>,
    /// Radradius in Metern.
    pub wheel_radius: f32,
}

impl World {
    /// Baut ein vierrädriges Kart, dessen Räder auf der Höhe `at.y`
    /// stehen. `at` ist der Fahrgestell-Mittelpunkt über Grund, `yaw`
    /// die Fahrtrichtung um die Hochachse (lokale +X-Achse), `mass` die
    /// Masse des Fahrgestells. Die Räder laufen frei, bis
    /// [`World::kart_drive`] ein Tempo verlangt.
    pub fn add_kart(&mut self, at: Vec3, yaw: f32, wheel_radius: f32, mass: f32) -> Kart {
        assert!(
            wheel_radius.is_finite() && wheel_radius > 0.05 && wheel_radius < 1.0,
            "Der Radradius muss zwischen 0,05 und 1 Meter liegen"
        );
        assert!(
            mass.is_finite() && mass > 0.0,
            "Das Fahrzeug muss Masse haben"
        );
        let yaw_q = Quat::from_rotation_y(yaw);
        let chassis_half = Vec3::new(0.8, 0.2, 0.55);
        let anhebung = 2.0 * wheel_radius + chassis_half.y;
        let chassis_center = at + Vec3::Y * anhebung;
        let chassis = self.add(Body::cuboid(chassis_center, yaw_q, chassis_half, mass));
        let rad_mass = mass * 0.15;
        let achse_x = 0.55;
        let achse_z = chassis_half.z + wheel_radius * 0.4;

        let mut kart = Kart {
            chassis,
            left_joints: Vec::new(),
            right_joints: Vec::new(),
            wheels: Vec::new(),
            wheel_radius,
        };
        for (sx, sz) in [
            (achse_x, achse_z),
            (achse_x, -achse_z),
            (-achse_x, achse_z),
            (-achse_x, -achse_z),
        ] {
            let versatz = yaw_q * Vec3::new(sx, 0.0, sz);
            let rad_zentrum = Vec3::new(at.x + versatz.x, at.y + wheel_radius, at.z + versatz.z);
            let mut rad = Body::sphere(rad_zentrum, wheel_radius, rad_mass);
            rad.quat = yaw_q;
            rad.friction = 0.9;
            let wheel = self.add(rad);
            // Der Anker sitzt im lokalen Frame des Fahrgestells; das Rad
            // hängt an seinem eigenen Mittelpunkt.
            let anker = yaw_q.conjugate() * (rad_zentrum - chassis_center);
            let fugung = Joint::hinge(chassis, wheel, anker, Vec3::ZERO, Vec3::Z);
            let index = self.add_joint(fugung);
            if sz > 0.0 {
                kart.left_joints.push(index);
            } else {
                kart.right_joints.push(index);
            }
            kart.wheels.push(wheel);
        }
        kart
    }

    /// Verlangt Rad-Tempos in rad/s (positiv = vorwärts) mit einer
    /// Drehmoment-Obergrenze (N·m) für alle nächsten Schritte.
    /// `torque = 0` schaltet die Motoren aus — die Räder laufen wieder
    /// frei. Ein Ziel von 0 bei gesetztem Drehmoment bremst die Achsen.
    pub fn kart_drive(&mut self, kart: &Kart, left: f32, right: f32, torque: f32) {
        // Vorwärts längs +X bei Achse +Z ist eine negative Drehung.
        for &fugung in &kart.left_joints {
            self.set_motor(fugung, -left, torque);
        }
        for &fugung in &kart.right_joints {
            self.set_motor(fugung, -right, torque);
        }
    }
}
