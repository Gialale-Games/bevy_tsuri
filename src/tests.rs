// NB: you can println!("{}", tree); and run the test like this to see output:
// cargo test -- --nocapture test_at_list
use crate::prelude::*;

/// Empty sequences are permitted.
#[test]
fn test_empty_control_flow() {
    let tree = behave! {
        Behave::Sequence => {
            @[[]]
        }
    };
    assert!(BehaveTree::verify(&tree));
    assert_tree("Sequence", tree);

    let tree = behave! {
        Behave::Fallback => {
        }
    };
    assert!(BehaveTree::verify(&tree));
    assert_tree("Fallback", tree);
}

/// Tests using the @ [] syntax for including a list of task nodes,
/// eg Behave::spawn_named or Wait etc – nothing that has children.
#[test]
fn test_at_list() {
    let behaviours = [Behave::Wait(1.0), Behave::Wait(2.0), Behave::Wait(3.0)];
    let tree = behave! {
        Behave::Sequence => {
            Behave::Wait(5.0),
            @[ behaviours ]
        }
    };
    assert_tree(
        "Sequence
            ├── Wait(5s)
            ├── Wait(1s)
            ├── Wait(2s)
            └── Wait(3s)",
        tree,
    );
}

/// Tests using the @ syntax to insert a single subtree
#[test]
fn test_at_tree() {
    let subtree = behave! {
        Behave::Sequence => {
            Behave::Wait(1.0),
            Behave::Wait(2.0),
        }
    };
    let tree = behave! {
        Behave::Sequence => {
            Behave::Wait(5.0),
            @ subtree
        }
    };
    assert_tree(
        "Sequence
            ├── Wait(5s)
            └── Sequence
                ├── Wait(1s)
                └── Wait(2s)",
        tree,
    );
}

/// Shows how to use the ego_tree API to build a tree,
/// and then shows how to use the `...` syntax to append a list of subtrees.
#[test]
fn test_ego_tree_api() {
    let trees = [
        behave! {
            Behave::Wait(1.0),
        },
        behave! {
            Behave::Sequence => {
                Behave::Wait(1.0),
                Behave::Wait(2.0),
            }
        },
    ];
    let mut tree = ego_tree::Tree::new(Behave::Sequence);
    let mut root = tree.root_mut();
    root.append(Behave::Wait(0.1));
    for subtree in trees.clone() {
        root.append_subtree(subtree);
    }
    assert_tree(
        "Sequence
            ├── Wait(0.1s)
            ├── Wait(1s)
            └── Sequence
                ├── Wait(1s)
                └── Wait(2s)",
        tree.clone(),
    );

    // the ... syntax appends a list of subtrees, so this creates the same tree as above:
    let t2 = behave! {
        Behave::Sequence => {
            Behave::Wait(0.1),
            ... trees,
        }
    };

    assert_eq!(tree.to_string(), t2.to_string());
}

#[test]
fn test_root_ancestor_with_nested_trees() {
    use crate::prelude::*;
    use bevy::prelude::*;

    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(BehavePlugin::default());
    app.add_plugins(bevy::log::LogPlugin::default());
    app.add_systems(Startup, |mut commands: Commands| {
        let tree = behave! {
            Behave::Sequence => {
                Behave::Wait(1.0),
                Behave::spawn_named("Nested tree", BehaveTree::new(behave! { Behave::Wait(2.0) }).with_logging(true)),
            }
        };
        let id = commands.spawn(BehaveTree::new(tree).with_logging(true)).id();
        info!("spawned tree with id: {}", id);
    });
    app.add_observer(
        |t: On<Add<BehaveFinished>>,
         q: Query<(&BehaveFinished, &BehaveCtx)>,
         mut exit: MessageWriter<AppExit>,
         mut commands: Commands| {
            let Ok((finished, ctx)) = q.get(t.event().entity) else {
                // if there was no BehaveCtx on this entity, it was the topmost tree, so exit the test
                exit.write(AppExit::Success);
                return;
            };
            if finished.0 {
                commands.trigger(ctx.success());
            } else {
                commands.trigger(ctx.failure());
            }
        },
    );
    app.run();
}

#[test]
fn test_frame_delays_async() {
    run_frame_delays(false, 5);
}

#[test]
fn test_frame_delays_sync() {
    run_frame_delays(true, 1);
}

/// Increments a u32 frame counter at the start of FixedPreUpdate, before the trees tick.
/// Checks that the final frame number matches what we expect, once the topmost tree finishes.
///
/// Toggle for async/sync ticking.
fn run_frame_delays(sync: bool, expected_final_frame: u32) {
    use crate::prelude::*;
    use bevy::prelude::*;

    #[derive(Resource)]
    struct ExpectedFinalFrame(u32);

    #[derive(Resource, Default)]
    struct Frame(u32);

    fn tick_frame(mut frame: ResMut<Frame>) {
        frame.0 += 1;
        info!("Frame -> {}", frame.0);
    }

    // returns success or failure immediately
    #[derive(Clone)]
    struct CheckTrigger(bool);

    fn on_check_trigger(
        t: On<BehaveTrigger<CheckTrigger>>,
        mut commands: Commands,
        frame: Res<Frame>,
    ) {
        let CheckTrigger(success) = t.inner();
        info!("CheckTrigger @ {} returning {}", frame.0, success);
        if *success {
            commands.trigger(t.ctx().success());
        } else {
            commands.trigger(t.ctx().failure());
        }
    }

    // run once the topmost tree completes.
    fn final_tree_finished_checker(
        _t: On<Add<BehaveFinished>>,
        mut exit: MessageWriter<AppExit>,
        frame: Res<Frame>,
        expected_final_frame: Res<ExpectedFinalFrame>,
    ) {
        info!("Finished @ {}", frame.0);
        assert_eq!(
            frame.0, expected_final_frame.0,
            "Mismatch on final frame number"
        );
        exit.write(AppExit::Success);
    }

    let mut app = App::new();
    app.init_resource::<Frame>();
    app.insert_resource(ExpectedFinalFrame(expected_final_frame));
    app.add_observer(on_check_trigger);
    app.add_plugins(MinimalPlugins);
    if sync {
        app.add_plugins(BehavePlugin::default().with_synchronous());
    } else {
        app.add_plugins(BehavePlugin::default());
    }
    app.add_plugins(bevy::log::LogPlugin::default());
    app.add_systems(FixedPreUpdate, tick_frame.before(BehaveSet));
    app.add_systems(Startup, |mut commands: Commands| {
        let tree = behave! {
            Behave::Sequence => {
                Behave::trigger(CheckTrigger(true)),
                Behave::spawn_named("Nested tree", BehaveTree::new(behave! { Behave::trigger(CheckTrigger(true)), }).with_logging(true)),
            }
        };
        let id = commands.spawn(BehaveTree::new(tree).with_logging(true))
            .observe(final_tree_finished_checker)
            .id();
        info!("spawned tree with id: {}", id);
    });
    app.add_observer(
        |t: On<Add<BehaveFinished>>,
         q: Query<(&BehaveFinished, &BehaveCtx)>,
         mut commands: Commands| {
            let Ok((finished, ctx)) = q.get(t.event().entity) else {
                // if there was no BehaveCtx on this entity, it was the topmost tree, so just return.
                return;
            };
            if finished.0 {
                commands.trigger(ctx.success());
            } else {
                commands.trigger(ctx.failure());
            }
        },
    );
    app.run();
}

/// Test that BehaveInterrupt works as expected
#[test]
fn test_behave_interrupt() {
    use crate::prelude::*;
    use bevy::prelude::*;

    #[derive(Component, Clone)]
    struct LongRunningTask;

    #[derive(Clone)]
    struct CheckInterrupt;

    #[derive(Resource, Default)]
    struct TestState {
        interrupt: bool,
    }

    fn check_interrupt(
        trigger: On<BehaveTrigger<CheckInterrupt>>,
        test_state: Res<TestState>,
        mut commands: Commands,
    ) {
        if test_state.interrupt {
            commands.trigger(trigger.ctx().success());
        } else {
            commands.trigger(trigger.ctx().failure());
        }
    }

    fn on_task_finished(
        trigger: On<Add<BehaveFinished>>,
        query: Query<&BehaveFinished>,
        mut exit: MessageWriter<AppExit>,
    ) {
        let finished = query.get(trigger.event().entity).unwrap();
        let result = finished.0;
        assert!(result, "long task was not interrupted.");
        exit.write(AppExit::Success);
    }

    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(BehavePlugin::default());
    app.add_plugins(bevy::log::LogPlugin::default());
    app.init_resource::<TestState>();

    app.add_observer(check_interrupt);
    app.add_observer(on_task_finished);

    app.add_systems(
        Startup,
        |mut commands: Commands, mut test_state: ResMut<TestState>| {
            test_state.interrupt = true;

            let tree = behave! {
                Behave::spawn_named("Long task with interrupt", (
                    LongRunningTask,
                    BehaveInterrupt::by(CheckInterrupt),
                    BehaveTimeout::from_secs(1., false)
                ))
            };

            commands.spawn(BehaveTree::new(tree).with_logging(true));
        },
    );

    app.run();
}

/// Test BehaveInterrupt with multiple triggers
#[test]
fn test_behave_interrupt_inverted() {
    use crate::prelude::*;
    use bevy::prelude::*;

    #[derive(Component, Clone)]
    struct LongRunningTask;

    #[derive(Clone)]
    struct CheckInterrupt;

    #[derive(Clone)]
    struct CheckSecondInterrupt;

    #[derive(Resource, Default)]
    struct TestState {
        interrupt: bool,
    }

    fn check_interrupt(trigger: On<BehaveTrigger<CheckInterrupt>>, mut commands: Commands) {
        commands.trigger(trigger.ctx().failure());
    }

    fn check_second_interrupt(
        trigger: On<BehaveTrigger<CheckSecondInterrupt>>,
        test_state: Res<TestState>,
        mut commands: Commands,
    ) {
        if test_state.interrupt {
            commands.trigger(trigger.ctx().failure());
        } else {
            commands.trigger(trigger.ctx().success());
        }
    }

    fn on_task_finished(
        trigger: On<Add<BehaveFinished>>,
        query: Query<&BehaveFinished>,
        mut exit: MessageWriter<AppExit>,
    ) {
        let finished = query.get(trigger.event().entity).unwrap();
        let result = finished.0;
        assert!(result, "long task was not interrupted.");
        exit.write(AppExit::Success);
    }

    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(BehavePlugin::default());
    app.add_plugins(bevy::log::LogPlugin::default());
    app.init_resource::<TestState>();

    app.add_observer(check_interrupt);
    app.add_observer(check_second_interrupt);
    app.add_observer(on_task_finished);

    app.add_systems(
        Startup,
        |mut commands: Commands, mut test_state: ResMut<TestState>| {
            test_state.interrupt = true;

            let tree = behave! {
                Behave::spawn_named("Long task with multiple interrupts", (
                    LongRunningTask,
                    BehaveInterrupt::by(CheckInterrupt).or_not(CheckSecondInterrupt),
                    BehaveTimeout::from_secs(1., false)
                ))
            };

            commands.spawn(BehaveTree::new(tree).with_logging(true));
        },
    );

    app.run();
}

/// asserts the tree.to_string matches the expected string, accounting for whitespace/indentation
mod control_flow {
    use crate::prelude::*;
    use bevy::prelude::*;

    const UPDATES: usize = 60;

    #[derive(Resource, Default)]
    struct Log(Vec<&'static str>);

    /// How many more times [`Condition`] succeeds before it fails.
    #[derive(Resource)]
    struct Budget(u32);

    /// Logs "cond" and succeeds while [`Budget`] lasts.
    #[derive(Clone)]
    struct Condition;

    /// Logs its name and reports the given result.
    #[derive(Clone)]
    struct Record(&'static str, bool);

    /// A spawned task that logs "task" and succeeds after this many updates.
    #[derive(Component, Clone)]
    struct Task(u32);

    fn on_condition(
        t: On<BehaveTrigger<Condition>>,
        mut budget: ResMut<Budget>,
        mut log: ResMut<Log>,
        mut commands: Commands,
    ) {
        log.0.push("cond");
        if budget.0 > 0 {
            budget.0 -= 1;
            commands.trigger(t.ctx().success());
        } else {
            commands.trigger(t.ctx().failure());
        }
    }

    fn on_record(t: On<BehaveTrigger<Record>>, mut log: ResMut<Log>, mut commands: Commands) {
        let Record(name, success) = t.inner();
        log.0.push(name);
        if *success {
            commands.trigger(t.ctx().success());
        } else {
            commands.trigger(t.ctx().failure());
        }
    }

    fn tick_tasks(
        mut tasks: Query<(&mut Task, &BehaveCtx)>,
        mut log: ResMut<Log>,
        mut commands: Commands,
    ) {
        for (mut task, ctx) in &mut tasks {
            task.0 = task.0.saturating_sub(1);
            if task.0 == 0 {
                log.0.push("task");
                commands.trigger(ctx.success());
            }
        }
    }

    /// Runs `tree` for a fixed number of updates and returns what it logged
    /// and its result, if it finished.
    fn run(tree: Tree<Behave>, budget: u32, sync: bool) -> (Vec<&'static str>, Option<bool>) {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        let plugin = BehavePlugin::new(Update);
        app.add_plugins(if sync {
            plugin.with_synchronous()
        } else {
            plugin
        });
        app.init_resource::<Log>();
        app.insert_resource(Budget(budget));
        app.add_observer(on_condition);
        app.add_observer(on_record);
        app.add_systems(Update, tick_tasks.before(BehaveSet));
        let tree = app.world_mut().spawn(BehaveTree::new(tree)).id();
        for _ in 0..UPDATES {
            app.update();
        }
        let finished = app.world().get::<BehaveFinished>(tree).map(|f| f.0);
        let log = app.world_mut().remove_resource::<Log>().unwrap_or_default();
        (log.0, finished)
    }

    fn repeat_spawned_task() -> Tree<Behave> {
        behave! {
            Behave::RepeatUntilFailure => {
                Behave::Sequence => {
                    Behave::trigger(Condition),
                    Behave::spawn_named("Task", Task(2)),
                    Behave::trigger(Record("body", true)),
                }
            }
        }
    }

    #[test]
    fn repeat_until_failure_reruns_its_child_until_it_fails() {
        for sync in [false, true] {
            let (log, finished) = run(repeat_spawned_task(), 3, sync);
            assert_eq!(
                log,
                [
                    "cond", "task", "body", "cond", "task", "body", "cond", "task", "body", "cond"
                ],
                "sync: {sync}"
            );
            assert_eq!(finished, Some(true), "sync: {sync}");
        }
    }

    #[test]
    fn repeat_until_failure_lets_its_parent_continue() {
        let tree = behave! {
            Behave::Sequence => {
                @ repeat_spawned_task(),
                Behave::trigger(Record("after", true)),
            }
        };
        let (log, finished) = run(tree, 2, false);
        assert_eq!(
            log,
            [
                "cond", "task", "body", "cond", "task", "body", "cond", "after"
            ]
        );
        assert_eq!(finished, Some(true));
    }

    #[test]
    fn repeat_until_failure_takes_exactly_one_child() {
        assert!(!BehaveTree::verify(&behave! { Behave::RepeatUntilFailure }));
        assert!(!BehaveTree::verify(&behave! {
            Behave::RepeatUntilFailure => {
                Behave::AlwaysSucceed,
                Behave::AlwaysFail,
            }
        }));
    }
}

#[test]
fn test_despawn_by_trigger_mid_tick_async() {
    run_despawn_by_trigger_mid_tick(false);
}

#[test]
fn test_despawn_by_trigger_mid_tick_sync() {
    run_despawn_by_trigger_mid_tick(true);
}

/// A trigger observer runs while the tick's command batch is applied, so it can despawn trees
/// whose status inserts are still queued behind it in that batch. Waiters spawned on both sides
/// of the despawner make sure some of those inserts follow the despawn, and the panicking error
/// handler turns a failed insert into a test failure.
fn run_despawn_by_trigger_mid_tick(sync: bool) {
    use bevy::prelude::*;

    #[derive(Clone)]
    struct Answered;

    #[derive(Clone)]
    struct Unanswered;

    #[derive(Clone)]
    struct DespawnWaiters;

    #[derive(Component)]
    struct Waiter;

    fn on_answered(t: On<BehaveTrigger<Answered>>, mut commands: Commands) {
        commands.trigger(t.ctx().success());
    }

    fn on_despawn_waiters(
        t: On<BehaveTrigger<DespawnWaiters>>,
        waiters: Query<Entity, With<Waiter>>,
        mut commands: Commands,
    ) {
        for waiter in &waiters {
            commands.entity(waiter).despawn();
        }
        commands.trigger(t.ctx().success());
    }

    let mut app = App::new();
    app.set_error_handler(bevy::ecs::error::panic);
    app.add_plugins(MinimalPlugins);
    let plugin = BehavePlugin::new(Update);
    app.add_plugins(if sync {
        plugin.with_synchronous()
    } else {
        plugin
    });
    app.add_observer(on_answered);
    app.add_observer(on_despawn_waiters);

    let waiter = || {
        (
            Waiter,
            BehaveTree::new(behave! { Behave::trigger(Unanswered) }),
        )
    };
    let waiters_before: Vec<Entity> = (0..3)
        .map(|_| app.world_mut().spawn(waiter()).id())
        .collect();
    let despawner = app
        .world_mut()
        .spawn(BehaveTree::new(behave! {
            Behave::Sequence => {
                Behave::trigger(Answered),
                Behave::trigger(DespawnWaiters),
            }
        }))
        .id();
    let waiters_after: Vec<Entity> = (0..3)
        .map(|_| app.world_mut().spawn(waiter()).id())
        .collect();

    for _ in 0..4 {
        app.update();
    }

    for waiter in waiters_before.iter().chain(&waiters_after) {
        assert!(
            app.world().get_entity(*waiter).is_err(),
            "waiter {waiter} survived"
        );
    }
    assert!(app.world().get::<BehaveFinished>(despawner).is_some());
}

#[test]
fn test_task_orphaned_by_trigger_mid_tick_async() {
    run_task_orphaned_by_trigger_mid_tick(false);
}

#[test]
fn test_task_orphaned_by_trigger_mid_tick_sync() {
    run_task_orphaned_by_trigger_mid_tick(true);
}

/// A tree despawned by a trigger observer earlier in the tick's command batch never becomes the
/// parent of a task entity spawned later in that batch, so its despawn can't take the task with
/// it. The task's status report must despawn it instead.
fn run_task_orphaned_by_trigger_mid_tick(sync: bool) {
    use bevy::prelude::*;

    #[derive(Clone)]
    struct DespawnVictims;

    #[derive(Component)]
    struct Victim;

    #[derive(Component, Clone)]
    struct Task;

    fn on_despawn_victims(
        t: On<BehaveTrigger<DespawnVictims>>,
        victims: Query<Entity, With<Victim>>,
        mut commands: Commands,
    ) {
        for victim in &victims {
            commands.entity(victim).despawn();
        }
        commands.trigger(t.ctx().success());
    }

    fn report_tasks(tasks: Query<&BehaveCtx, With<Task>>, mut commands: Commands) {
        for ctx in &tasks {
            commands.trigger(ctx.success());
        }
    }

    let mut app = App::new();
    app.set_error_handler(bevy::ecs::error::panic);
    app.add_plugins(MinimalPlugins);
    let plugin = BehavePlugin::new(Update);
    app.add_plugins(if sync {
        plugin.with_synchronous()
    } else {
        plugin
    });
    app.add_observer(on_despawn_victims);
    app.add_systems(Update, report_tasks);

    let victim = || {
        (
            Victim,
            BehaveTree::new(behave! { Behave::spawn_named("Task", Task) }),
        )
    };
    let victims_before: Vec<Entity> = (0..3)
        .map(|_| app.world_mut().spawn(victim()).id())
        .collect();
    app.world_mut().spawn(BehaveTree::new(behave! {
        Behave::trigger(DespawnVictims)
    }));
    let victims_after: Vec<Entity> = (0..3)
        .map(|_| app.world_mut().spawn(victim()).id())
        .collect();

    for _ in 0..4 {
        app.update();
    }

    for victim in victims_before.iter().chain(&victims_after) {
        assert!(
            app.world().get_entity(*victim).is_err(),
            "victim {victim} survived"
        );
    }
    let tasks = app
        .world_mut()
        .query_filtered::<Entity, With<Task>>()
        .iter(app.world())
        .count();
    assert_eq!(tasks, 0, "orphaned task entities survived");
}

fn assert_tree(s: &str, tree: Tree<Behave>) {
    // strip and tidy any indent spaces in the expected output so we can easily compare
    let leading_spaces = s
        .lines()
        .find(|line| !line.trim().is_empty() && line.starts_with(' '))
        .map(|line| line.len() - line.trim_start().len())
        .unwrap_or(0);
    let mut expected = s
        .lines()
        .map(|line| {
            if line.len() >= leading_spaces {
                &line[leading_spaces..]
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    expected.push('\n');
    assert_eq!(tree.to_string(), expected);
}

/// In synchronous mode a Forever loop of instantly-answered triggers restarts once per frame,
/// rather than spinning until the tick loop's sanity limit.
#[test]
fn test_sync_forever_restarts_once_per_frame() {
    use crate::prelude::*;
    use bevy::prelude::*;

    #[derive(Clone)]
    struct Ping;

    #[derive(Resource, Default)]
    struct Pings(u32);

    fn on_ping(t: On<BehaveTrigger<Ping>>, mut pings: ResMut<Pings>, mut commands: Commands) {
        pings.0 += 1;
        commands.trigger(t.ctx().success());
    }

    const UPDATES: u32 = 10;
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(BehavePlugin::new(Update).with_synchronous());
    app.init_resource::<Pings>();
    app.add_observer(on_ping);
    app.world_mut().spawn(BehaveTree::new(behave! {
        Behave::Forever => { Behave::trigger(Ping) }
    }));
    for _ in 0..UPDATES {
        app.update();
    }
    assert_eq!(app.world().resource::<Pings>().0, UPDATES);
}

/// In synchronous mode each tree's loop restarts at most once per frame, even while another tree
/// still makes progress and keeps the tick loop going.
#[test]
fn test_sync_loops_restart_once_per_frame_with_two_trees() {
    use crate::prelude::*;
    use bevy::prelude::*;

    #[derive(Clone)]
    struct PingA;
    #[derive(Clone)]
    struct PingB;

    #[derive(Resource, Default)]
    struct Pings {
        a: u32,
        b: u32,
    }

    fn on_ping_a(t: On<BehaveTrigger<PingA>>, mut pings: ResMut<Pings>, mut commands: Commands) {
        pings.a += 1;
        commands.trigger(t.ctx().success());
    }
    fn on_ping_b(t: On<BehaveTrigger<PingB>>, mut pings: ResMut<Pings>, mut commands: Commands) {
        pings.b += 1;
        commands.trigger(t.ctx().success());
    }

    const UPDATES: u32 = 10;
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(BehavePlugin::new(Update).with_synchronous());
    app.init_resource::<Pings>();
    app.add_observer(on_ping_a);
    app.add_observer(on_ping_b);
    app.world_mut().spawn(BehaveTree::new(behave! {
        Behave::Forever => { Behave::trigger(PingA) }
    }));
    app.world_mut().spawn(BehaveTree::new(behave! {
        Behave::Forever => {
            Behave::Sequence => {
                Behave::trigger(PingB),
                Behave::trigger(PingB),
            }
        }
    }));
    for _ in 0..UPDATES {
        app.update();
    }
    let pings = app.world().resource::<Pings>();
    // one iteration per frame each: one PingA, and two PingBs.
    assert_eq!(pings.a, UPDATES);
    assert_eq!(pings.b, 2 * UPDATES);
}
