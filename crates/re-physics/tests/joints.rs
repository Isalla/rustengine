use glam::Vec3;
use re_physics::{Body, Joint, JointKind, SolverCfg, World, WorldCfg};

fn quiet_world() -> World {
    World::new(WorldCfg {
        gravity: Vec3::ZERO,
        solver: SolverCfg {
            iterations: 24,
            position_iterations: 8,
            // Harte Gelenke brauchen einen kleineren Toleranzband als
            // Kontaktpenetrationen; sonst bleibt eine diskrete
            // Rotationsdrift über viele Schritte stehen.
            slop: 0.0005,
            baumgarte: 1.0,
            ..Default::default()
        },
        ..Default::default()
    })
}

fn world_anchor(body: &Body, local: Vec3) -> Vec3 {
    body.pos + body.quat * local
}

fn anchor_error(world: &World, joint: &Joint) -> f32 {
    let a = world.body(joint.a);
    let b = world.body(joint.b);
    (world_anchor(a, joint.anchor_a) - world_anchor(b, joint.anchor_b)).length()
}

#[test]
fn kugelgelenk_haelt_seinen_anker() {
    let mut world = quiet_world();
    let fixed = world.add(Body::sphere(Vec3::ZERO, 0.1, 0.0));
    let moving = world.add(Body::sphere(Vec3::new(1.0, 0.0, 0.0), 0.1, 1.0));
    world.body_mut(moving).lin = Vec3::new(0.0, 2.0, 0.5);
    let joint = Joint::ball_socket(fixed, moving, Vec3::ZERO, Vec3::new(-1.0, 0.0, 0.0));
    world.add_joint(joint);

    for _ in 0..180 {
        world.step();
    }

    let error = anchor_error(&world, &joint);
    assert!(error < 0.01, "Kugelgelenk-Anker driftet: {error}");
    assert!(world.body(moving).pos.is_finite());
}

#[test]
fn scharnier_sperrt_die_quere_drehung_nur() {
    let mut world = quiet_world();
    let fixed = world.add(Body::sphere(Vec3::ZERO, 0.1, 0.0));
    let moving = world.add(Body::cuboid(
        Vec3::new(1.0, 0.0, 0.0),
        glam::Quat::IDENTITY,
        Vec3::splat(0.1),
        1.0,
    ));
    world.body_mut(moving).ang = Vec3::new(3.0, 1.0, 0.0);
    world.body_mut(moving).lin = Vec3::new(0.0, 0.0, -1.0);
    let joint = Joint::hinge(
        fixed,
        moving,
        Vec3::ZERO,
        Vec3::new(-1.0, 0.0, 0.0),
        Vec3::Y,
    );
    world.add_joint(joint);

    for _ in 0..90 {
        world.step();
    }

    let relative = world.body(moving).ang - world.body(fixed).ang;
    assert!(
        relative.x.abs() < 0.05,
        "Scharniere lässt Querdrehung um X zu: {}",
        relative.x
    );
    assert!(
        relative.z.abs() < 0.05,
        "Scharniere lässt Querdrehung um Z zu: {}",
        relative.z
    );
    assert!(
        relative.y.abs() > 0.1,
        "Scharniere blockiert seine erlaubte Achse Y: {}",
        relative.y
    );
    assert!(anchor_error(&world, &joint) < 0.02);
}

#[test]
fn feder_zieht_zum_ruheabstand() {
    let mut world = quiet_world();
    let fixed = world.add(Body::sphere(Vec3::ZERO, 0.1, 0.0));
    let moving = world.add(Body::sphere(Vec3::new(2.0, 0.0, 0.0), 0.1, 1.0));
    let joint = Joint::spring(fixed, moving, Vec3::ZERO, Vec3::ZERO, 1.0, 12.0, 3.0);
    world.add_joint(joint);

    for _ in 0..180 {
        world.step();
    }

    let distance = (world.body(moving).pos - world.body(fixed).pos).length();
    assert!(
        distance < 1.2 && distance > 0.8,
        "Feder bewegt sich nicht kontrolliert zum Ruheabstand: {distance}"
    );
    assert!(world.body(moving).lin.is_finite());
}

fn chain() -> World {
    let mut world = quiet_world();
    let fixed = world.add(Body::sphere(Vec3::ZERO, 0.05, 0.0));
    let a = world.add(Body::sphere(Vec3::new(1.0, 0.0, 0.0), 0.05, 1.0));
    let b = world.add(Body::sphere(Vec3::new(2.0, 0.0, 0.0), 0.05, 1.0));
    let c = world.add(Body::sphere(Vec3::new(3.2, 0.0, 0.0), 0.05, 1.0));
    world.body_mut(c).lin = Vec3::new(1.0, 0.0, 0.0);

    world.add_joint(Joint::ball_socket(
        fixed,
        a,
        Vec3::ZERO,
        Vec3::new(-1.0, 0.0, 0.0),
    ));
    world.add_joint(Joint::hinge(
        a,
        b,
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::ZERO,
        Vec3::Y,
    ));
    world.add_joint(Joint::spring(
        b,
        c,
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::ZERO,
        0.2,
        8.0,
        2.0,
    ));
    world
}

fn assert_twin_equal(a: &World, b: &World) {
    assert_eq!(a.frame(), b.frame());
    assert_eq!(a.joints(), b.joints());
    assert_eq!(a.bodies().len(), b.bodies().len());
    for (left, right) in a.bodies().iter().zip(b.bodies()) {
        assert_eq!(left.pos, right.pos, "Positionsdrift zwischen Zwillingen");
        assert_eq!(left.lin, right.lin, "Tempo-Drift zwischen Zwillingen");
        assert_eq!(left.ang, right.ang, "Dreh-Drift zwischen Zwillingen");
        assert_eq!(
            left.quat, right.quat,
            "Orientierungsdrift zwischen Zwillingen"
        );
    }
}

#[test]
fn gelenk_kette_ist_im_zwillingslauf_bitgenau() {
    let mut first = chain();
    let mut second = chain();
    let start = first.body(3).pos;

    for _ in 0..240 {
        first.step();
        second.step();
    }

    assert_twin_equal(&first, &second);
    assert_ne!(first.body(3).pos, start, "Die Kette wurde nicht angeregt");
    for body in first.bodies() {
        assert!(body.pos.is_finite() && body.lin.is_finite() && body.ang.is_finite());
        assert!(body.quat.is_finite());
    }
    let ball = first.joints()[0];
    let hinge = first.joints()[1];
    assert!(anchor_error(&first, &ball) < 0.05);
    assert!(anchor_error(&first, &hinge) < 0.05);
    assert!(matches!(hinge.kind, JointKind::Hinge { .. }));
}

#[test]
fn positionspass_korrigiert_reine_translationsdrift() {
    let mut world = quiet_world();
    let fixed = world.add(Body::sphere(Vec3::ZERO, 0.1, 0.0));
    let moving = world.add(Body::sphere(Vec3::new(1.1, 0.0, 0.0), 0.1, 1.0));
    let joint = Joint::ball_socket(fixed, moving, Vec3::ZERO, Vec3::new(-1.0, 0.0, 0.0));
    world.add_joint(joint);
    world.step();
    assert!(anchor_error(&world, &joint) < 0.001);
}

#[test]
fn starre_fuegung_unterdrueckt_partnerkontakt() {
    let mut world = quiet_world();
    let fixed = world.add(Body::sphere(Vec3::ZERO, 0.5, 0.0));
    let moving = world.add(Body::sphere(Vec3::new(0.2, 0.0, 0.0), 0.5, 1.0));
    world.add_joint(Joint::ball_socket(
        fixed,
        moving,
        Vec3::ZERO,
        Vec3::new(-0.2, 0.0, 0.0),
    ));
    world.step();
    assert!(world.last_contacts().is_empty());
}

#[test]
fn statischer_anker_laesst_dynamischen_partner_einschlafen() {
    let mut world = quiet_world();
    let fixed = world.add(Body::sphere(Vec3::ZERO, 0.1, 0.0));
    let moving = world.add(Body::sphere(Vec3::new(1.0, 0.0, 0.0), 0.1, 1.0));
    world.add_joint(Joint::ball_socket(
        fixed,
        moving,
        Vec3::ZERO,
        Vec3::new(-1.0, 0.0, 0.0),
    ));
    world.body_mut(moving).sleeping = true;

    world.step();

    assert!(
        world.body(moving).sleeping,
        "Der statische Anker weckt seinen Partner unaufgefordert auf"
    );
}

#[test]
fn umgekehrt_angehaengtes_gelenk_behaelt_seine_bedeutung() {
    let mut world = quiet_world();
    world.add(Body::sphere(Vec3::ZERO, 0.1, 0.0));
    world.add(Body::sphere(Vec3::new(1.0, 0.0, 0.0), 0.1, 1.0));
    world.add(Body::sphere(Vec3::new(2.0, 0.0, 0.0), 0.1, 1.0));
    let joint =
        Joint::hinge_with_axes(2, 0, Vec3::new(2.0, 0.0, 0.0), Vec3::ZERO, Vec3::Y, Vec3::Z);
    world.add_joint(joint);

    let stored = world.joints()[0];
    assert_eq!((stored.a, stored.b), (0, 2));
    assert_eq!(stored.anchor_a, Vec3::ZERO);
    assert_eq!(stored.anchor_b, Vec3::new(2.0, 0.0, 0.0));
    assert_eq!(
        stored.kind,
        JointKind::Hinge {
            axis_a: Vec3::Z,
            axis_b: Vec3::Y,
        }
    );
}
