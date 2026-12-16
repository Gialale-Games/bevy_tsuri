//! Cloneable dynamic bundles.
//!
//! use DynamicBundel::new() to create a dynamic bundle that can be used by dyn_spawn or dyn_insert.
//!
//! This is a based on https://crates.io/crates/bevy_dynamic_bundle
//! updated for latest bevy, and with some bevy_behave specific changes.
use bevy::ecs::system::{EntityCommand, EntityCommands};
use bevy::prelude::{Bundle, Commands, EntityWorldMut};

use std::sync::Arc;

use crate::ctx::BehaveCtx;

/// What you need to create, insert and spawn dynamic bundles.
pub mod prelude {
    pub use super::{DynamicBundel, DynamicInsert};
}

type BundleFn = dyn Fn(&mut EntityWorldMut, Option<BehaveCtx>) + Send + Sync + 'static;

impl EntityCommand for DynamicSpawnWrapper {
    type Out = ();
    fn apply(self, mut entity: EntityWorldMut) {
        (self.bundel_fn)(&mut entity, self.ctx);
    }
}

/// A dynamic bundle of components that can be inserted using `dyn_insert` or `dyn_spawn`.
///
/// Cloning is cheap (a reference count bump): the wrapped bundle is only cloned when it is
/// inserted.
#[derive(Clone)]
pub struct DynamicBundel {
    bundle_fn: Arc<BundleFn>,
}
impl std::fmt::Debug for DynamicBundel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DynamicBundle")
    }
}

impl DynamicBundel {
    /// Create a DynamicBundel from a normal bevy Bundle by moving into a closure
    pub fn new<T: Bundle + Clone>(bundle: T) -> DynamicBundel {
        DynamicBundel {
            // we insert the BehaveCtx at the same time as the bundle, so that observers of
            // `Add<BehaveCtx>` see the bundle components on the entity already.
            bundle_fn: Arc::new(move |entity: &mut EntityWorldMut, ctx: Option<BehaveCtx>| {
                if let Some(ctx) = ctx {
                    entity.insert((ctx, bundle.clone()));
                } else {
                    entity.insert(bundle.clone());
                }
            }),
        }
    }
}

impl<T: Bundle + Clone> From<T> for DynamicBundel {
    fn from(bundle: T) -> Self {
        DynamicBundel::new(bundle)
    }
}

/// Trait extension to add dyn_insert to EntityCommands
#[allow(dead_code)]
pub trait DynamicInsert<'a> {
    /// Inserts a dynamic bundle of components into the entity.
    fn dyn_insert(
        &mut self,
        dyn_bundel: DynamicBundel,
        ctx: Option<BehaveCtx>,
    ) -> &mut EntityCommands<'a>;
}

impl<'a> DynamicInsert<'a> for EntityCommands<'a> {
    fn dyn_insert(
        &mut self,
        dyn_bundel: DynamicBundel,
        ctx: Option<BehaveCtx>,
    ) -> &mut EntityCommands<'a> {
        self.queue(DynamicSpawnWrapper {
            bundel_fn: dyn_bundel.bundle_fn,
            ctx,
        });
        self
    }
}

struct DynamicSpawnWrapper {
    bundel_fn: Arc<BundleFn>,
    ctx: Option<BehaveCtx>,
}

/// Trait extension to add dyn_spawn to Commands
#[allow(dead_code)]
pub trait DynamicSpawn {
    /// Spawns an entity with the provided dynamic bundle.
    fn dyn_spawn(
        &mut self,
        dyn_bundel: DynamicBundel,
        ctx: Option<BehaveCtx>,
    ) -> EntityCommands<'_>;
}

// Implementation for Commands
impl DynamicSpawn for Commands<'_, '_> {
    fn dyn_spawn(
        &mut self,
        dyn_bundel: DynamicBundel,
        ctx: Option<BehaveCtx>,
    ) -> EntityCommands<'_> {
        let mut entity_commands = self.spawn(());
        entity_commands.dyn_insert(dyn_bundel, ctx);
        entity_commands
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::prelude::*;

    #[test]
    fn simple_dyn_bundle_test() {
        #[derive(Component, Clone)]
        struct ComponentA(i32);

        App::new()
            .add_systems(Startup, (setup, query).chain())
            .run();

        fn setup(mut commands: Commands) {
            let dyn_bundle = DynamicBundel::new(ComponentA(2));

            //commands.spawn(()).dyn_insert(dyn_bundle.clone());
            commands.dyn_spawn(dyn_bundle, None);
        }

        fn query(components: Query<&ComponentA>) {
            assert_eq!(2, components.single().unwrap().0);
        }
    }

    #[test]
    fn spawner_test() {
        #[derive(Component, Clone)]
        struct Spawner(DynamicBundel);

        #[derive(Component, Clone)]
        struct ComponentA(i32);

        App::new()
            .add_systems(Startup, (setup, spawn, query).chain())
            .run();

        fn setup(mut commands: Commands) {
            let dyn_bundle = DynamicBundel::new(ComponentA(2));

            //commands.spawn(()).dyn_insert(dyn_bundle.clone());
            commands.spawn(Spawner(dyn_bundle));
        }

        fn spawn(mut commands: Commands, spawner_q: Query<&Spawner>) {
            let spawner = spawner_q.single().unwrap();
            commands.dyn_spawn(spawner.0.clone(), None);
        }

        fn query(components: Query<&ComponentA>) {
            assert_eq!(2, components.single().unwrap().0);
        }
    }
}
