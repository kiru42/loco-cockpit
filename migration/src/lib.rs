#![allow(elided_lifetimes_in_paths)]
#![allow(clippy::wildcard_imports)]
pub use sea_orm_migration::prelude::*;

mod m20261208_000001_ask_events;
mod m20261208_000002_push_subscriptions;

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20261208_000001_ask_events::Migration),
            Box::new(m20261208_000002_push_subscriptions::Migration),
            // inject-above (do not remove this comment)
        ]
    }
}
