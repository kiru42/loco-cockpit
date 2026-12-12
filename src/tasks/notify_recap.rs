use loco_rs::prelude::*;

use crate::recap;

/// `cockpit-loco task notify_recap`: the evening recap push.
pub struct NotifyRecap;

#[async_trait]
impl Task for NotifyRecap {
    fn task(&self) -> TaskInfo {
        TaskInfo { name: "notify_recap".to_string(), detail: "Send the evening recap push".to_string() }
    }

    async fn run(&self, ctx: &AppContext, _vars: &task::Vars) -> Result<()> {
        let sent = recap::send_recap(ctx).await?;
        println!("recap sent to {sent} subscription(s)");
        Ok(())
    }
}
