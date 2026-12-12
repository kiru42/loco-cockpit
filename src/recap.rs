//! « Récap du soir »: one push to every subscribed browser. Run by the `notify_recap` task (systemd
//! timer at 21:00 Europe/Paris, not enabled by default: see docs/PORTING.md).

use std::path::PathBuf;

use loco_rs::app::AppContext;
use loco_rs::{Error, Result};
use sea_orm::{ConnectionTrait, DbBackend, Statement};

use crate::brain::Push;
use crate::cockpit::Cockpit;
use crate::push::{self, Subscription};
use crate::views;

/// How many browsers turned notifications on.
///
/// # Errors
/// A database failure.
pub async fn subscriptions(ctx: &AppContext) -> Result<i64> {
    let row = ctx
        .db
        .query_one_raw(Statement::from_string(DbBackend::Sqlite, "SELECT COUNT(*) FROM push_subscriptions"))
        .await?;
    Ok(row.and_then(|row| row.try_get_by_index::<i64>(0).ok()).unwrap_or(0))
}

/// The VAPID keys (made on first use).
///
/// # Errors
/// When the keys file cannot be read or written.
pub async fn keys(ctx: &AppContext) -> Result<push::Keys> {
    let file = PathBuf::from(&Cockpit::of(ctx)?.settings.push.keys_file);
    views::blocking(move || push::load_keys(&file)).await?.map_err(|error| Error::string(&error.to_string()))
}

/// Sends one push to every subscription; a subscription the push service says is gone is removed. Returns how many
/// went.
///
/// # Errors
/// Every send failed.
pub async fn send_all(ctx: &AppContext, push: &Push) -> Result<usize> {
    let cockpit = Cockpit::of(ctx)?;
    let keys = keys(ctx).await?;
    let rows = ctx
        .db
        .query_all_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT id, endpoint, p256dh, auth FROM push_subscriptions",
        ))
        .await?;
    let (mut sent, mut failure) = (0, None);
    for row in rows {
        let id: i64 = row.try_get_by_index(0)?;
        let subscription = Subscription {
            endpoint: row.try_get_by_index(1)?,
            p256dh: row.try_get_by_index(2)?,
            auth: row.try_get_by_index(3)?,
        };
        match push::send(&keys, &cockpit.settings.push.subject, &subscription, push, cockpit.now().as_second()).await {
            Ok(()) => sent += 1,
            Err(push::Error::Gone) => {
                tracing::info!(id, "push subscription gone, removed");
                ctx.db
                    .execute_raw(Statement::from_sql_and_values(
                        DbBackend::Sqlite,
                        "DELETE FROM push_subscriptions WHERE id = ?",
                        [id.into()],
                    ))
                    .await?;
            }
            Err(error) => {
                tracing::warn!(id, %error, "push failed");
                failure.get_or_insert(error.to_string());
            }
        }
    }
    match failure {
        Some(error) if sent == 0 => Err(Error::string(&error)),
        _ => Ok(sent),
    }
}

/// Today's recap, sent; nothing to say, or nobody subscribed: nothing sent.
///
/// # Errors
/// The brain cannot be read, or every send failed.
pub async fn send_recap(ctx: &AppContext) -> Result<usize> {
    if subscriptions(ctx).await? == 0 {
        return Ok(0);
    }
    let cockpit = Cockpit::of(ctx)?;
    let today = cockpit.today();
    let reader = cockpit.brain();
    let Some(push) = views::blocking(move || reader.recap(today)).await?.map_err(|e| Error::string(&e.to_string()))?
    else {
        return Ok(0);
    };
    send_all(ctx, &push).await
}
