// Throwaway: the same kind of scene as the kernel spike on a general-purpose physics engine.
// 7x5 maze walls, 2 tanks, 10 bouncing bullets with CCD, 60 Hz, one thread.
// Worlds are never reset here, which favours Rapier over the spike's numbers.
use rapier2d::prelude::*;
use std::time::Instant;

const CELL: f32 = 1.0;

fn main() {
    let mut bodies = RigidBodySet::new();
    let mut colliders = ColliderSet::new();

    let mut seed = 0x2545F491u32;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };

    let mut wall = |x: f32, y: f32, hx: f32, hy: f32, colliders: &mut ColliderSet| {
        let collider = ColliderBuilder::cuboid(hx, hy).translation(Vector::new(x, y)).restitution(1.0).friction(0.0).build();
        colliders.insert(collider);
    };
    let t = 0.026;
    for r in 0..=5 {
        for c in 0..7 {
            if r == 0 || r == 5 || next() % 4 == 0 {
                wall(c as f32 * CELL + 0.5, r as f32 * CELL, 0.5 + t, t, &mut colliders);
            }
        }
    }
    for r in 0..5 {
        for c in 0..=7 {
            if c == 0 || c == 7 || next() % 4 == 0 {
                wall(c as f32 * CELL, r as f32 * CELL + 0.5, t, 0.5 + t, &mut colliders);
            }
        }
    }

    let mut tanks = vec![];
    for i in 0..2 {
        let body = RigidBodyBuilder::dynamic().translation(Vector::new(1.5 + 4.0 * i as f32, 2.5)).build();
        let handle = bodies.insert(body);
        colliders.insert_with_parent(ColliderBuilder::cuboid(0.177, 0.167).friction(0.1).build(), handle, &mut bodies);
        tanks.push(handle);
    }
    for i in 0..10 {
        let angle = i as f32 * 0.7;
        let body = RigidBodyBuilder::dynamic()
            .translation(Vector::new(1.0 + (i % 5) as f32, 1.0 + (i / 5) as f32))
            .linvel(Vector::new(angle.cos() * 1.875, angle.sin() * 1.875))
            .ccd_enabled(true)
            .build();
        let handle = bodies.insert(body);
        colliders.insert_with_parent(ColliderBuilder::ball(0.031).restitution(1.0).friction(0.0).build(), handle, &mut bodies);
    }

    let gravity = Vector::new(0.0, 0.0);
    let params = IntegrationParameters { dt: 1.0 / 60.0, ..Default::default() };
    let mut pipeline = PhysicsPipeline::new();
    let mut islands = IslandManager::new();
    let mut broad_phase = DefaultBroadPhase::new();
    let mut narrow_phase = NarrowPhase::new();
    let mut impulse_joints = ImpulseJointSet::new();
    let mut multibody_joints = MultibodyJointSet::new();
    let mut soft_bodies = SoftBodySet::new();
    let mut ccd_solver = CCDSolver::new();

    let ticks = 200_000u32;
    let start = Instant::now();
    for tick in 0..ticks {
        if tick % 2 == 0 {
            for &handle in &tanks {
                let r = next();
                let body = &mut bodies[handle];
                let heading = body.rotation().angle();
                let speed = 1.595 * ((r % 3) as f32 - 1.0);
                body.set_linvel(Vector::new(heading.cos() * speed, heading.sin() * speed), true);
                body.set_angvel(5.0 * ((r >> 8) % 3) as f32 - 5.0, true);
            }
        }
        pipeline.step(
            gravity,
            &params,
            &mut islands,
            &mut broad_phase,
            &mut narrow_phase,
            &mut bodies,
            &mut colliders,
            &mut impulse_joints,
            &mut multibody_joints,
            &mut soft_bodies,
            &mut ccd_solver,
            &(),
            &(),
        );
    }
    let seconds = start.elapsed().as_secs_f64();
    println!("rapier2d enhanced-determinism: {:.0} ticks/s, {:.2} us/tick", ticks as f64 / seconds, seconds * 1e6 / ticks as f64);
}
