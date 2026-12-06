//! Benchmarks for ticking many behaviour trees through a Bevy `App`.
//!
//! Each benchmark builds an app with `MinimalPlugins` and `BehavePlugin` ticking in `Update`,
//! spawns N trees (each the child of its own NPC entity), warms up into steady state, and then
//! measures a single `app.update()`.
//!
//! Run locally with `cargo bench --bench tick`.
use bevy::prelude::*;
use bevy_tsuri::prelude::*;
use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use std::hint::black_box;

const TREE_COUNTS: [usize; 3] = [100, 1_000, 10_000];
const WARMUP_UPDATES: usize = 5;

/// A condition that reports its result immediately from an observer.
#[derive(Clone)]
struct Check(bool);

fn on_check(t: On<BehaveTrigger<Check>>, mut commands: Commands) {
    if t.inner().0 {
        commands.trigger(t.ctx().success());
    } else {
        commands.trigger(t.ctx().failure());
    }
}

/// A task component for spawned task entities.
#[derive(Component, Clone)]
struct Work;

fn app_with_trees(synchronous: bool, count: usize, make_tree: impl Fn() -> Tree<Behave>) -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    let plugin = BehavePlugin::new(Update);
    app.add_plugins(if synchronous {
        plugin.with_synchronous()
    } else {
        plugin
    });
    app.add_observer(on_check);
    for _ in 0..count {
        let npc = app.world_mut().spawn_empty().id();
        app.world_mut()
            .spawn((BehaveTree::new(make_tree()), ChildOf(npc)));
    }
    for _ in 0..WARMUP_UPDATES {
        app.update();
    }
    app
}

/// Trees that never finish: a selection of conditions evaluated every frame.
fn trigger_tree() -> Tree<Behave> {
    behave! {
        Behave::Forever => {
            Behave::Fallback => {
                Behave::Sequence => {
                    Behave::trigger(Check(true)),
                    Behave::trigger(Check(false)),
                },
                Behave::Invert => {
                    Behave::trigger(Check(false)),
                },
            }
        }
    }
}

/// Trees parked on a long Wait: the cost of ticking running timers.
fn wait_tree() -> Tree<Behave> {
    behave! {
        Behave::Sequence => {
            Behave::AlwaysSucceed,
            Behave::Invert => { Behave::AlwaysFail },
            Behave::Wait(1.0e9),
        }
    }
}

/// Trees that repeatedly spawn a task entity which completes on the next tick.
fn spawn_tree() -> Tree<Behave> {
    behave! {
        Behave::Forever => {
            Behave::spawn_named("work", (Work, BehaveTimeout::from_secs(0.0, true))),
        }
    }
}

fn bench_scenario(c: &mut Criterion, name: &str, make_tree: fn() -> Tree<Behave>) {
    let mut group = c.benchmark_group(name);
    for synchronous in [false, true] {
        let mode = if synchronous { "sync" } else { "async" };
        for count in TREE_COUNTS {
            group.throughput(Throughput::Elements(count as u64));
            let mut app = app_with_trees(synchronous, count, make_tree);
            group.bench_function(BenchmarkId::new(mode, count), |b| {
                b.iter(|| {
                    app.update();
                    black_box(&mut app);
                });
            });
        }
    }
    group.finish();
}

fn tick_triggers(c: &mut Criterion) {
    bench_scenario(c, "tick_triggers", trigger_tree);
}

fn tick_waits(c: &mut Criterion) {
    bench_scenario(c, "tick_waits", wait_tree);
}

fn tick_spawns(c: &mut Criterion) {
    bench_scenario(c, "tick_spawns", spawn_tree);
}

fn build_tree(c: &mut Criterion) {
    let mut group = c.benchmark_group("build_tree");
    for width in [10usize, 100, 1_000] {
        group.throughput(Throughput::Elements(width as u64));
        group.bench_with_input(BenchmarkId::from_parameter(width), &width, |b, &width| {
            b.iter(|| {
                let children = (0..width).map(|i| Behave::trigger(Check(i % 2 == 0)));
                let tree = behave! {
                    Behave::Forever => {
                        Behave::Fallback => { @[ children ] }
                    }
                };
                black_box(BehaveTree::new(tree))
            });
        });
    }
    group.finish();
}

criterion_group!(benches, tick_triggers, tick_waits, tick_spawns, build_tree);
criterion_main!(benches);
