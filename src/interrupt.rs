//! The [`BehaveInterrupt`] component, which interrupts a spawned task when a trigger succeeds.
use crate::behave_trigger::{DynamicTrigger, DynamicTriggerCommand};
use crate::plugin::TickCtx;
use crate::prelude::*;
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;

/// Will interrupt and report success if any trigger reports success
#[derive(Component, Debug, Clone, Default)]
pub struct BehaveInterrupt {
    triggers: Vec<InterruptTrigger>,
}

#[derive(Debug, Clone)]
struct InterruptTrigger {
    dynamic_trigger: DynamicTrigger,
    inverted: bool,
    name: &'static str,
}

impl BehaveInterrupt {
    /// Creates a new BehaveInterrupt which will check the given trigger every frame.
    /// If the trigger reports success, the interrupted node will report success and be interrupted.
    /// If the trigger reports failure nothing happens.
    pub fn by<T: Clone + Send + Sync + 'static>(trigger: T) -> Self {
        let mut interrupt = Self::default();
        interrupt.add_trigger(trigger, false);
        interrupt
    }

    /// Creates a new BehaveInterrupt which will check the given trigger with inverted result every frame.
    /// If the trigger reports success, the interrupted node will report success and be interrupted.
    /// If the trigger reports failure nothing happens.
    pub fn by_not<T: Clone + Send + Sync + 'static>(trigger: T) -> Self {
        let mut interrupt = Self::default();
        interrupt.add_trigger(trigger, true);
        interrupt
    }

    /// Adds another trigger to check. If any trigger reports success, the interrupted node will report success.
    pub fn or<T: Clone + Send + Sync + 'static>(mut self, trigger: T) -> Self {
        self.add_trigger(trigger, false);
        self
    }

    /// Adds another trigger to check with inverted result. If the trigger reports failure (inverted to success), the interrupted node will report success.
    pub fn or_not<T: Clone + Send + Sync + 'static>(mut self, trigger: T) -> Self {
        self.add_trigger(trigger, true);
        self
    }

    fn add_trigger<T>(&mut self, trigger: T, inverted: bool)
    where
        T: Clone + Send + Sync + 'static,
    {
        let name = std::any::type_name::<T>()
            .rsplit("::")
            .next()
            .unwrap_or("Unknown");
        self.triggers.push(InterruptTrigger {
            dynamic_trigger: DynamicTrigger::new(trigger),
            inverted,
            name,
        });
    }
}

#[derive(Resource, Default)]
pub(crate) struct InterruptState {
    /// Maps temp entities to their original contexts for cleanup, inversion flag, and trigger name
    pending_interrupts: HashMap<Entity, InterruptContext>,
    /// Entities that have been processed
    processed_this_frame: HashSet<Entity>,
}

struct InterruptContext {
    ctx: BehaveCtx,
    inverted: bool,
    name: &'static str,
}

/// An answer to an interrupt trigger, taken from [`InterruptState`].
pub(crate) struct InterruptResponse {
    /// The temporary entity the interrupt trigger was sent for, to despawn now it is answered.
    pub(crate) temp_entity: Entity,
    /// The context of the task the interrupt is watching.
    pub(crate) task_ctx: BehaveCtx,
    /// Whether the answer, after any inversion, means the task should be interrupted.
    pub(crate) should_interrupt: bool,
    /// The name of the interrupt trigger's type, for logging.
    pub(crate) name: &'static str,
    /// Whether the interrupt trigger's result is inverted.
    pub(crate) inverted: bool,
}

impl InterruptState {
    /// Are any interrupt triggers awaiting an answer?
    pub(crate) fn has_pending(&self) -> bool {
        !self.pending_interrupts.is_empty()
    }

    /// Takes the pending interrupt that `report` answers, or returns None if `report` is not
    /// for an interrupt trigger.
    pub(crate) fn take_response(
        &mut self,
        report: &BehaveStatusReport,
    ) -> Option<InterruptResponse> {
        let temp_entity = report.ctx().behave_entity();
        let InterruptContext {
            ctx,
            inverted,
            name,
        } = self.pending_interrupts.remove(&temp_entity)?;
        let trigger_succeeded = matches!(report, BehaveStatusReport::Success(_));
        Some(InterruptResponse {
            temp_entity,
            task_ctx: ctx,
            should_interrupt: trigger_succeeded != inverted,
            name,
            inverted,
        })
    }
}

pub(crate) fn tick_interrupt_components(
    q: Query<(Entity, &BehaveInterrupt, &BehaveCtx)>,
    mut interrupt_state: ResMut<InterruptState>,
    mut commands: Commands,
) {
    // Despawn any leftover temp entities from previous frames that never got a response
    for (temp_entity, _) in interrupt_state.pending_interrupts.drain() {
        commands.entity(temp_entity).try_despawn();
    }
    interrupt_state.processed_this_frame.clear();

    for (entity, interrupt, ctx) in q.iter() {
        if interrupt_state.processed_this_frame.insert(entity) {
            for InterruptTrigger {
                dynamic_trigger,
                inverted,
                name,
            } in &interrupt.triggers
            {
                let temp_entity = commands.spawn_empty().id();

                interrupt_state.pending_interrupts.insert(
                    temp_entity,
                    InterruptContext {
                        ctx: *ctx,
                        inverted: *inverted,
                        name,
                    },
                );

                let tick_ctx = TickCtx::new(temp_entity, ctx.target_entity(), 0.0)
                    .with_optional_sup_entity(ctx.supervisor_entity());
                let interrupt_ctx = BehaveCtx::new_for_trigger(ctx.task_node(), &tick_ctx);

                commands.dyn_trigger(dynamic_trigger.clone(), interrupt_ctx);
            }
        }
    }
}
