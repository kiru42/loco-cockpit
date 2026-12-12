use sea_orm_migration::prelude::*;

/// One row per question let through to an engine: when, and what it cost (micro-dollars). Feeds the hourly limit and
/// the month's cap of « Demander au brain ». No question text is kept.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE TABLE IF NOT EXISTS ask_events (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    at INTEGER NOT NULL,
                    cost_micro INTEGER NOT NULL DEFAULT 0
                );
                CREATE INDEX IF NOT EXISTS ask_events_at ON ask_events (at);",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared("DROP TABLE IF EXISTS ask_events;").await?;
        Ok(())
    }
}
