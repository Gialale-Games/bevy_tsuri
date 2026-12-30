# bevy_tsuri

A behaviour tree plugin for [Bevy](https://bevyengine.org) for building NPC AI.

Trees are plain Rust values built with the `behave!` macro. Task nodes spawn ordinary entities with your
own components, or fire observable events. Tasks report back by triggering a success or failure event, so
there is no special task trait to implement.

`bevy_tsuri` is a fork of [bevy_behave](https://github.com/RJ/bevy_behave).

## Installation

```toml
[dependencies]
bevy_tsuri = "0.4"
```

| bevy_tsuri | bevy |
| ---------- | ---- |
| 0.3 – 0.4  | 0.20 |
| 0.2        | 0.18 |
| 0.1        | 0.17 |

## Quick start

```rust
use bevy::prelude::*;
use bevy_tsuri::prelude::*;

#[derive(Component, Clone)]
struct MoveTowards {
    target: Vec2,
    speed: f32,
}

#[derive(Clone)]
struct IsHungry;

fn main() {
    App::new()
        .add_plugins((DefaultPlugins, BehavePlugin::default()))
        .add_systems(Startup, setup)
        .add_systems(FixedUpdate, move_towards)
        .add_observer(on_is_hungry)
        .run();
}

fn setup(mut commands: Commands) {
    let npc = commands.spawn((Name::new("NPC"), Transform::default())).id();

    let tree = behave! {
        Behave::Forever => {
            Behave::Sequence => {
                Behave::trigger(IsHungry),
                Behave::spawn_named("Walk to food", MoveTowards { target: Vec2::new(100.0, 0.0), speed: 50.0 }),
                Behave::Wait(2.0),
            }
        }
    };

    // The tree entity is a child of the NPC, so the NPC is the target entity.
    commands.spawn((BehaveTree::new(tree), ChildOf(npc)));
}

// Task entities carry your components plus a BehaveCtx.
fn move_towards(
    tasks: Query<(&MoveTowards, &BehaveCtx)>,
    mut q: Query<&mut Transform>,
    time: Res<Time>,
    mut commands: Commands,
) {
    for (task, ctx) in &tasks {
        let Ok(mut transform) = q.get_mut(ctx.target_entity()) else {
            commands.trigger(ctx.failure());
            continue;
        };
        let pos = transform.translation.truncate();
        if pos.distance(task.target) < 1.0 {
            commands.trigger(ctx.success()); // task entity is despawned, tree continues
        } else {
            let step = (task.target - pos).normalize() * task.speed * time.delta_secs();
            transform.translation += step.extend(0.0);
        }
    }
}

// Trigger nodes are answered by an observer.
fn on_is_hungry(trigger: On<BehaveTrigger<IsHungry>>, mut commands: Commands) {
    let ctx = trigger.event().ctx();
    commands.trigger(ctx.success());
}
```

How it works:

1. Add `BehavePlugin` and spawn an entity with a `BehaveTree`. By default the tree controls its **parent** entity.
2. When a `Behave::spawn*` node runs, it spawns a child entity with your components and a `BehaveCtx`.
   Your systems do the work and finish the task with `commands.trigger(ctx.success())` or `ctx.failure()`.
   Then the task entity is despawned.
3. When a `Behave::trigger` node runs, it emits a `BehaveTrigger<T>` event. An observer answers it the same way,
   either straight away (to use it as a condition) or later from another system (keep a copy of the `BehaveCtx`).
4. When the whole tree finishes, `BehaveFinished(bool)` is inserted on the tree entity.

## API reference

Everything below comes from `use bevy_tsuri::prelude::*;`.

### Plugin

| Item | Description |
| ---- | ----------- |
| `BehavePlugin::default()` | Ticks trees in `FixedPreUpdate`. |
| `BehavePlugin::new(schedule)` | Ticks trees in the schedule you give it. |
| `BehavePlugin::with_synchronous(self)` | *Experimental.* Ticks trees in an exclusive system, so trigger results take effect in the same frame instead of the next one. |
| `BehaveSet` | The `SystemSet` the tick systems run in, for ordering your own systems. |

### Tree nodes: `Behave`

**Task nodes** (no children):

| Node | Behaviour |
| ---- | --------- |
| `Behave::spawn(bundle)` | Spawns an entity with `bundle` and a `BehaveCtx`, and waits for it to report a status. |
| `Behave::spawn_named(name, bundle)` | Same as `spawn`, and also adds a `Name` component. Don't put a `Name` in the bundle. |
| `Behave::trigger(value)` | Triggers `BehaveTrigger<T>` carrying `value`, and waits for an observer to report a status. |
| `Behave::Wait(secs)` | Succeeds after `secs` seconds. |
| `Behave::AlwaysSucceed` | Succeeds straight away. |
| `Behave::AlwaysFail` | Fails straight away. |

**Control flow nodes:**

| Node | Children | Behaviour |
| ---- | -------- | --------- |
| `Behave::Sequence` | 0+ | Runs children in order. Fails as soon as one fails, and succeeds if all succeed. |
| `Behave::Fallback` | 0+ | Runs children in order until one succeeds. Fails if all of them fail (also called a selector). |
| `Behave::Invert` | 1 | Swaps the success and failure of its child. |
| `Behave::Forever` | 1 | Restarts its child each time the child finishes, and never completes. |
| `Behave::RepeatUntilFailure` | 1 | Runs its child again each time it succeeds, and succeeds once the child fails. |

### `behave!` macro

Builds an `ego_tree::Tree<Behave>`. `ego_tree` is re-exported, so you can also build trees by hand.

```rust,ignore
let tree = behave! {
    Behave::Sequence => {
        Behave::Wait(1.0),          // a leaf
        Behave::Fallback => { ... }, // a node with children
        @ subtree,                  // merge in a Tree<Behave>
        @[ vec_of_behaves ],        // append each Behave from an iterator
        ... vec_of_subtrees,        // append each Tree<Behave> from an iterator
    }
};
```

### Components

| Item | Description |
| ---- | ----------- |
| `BehaveTree::new(tree)` | Runs `tree` on this entity. Panics if the tree is invalid. |
| `BehaveTree::verify(&tree) -> bool` | Checks that every node has an allowed number of children. |
| `BehaveTree::with_logging(self, bool)` | Turns on verbose debug logging for this tree. |
| `BehaveTargetEntity` | Sets which entity the tree controls: `Parent` (the default), `RootAncestor` or `Entity(e)`. |
| `BehaveFinished(bool)` | Inserted on the tree entity when the tree completes, holding its result. |
| `BehaveTimeout::from_secs(secs, succeed)` / `::new(duration, succeed)` | Add this to a spawn bundle to report success or failure automatically after a timeout. |
| `BehaveInterrupt::by(T)` / `::by_not(T)` | Add this to a spawn bundle. It checks the trigger `T` every frame, and when `T` succeeds (or fails, for `by_not`) it interrupts the task, which then reports success. You can chain more triggers with `.or(T)` and `.or_not(T)`. |

### Context and events

| Item | Description |
| ---- | ----------- |
| `BehaveCtx` | Added to spawned task entities and carried by trigger events. |
| `ctx.success()` / `ctx.failure()` | Return a `BehaveStatusReport` event. Pass it to `commands.trigger(...)` to complete the task. |
| `ctx.target_entity()` | The entity the tree controls. |
| `ctx.behave_entity()` | The entity that holds the `BehaveTree`. |
| `ctx.task_entity()` | The spawned task entity (`None` for trigger nodes). |
| `ctx.elapsed_secs()` | `Time::elapsed_secs()` at the moment the task started. |
| `ctx.is_for_entity()` / `ctx.is_for_trigger()` | Tell you which kind of node created the context. |
| `BehaveTrigger<T>` | The event emitted by `Behave::trigger`. `.inner()` returns your value and `.ctx()` returns the context. |
| `BehaveStatusReport` | `Success(ctx)` or `Failure(ctx)`, the event that completes a task. |

The rustdoc (`cargo doc --open`) has longer explanations and more examples.

## Development

```bash
cargo test           # unit tests and doc tests
cargo bench --bench tick
```

## License

MIT, see [LICENSE](LICENSE).
