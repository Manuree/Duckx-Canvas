//! Release benchmark for the Phase 2 exit.
//!
//! Ten thousand rectangles sit on a 100×100 grid. One pan frame is
//! `pan_by_screen` plus `query_viewport` of the visible world bounds. One
//! hit-test is a single point query. Each call must stay under 1 ms so a
//! 120 FPS frame (~8.3 ms) still has time left for UI and rendering.
//!
//! `cargo bench -p duckx-core --bench spatial_10k` fails when a call exceeds
//! that budget.

use std::hint::black_box;
use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use duckx_core::{Document, Transform2D, Vec2, VectorPath, Viewport};

const GRID: i32 = 100;
const STRIDE: f32 = 20.0;
const CELL: f32 = 10.0;
const BUDGET: Duration = Duration::from_millis(1);
const PAN_STEPS: i32 = 40;

fn board() -> Document {
    let mut doc = Document::new();
    for y in 0..GRID {
        for x in 0..GRID {
            doc.add_path(
                "cell",
                VectorPath::rectangle(CELL, CELL, 0.0),
                Transform2D {
                    translation: Vec2::new(x as f32 * STRIDE, y as f32 * STRIDE),
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();
        }
    }
    doc
}

/// Editing zoom: a 1920×1080 view at 2× sits on the middle of the board and
/// sees a window of objects, not the entire grid.
fn editing_view() -> Viewport {
    let mut view = Viewport::new(Vec2::new(1920.0, 1080.0));
    view.zoom_at(view.center(), 2.0);
    let center = Vec2::new(GRID as f32 * STRIDE * 0.5, GRID as f32 * STRIDE * 0.5);
    let delta = Vec2::new(center.x - view.pan().x, center.y - view.pan().y);
    view.pan_by_screen(Vec2::new(-delta.x * view.zoom(), -delta.y * view.zoom()));
    view
}

fn pan_frame(origin: Viewport, step: i32) -> Viewport {
    let t = (step.rem_euclid(PAN_STEPS) - PAN_STEPS / 2) as f32;
    let mut frame = origin;
    frame.pan_by_screen(Vec2::new(t * 10.0, t * 6.0));
    frame
}

fn hit_point(step: i32) -> Vec2 {
    let i = step.rem_euclid(200);
    let column = (i % 20) as f32;
    let row = (i / 20) as f32;
    let origin = Vec2::new(column * STRIDE * 4.0, row * STRIDE * 4.0);
    if i % 2 == 0 {
        Vec2::new(origin.x + CELL * 0.5, origin.y + CELL * 0.5)
    } else {
        Vec2::new(origin.x + CELL + 5.0, origin.y + CELL * 0.5)
    }
}

fn enforce_budget(label: &str, mut op: impl FnMut()) {
    for _ in 0..32 {
        op();
    }
    let samples = 200u32;
    let started = Instant::now();
    for _ in 0..samples {
        op();
    }
    let per_call = started.elapsed() / samples;
    assert!(
        per_call <= BUDGET,
        "{label}: {per_call:?} per call, budget is {BUDGET:?}"
    );
    println!("{label}: {per_call:?} per call (budget {BUDGET:?})");
}

fn spatial_10k(c: &mut Criterion) {
    let doc = board();
    assert_eq!(doc.object_count(), (GRID * GRID) as usize);
    let origin = editing_view();
    let visible = doc.query_viewport(origin.world_bounds());
    assert!(
        visible.len() > 100 && visible.len() < doc.object_count(),
        "pan sample saw {} of {} objects",
        visible.len(),
        doc.object_count()
    );
    assert!(doc.hit_test(hit_point(0)).is_some());
    assert!(doc.hit_test(hit_point(1)).is_none());

    let mut step = 0i32;
    enforce_budget("10k pan", || {
        let frame = pan_frame(origin, step);
        step += 1;
        black_box(doc.query_viewport(frame.world_bounds()));
    });
    step = 0;
    enforce_budget("10k hit-test", || {
        let point = hit_point(step);
        step += 1;
        black_box(doc.hit_test(point));
    });

    let mut group = c.benchmark_group("spatial_10k");
    group.bench_function("pan", |b| {
        let mut step = 0i32;
        b.iter(|| {
            let frame = pan_frame(origin, step);
            step += 1;
            black_box(doc.query_viewport(frame.world_bounds()))
        });
    });
    group.bench_function("hit_test", |b| {
        let mut step = 0i32;
        b.iter(|| {
            let point = hit_point(step);
            step += 1;
            black_box(doc.hit_test(point))
        });
    });
    group.finish();
}

criterion_group!(benches, spatial_10k);
criterion_main!(benches);
