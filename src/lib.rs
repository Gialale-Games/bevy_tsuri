//! A behaviour tree system for bevy.
#![doc = include_str!("../readme.inc.md")]
#![deny(missing_docs)]
use std::{borrow::Cow, ops::RangeInclusive};

use bevy::prelude::*;
use ego_tree::*;

mod behave_trigger;
mod ctx;
mod dyn_bundle;
mod interrupt;
mod plugin;

#[cfg(test)]
mod tests;

use behave_trigger::*;
use ctx::*;
use dyn_bundle::prelude::*;

// in case users want to construct the tree without using the macro, we reexport:
pub use ego_tree;
use plugin::TickCtx;

/// Includes the ego_tree `tree!` macro for easy tree construction.
/// this crate also re-exports `ego_tree` so you can construct trees manually.
pub mod prelude {
    pub use super::behave;
    pub use super::behave_trigger::BehaveTrigger;
    pub use super::ctx::*;
    pub use super::interrupt::BehaveInterrupt;
    pub use super::plugin::*;
    pub use super::{Behave, BehaveFinished};
    pub use ego_tree::*;
}

/// A node on the behave tree can be in one of these states
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
enum BehaveNodeStatus {
    /// Node reported success
    Success,
    /// Node reported failure
    Failure,
    /// A task is in progress
    Running,
    /// Ticking to await a timer
    RunningTimer,
    /// Ticking suspended until trigger reports a status
    AwaitingTrigger,
    /// Next tick, reset node and descendants to initial state, for re-running.
    PendingReset,
}

/// Inserted on the entity with the BehaveTree when the tree has finished executing.
/// Containts the final result of the tree.
#[derive(Component, Reflect, Debug)]
pub struct BehaveFinished(pub bool);

/// A behaviour added to the tree by a user, which we convert to a a BehaviourNode tree internally
/// to run the tree. This is the template of the behaviour without all the internal runtime state.
///
/// Constuction is via static fns on Behave, so we can do the dynamic bundle stuff.
/// although this probably makes it hard to load the tree def from an asset file?
#[derive(Clone)]
pub enum Behave {
    /// Waits this many seconds before Succeeding
    Wait(f32),
    /// Spawns an entity, and waits for it to trigger a status report
    /// Use the Behaviour::dynamic_bundle fn to create.
    DynamicEntity {
        /// The name value of the Name component for this entity.
        name: Cow<'static, str>,
        /// The dynamic bundle to spawn.
        dynamic_bundel: DynamicBundel,
    },
    /// Runs children in sequence, failing if any fails, succeeding if all succeed
    Sequence,
    /// Runs children in sequence until one succeeds. If all fail, this fails.
    Fallback,
    /// Inverts success/failure of child. Must only have one child.
    Invert,
    /// Always succeeds
    AlwaysSucceed,
    /// Always fails
    AlwaysFail,
    /// Returns a result from a trigger. Can be used as a conditional (returning success or failure)
    /// or simply to execute some bevy systems code without spawning an entity.
    TriggerReq(DynamicTrigger),
    /// Loops forever
    Forever,
    /// Runs its child again each time it succeeds, and succeeds once it fails.
    RepeatUntilFailure,
}

impl std::fmt::Display for Behave {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Behave::Wait(secs) => write!(f, "Wait({secs}s)"),
            Behave::DynamicEntity { name, .. } => write!(f, "Spawn({name})"),
            Behave::Sequence => write!(f, "Sequence"),
            Behave::Fallback => write!(f, "Fallback"),
            Behave::Invert => write!(f, "Invert"),
            Behave::AlwaysSucceed => write!(f, "AlwaysSucceed"),
            Behave::AlwaysFail => write!(f, "AlwaysFail"),
            Behave::TriggerReq(t) => write!(f, "Trigger({})", t.type_name()),
            Behave::Forever => write!(f, "Forever"),
            Behave::RepeatUntilFailure => write!(f, "RepeatUntilFailure"),
        }
    }
}

impl Behave {
    /// Creates a new Behave::DynamicEntity, which means when this node runs, a new entity
    /// will be spawned with the components you provide in the `bundle` (as well as a [`BehaveCtx`]).
    pub fn spawn<T: Bundle + Clone>(bundle: T) -> Behave {
        Behave::DynamicEntity {
            name: "unnamed".into(),
            dynamic_bundel: DynamicBundel::new(bundle),
        }
    }
    /// Creates a new named Behave::DynamicEntity, which means when this node runs, a new entity
    /// will be spawned with:
    /// * the components you provide in the `bundle`
    /// * A bevy `Name` component with the value of `name`
    /// * [`BehaveCtx`]
    ///
    /// **NB** Don't include a `Name`` component in the bundle, since this fn adds on based on `name`.
    pub fn spawn_named<T: Bundle + Clone>(name: impl Into<Cow<'static, str>>, bundle: T) -> Behave {
        let name = name.into();
        Behave::DynamicEntity {
            name: name.clone(),
            dynamic_bundel: DynamicBundel::new((Name::new(name), bundle)),
        }
    }
    /// Creates a new Behave::TriggerReq, which means when this node runs, a trigger will be emitted
    /// using `BehaveTrigger<T>`. You can access the `value` in an observer using `trigger.event().inner()`.
    pub fn trigger<T: Clone + Send + Sync + 'static>(value: T) -> Self {
        Behave::TriggerReq(DynamicTrigger::new(value))
    }
    /// The permitted number of children for this node
    pub(crate) fn permitted_children(&self) -> RangeInclusive<usize> {
        match self {
            Behave::Sequence => 0..=usize::MAX,
            Behave::Fallback => 0..=usize::MAX,
            Behave::Forever => 1..=usize::MAX,
            Behave::RepeatUntilFailure => 1..=1,
            Behave::Invert => 1..=1,
            // Task nodes have no children:
            Behave::Wait(_) => 0..=0,
            Behave::TriggerReq(_) => 0..=0,
            Behave::DynamicEntity { .. } => 0..=0,
            // AlwaysSucceed and AlwaysFail are pseudo task nodes that don't have children:
            Behave::AlwaysSucceed => 0..=0,
            Behave::AlwaysFail => 0..=0,
        }
    }
}

/// A state wraps the behaviour, and is the node in our internal tree representation of the behaviour tree
/// One per Behave, with extra state bits.
#[derive(Clone)]
pub(crate) struct BehaveNode {
    /// The result of this node so far, shared by every kind of node.
    pub(crate) status: Option<BehaveNodeStatus>,
    /// What kind of node this is, with any state of its own.
    pub(crate) kind: NodeKind,
}

/// The per-kind data of a [`BehaveNode`]. Kinds with no state of their own are unit variants.
#[derive(Clone)]
pub(crate) enum NodeKind {
    Forever,
    Wait {
        start_time: Option<f32>,
        secs_to_wait: f32,
    },
    DynamicEntity {
        // None until something spawned.
        task_status: EntityTaskStatus,
        bundle: DynamicBundel,
        name: Cow<'static, str>,
    },
    SequenceFlow,
    FallbackFlow,
    Invert,
    AlwaysSucceed,
    AlwaysFail,
    TriggerReq {
        task_status: TriggerTaskStatus,
        trigger: DynamicTrigger,
    },
    RepeatUntilFailure,
}

#[derive(Clone, Debug)]
enum EntityTaskStatus {
    NotStarted,
    Started(Entity),
    Complete(bool),
}

#[derive(Clone, Debug)]
enum TriggerTaskStatus {
    NotTriggered,
    Triggered,
    Complete(bool),
}

impl std::fmt::Display for BehaveNode {
    #[rustfmt::skip]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.kind {
            NodeKind::Forever => write!(f, "Forever")?,
            NodeKind::TriggerReq { trigger, .. } => write!(f, "TriggerReq({})", trigger.type_name())?,
            NodeKind::Wait { secs_to_wait, .. } => write!(f, "Wait({secs_to_wait})")?,
            NodeKind::DynamicEntity {name, .. } => write!(f, "DynamicEntity({name})")?,
            NodeKind::SequenceFlow => write!(f, "SequenceFlow")?,
            NodeKind::FallbackFlow => write!(f, "FallbackFlow")?,
            NodeKind::Invert => write!(f, "Invert")?,
            NodeKind::AlwaysSucceed => write!(f, "AlwaysSucceed")?,
            NodeKind::AlwaysFail => write!(f, "AlwaysFail")?,
            NodeKind::RepeatUntilFailure => write!(f, "RepeatUntilFailure")?,
        }
        match self.status {
            Some(BehaveNodeStatus::Success) => write!(f, " --> ✅"),
            Some(BehaveNodeStatus::Failure) => write!(f, " --> ❌"),
            Some(BehaveNodeStatus::Running) => write!(f, " --> ⏳"),
            Some(BehaveNodeStatus::RunningTimer) => write!(f, " --> ⏳"),
            Some(BehaveNodeStatus::AwaitingTrigger) => write!(f, " --> ⏳"),
            Some(BehaveNodeStatus::PendingReset) => write!(f, " --> 🔄"),
            _ => Ok(()),
        }
    }
}

impl BehaveNode {
    pub(crate) fn reset(&mut self) {
        self.status = None;
        match &mut self.kind {
            NodeKind::TriggerReq { task_status, .. } => {
                *task_status = TriggerTaskStatus::NotTriggered;
            }
            NodeKind::Wait { start_time, .. } => {
                *start_time = None;
            }
            NodeKind::DynamicEntity { task_status, .. } => {
                *task_status = EntityTaskStatus::NotStarted;
            }
            NodeKind::Forever
            | NodeKind::SequenceFlow
            | NodeKind::FallbackFlow
            | NodeKind::Invert
            | NodeKind::AlwaysSucceed
            | NodeKind::AlwaysFail
            | NodeKind::RepeatUntilFailure => {}
        }
    }
    pub(crate) fn new(behave: Behave) -> Self {
        let kind = match behave {
            Behave::Forever => NodeKind::Forever,
            Behave::TriggerReq(trig_fn) => NodeKind::TriggerReq {
                task_status: TriggerTaskStatus::NotTriggered,
                trigger: trig_fn,
            },
            Behave::Wait(secs_to_wait) => NodeKind::Wait {
                start_time: None,
                secs_to_wait,
            },
            Behave::DynamicEntity {
                name,
                dynamic_bundel: bundle,
            } => NodeKind::DynamicEntity {
                task_status: EntityTaskStatus::NotStarted,
                bundle,
                name,
            },
            Behave::Sequence => NodeKind::SequenceFlow,
            Behave::Fallback => NodeKind::FallbackFlow,
            Behave::Invert => NodeKind::Invert,
            Behave::AlwaysSucceed => NodeKind::AlwaysSucceed,
            Behave::AlwaysFail => NodeKind::AlwaysFail,
            Behave::RepeatUntilFailure => NodeKind::RepeatUntilFailure,
        };
        Self { status: None, kind }
    }
}

fn reset_descendants(n: &mut NodeMut<BehaveNode>) {
    n.for_each_descendant(|node| node.value().reset());
}

/// The result of ticking a node (and its descendants) or a whole tree.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) struct TickOutcome {
    /// The status of the ticked node.
    pub(crate) status: BehaveNodeStatus,
    /// A looping node (Forever, RepeatUntilFailure) at or below the ticked node completed an
    /// iteration during this tick, and will restart its child next tick.
    pub(crate) loop_restarted: bool,
}

impl From<BehaveNodeStatus> for TickOutcome {
    fn from(status: BehaveNodeStatus) -> Self {
        Self {
            status,
            loop_restarted: false,
        }
    }
}

fn tick_node(
    n: &mut NodeMut<BehaveNode>,
    commands: &mut Commands,
    tick_ctx: &TickCtx,
) -> TickOutcome {
    use NodeKind::*;
    // short circuit nodes that have already got a result
    let reset_needed = match n.value().status {
        Some(BehaveNodeStatus::Success) => return BehaveNodeStatus::Success.into(),
        Some(BehaveNodeStatus::Failure) => return BehaveNodeStatus::Failure.into(),
        Some(BehaveNodeStatus::PendingReset) => true,
        _ => false,
    };
    if reset_needed {
        n.value().status = Some(BehaveNodeStatus::Running);
        reset_descendants(n);
    }
    let task_node = n.id();
    let BehaveNode { status, kind } = n.value();
    let mut loop_restarted = false;
    let status = match kind {
        Forever => {
            n.value().status = Some(BehaveNodeStatus::Running);
            let mut only_child = n.first_child().expect("Forever nodes must have a child");
            if only_child.has_siblings() {
                panic!("Forever nodes must have a single child, not multiple children");
            }
            let child_outcome = tick_node(&mut only_child, commands, tick_ctx);
            loop_restarted |= child_outcome.loop_restarted;
            match child_outcome.status {
                // if our child node completes, reset next tick so we can run it again
                BehaveNodeStatus::Success | BehaveNodeStatus::Failure => {
                    loop_restarted = true;
                    n.value().status = Some(BehaveNodeStatus::PendingReset);
                    BehaveNodeStatus::PendingReset
                }
                BehaveNodeStatus::PendingReset => BehaveNodeStatus::Running,
                other => other,
            }
        }
        RepeatUntilFailure => {
            let Some(mut only_child) = n.first_child() else {
                warn!("RepeatUntilFailure with no child, returning success anyway");
                return BehaveNodeStatus::Success.into();
            };
            let child_outcome = tick_node(&mut only_child, commands, tick_ctx);
            loop_restarted |= child_outcome.loop_restarted;
            let res = match child_outcome.status {
                BehaveNodeStatus::Success => {
                    loop_restarted = true;
                    BehaveNodeStatus::PendingReset
                }
                BehaveNodeStatus::Failure => BehaveNodeStatus::Success,
                BehaveNodeStatus::PendingReset => BehaveNodeStatus::Running,
                other => other,
            };
            n.value().status = Some(res);
            res
        }
        TriggerReq {
            task_status: task_status @ TriggerTaskStatus::NotTriggered,
            trigger,
        } => {
            let ctx = BehaveCtx::new_for_trigger(task_node, tick_ctx);
            commands.dyn_trigger(trigger.clone(), ctx);
            // Don't use AwaitingTrigger for this, because of ordering issues..
            // the trigger response arrives BEFORE we insert the BehaveAwaitingTrigger component,
            // so the trigger response handler can't remove it, so it never ticks.
            *task_status = TriggerTaskStatus::Triggered;
            *status = Some(BehaveNodeStatus::Running);
            BehaveNodeStatus::Running
        }
        #[rustfmt::skip]
        TriggerReq {task_status: TriggerTaskStatus::Complete(true), ..} => {
            *status = Some(BehaveNodeStatus::Success);
            BehaveNodeStatus::Success
        }
        #[rustfmt::skip]
        TriggerReq {task_status: TriggerTaskStatus::Complete(false), ..} => {
            *status = Some(BehaveNodeStatus::Failure);
            BehaveNodeStatus::Failure
        }
        // in this case, the trigger didn't report a result immediately, so we go into awaiting trigger mode.
        // this happens if the trigger hands the ctx off to another system to report the result later.
        #[rustfmt::skip]
        TriggerReq {task_status: TriggerTaskStatus::Triggered, .. } => {
            *status = Some(BehaveNodeStatus::AwaitingTrigger);
            BehaveNodeStatus::AwaitingTrigger
        }
        Invert => {
            let mut only_child = n.first_child().expect("Invert nodes must have a child");
            if only_child.has_siblings() {
                panic!("Invert nodes must have a single child, not multiple children");
            }
            let child_outcome = tick_node(&mut only_child, commands, tick_ctx);
            loop_restarted |= child_outcome.loop_restarted;
            let res = match child_outcome.status {
                BehaveNodeStatus::Success => BehaveNodeStatus::Failure, // swapped
                BehaveNodeStatus::Failure => BehaveNodeStatus::Success, // swapped
                BehaveNodeStatus::PendingReset => BehaveNodeStatus::Running,
                other => other,
            };
            n.value().status = Some(res);
            res
        }
        AlwaysSucceed => {
            *status = Some(BehaveNodeStatus::Success);
            BehaveNodeStatus::Success
        }
        AlwaysFail => {
            *status = Some(BehaveNodeStatus::Failure);
            BehaveNodeStatus::Failure
        }
        // start waiting
        Wait {
            start_time: start_time @ None,
            ..
        } => {
            *start_time = Some(tick_ctx.elapsed_secs);
            *status = Some(BehaveNodeStatus::Running);
            BehaveNodeStatus::Running
        }
        // continue waiting
        Wait {
            start_time: Some(start_time),
            secs_to_wait,
        } => {
            let elapsed = tick_ctx.elapsed_secs - *start_time;
            if elapsed > *secs_to_wait {
                *status = Some(BehaveNodeStatus::Success);
                return BehaveNodeStatus::Success.into();
            }
            BehaveNodeStatus::RunningTimer
        }
        // spawn a new entity for this task
        DynamicEntity {
            task_status: task_status @ EntityTaskStatus::NotStarted,
            bundle,
            name: _,
        } => {
            let mut e = commands.spawn(ChildOf(tick_ctx.bt_entity));
            let ctx = BehaveCtx::new_for_entity(task_node, tick_ctx, e.id());
            let id = e.dyn_insert(bundle.clone(), Some(ctx)).id();
            *task_status = EntityTaskStatus::Started(id);
            *status = Some(BehaveNodeStatus::Running);
            BehaveNodeStatus::Running
        }
        #[rustfmt::skip]
        DynamicEntity { task_status: EntityTaskStatus::Started(_), .. } if *status == Some(BehaveNodeStatus::Running) => {
            *status = Some(BehaveNodeStatus::AwaitingTrigger);
            BehaveNodeStatus::AwaitingTrigger
        }
        #[rustfmt::skip]
        DynamicEntity{ task_status: EntityTaskStatus::Started(_), .. } => unreachable!("Short circuit should prevent this while AwaitingTrigger"),
        #[rustfmt::skip]
        DynamicEntity {task_status: EntityTaskStatus::Complete(true), ..} => {
            *status = Some(BehaveNodeStatus::Success);
            BehaveNodeStatus::Success
        }
        #[rustfmt::skip]
        DynamicEntity {task_status: EntityTaskStatus::Complete(false), ..} => {
            *status = Some(BehaveNodeStatus::Failure);
            BehaveNodeStatus::Failure
        }
        // don't bind any fields here because we need to mutably borrow the node again
        SequenceFlow => {
            let Some(mut child) = n.first_child() else {
                warn!("SequenceFlow with no children, returning success anyway");
                return BehaveNodeStatus::Success.into();
            };

            let mut final_status;
            loop {
                let child_outcome = tick_node(&mut child, commands, tick_ctx);
                loop_restarted |= child_outcome.loop_restarted;
                match child_outcome.status {
                    BehaveNodeStatus::Success => {
                        final_status = BehaveNodeStatus::Success;
                        if let Ok(next_child) = child.into_next_sibling() {
                            child = next_child;
                            continue;
                        } else {
                            break;
                        }
                    }
                    BehaveNodeStatus::PendingReset => {
                        final_status = BehaveNodeStatus::Running;
                        break;
                    }
                    // A non-success state just gets bubbled up to the parent
                    other => {
                        final_status = other;
                        break;
                    }
                }
            }
            n.value().status = Some(final_status);
            final_status
        }

        FallbackFlow => {
            let Some(mut child) = n.first_child() else {
                warn!("FallbackFlow with no children, returning success anyway");
                return BehaveNodeStatus::Success.into();
            };

            let mut final_status;
            loop {
                let child_outcome = tick_node(&mut child, commands, tick_ctx);
                loop_restarted |= child_outcome.loop_restarted;
                match child_outcome.status {
                    BehaveNodeStatus::Failure => {
                        // a child fails, try the next one, or if no more children, we failed.
                        final_status = BehaveNodeStatus::Failure;
                        if let Ok(next_child) = child.into_next_sibling() {
                            child = next_child;
                            continue;
                        } else {
                            break;
                        }
                    }
                    BehaveNodeStatus::PendingReset => {
                        final_status = BehaveNodeStatus::Running;
                        break;
                    }
                    // A non-failure state just gets bubbled up to the parent
                    other => {
                        final_status = other;
                        break;
                    }
                }
            }
            n.value().status = Some(final_status);
            final_status
        }
    };
    TickOutcome {
        status,
        loop_restarted,
    }
}

/// Modifed version of ego_tree's tree! macro, to allow merging subtrees:
///
/// let subtree: Tree<Behave> = get_subtree();
/// let t = tree! {
///     Behave::Sequence => {
///         Behave::Wait(2),
///         @ subtree
///     }
/// };
///
/// Also supports appending a list of children from an iterator:
///
/// let children: Vec<Behave> = get_children();
/// let t = tree! {
///     Behave::Sequence => {
///         @[ children ]
///     }
/// };
#[macro_export]
macro_rules! behave {
    // Append a bunch of children from an iterator
    (@ $n:ident { @[ $children:expr ] $(, $($tail:tt)*)? }) => {{
        for child in $children {
            $n.append(child);
        }
        $( behave!(@ $n { $($tail)* }); )?
    }};

    // Append a bunch of trees from an iterator
    (@ $n:ident { ... $children:expr $(, $($tail:tt)*)? }) => {{
        for child in $children {
            $n.append_subtree(child);
        }
        $( behave!(@ $n { $($tail)* }); )?
    }};

    // Use an "@" marker to indicate that the expression is a subtree, to be merged into the tree.
    (@ $n:ident { @ $subtree:expr $(, $($tail:tt)*)? }) => {{
        $n.append_subtree($subtree);
        $( behave!(@ $n { $($tail)* }); )?
    }};

    // Base case: no tokens left, with optional trailing comma.
    (@ $n:ident { $(,)? }) => { };

    // Leaf: last value, with optional trailing comma.
    (@ $n:ident { $value:expr $(,)? }) => {{
        $n.append($value);
    }};

    // Leaf: value with additional siblings.
    (@ $n:ident { $value:expr, $($tail:tt)* }) => {{
        $n.append($value);
        behave!(@ $n { $($tail)* });
    }};

    // Node: last node with children, with optional trailing comma.
    (@ $n:ident { $value:expr => $children:tt $(,)? }) => {{
        let mut node = $n.append($value);
        behave!(@ node $children);
    }};

    // Node: node with children and additional siblings.
    (@ $n:ident { $value:expr => $children:tt, $($tail:tt)* }) => {{
        let mut node = $n.append($value);
        behave!(@ node $children);
        behave!(@ $n { $($tail)* });
    }};

    // Top-level: tree with a root only.
    ($root:expr $(,)?) => { $crate::ego_tree::Tree::new($root) };

    // Top-level: tree with a root and children, with optional trailing comma.
    ($root:expr => $children:tt $(,)?) => {{
        let mut tree = $crate::ego_tree::Tree::new($root);
        {
            // unused in empty sequence or fallback nodes
            #[allow(unused)]
            let mut node = tree.root_mut();
            behave!(@ node $children);
        }
        tree
    }};
}
