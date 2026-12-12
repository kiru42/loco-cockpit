use std::path::Path;

use async_trait::async_trait;
use std::sync::Arc;

use loco_rs::{
    Error, Result,
    app::{AppContext, Hooks, Initializer},
    bgworker::Queue,
    boot::{BootResult, StartMode, create_app},
    config::Config,
    controller::AppRoutes,
    environment::Environment,
    task::Tasks,
};
use migration::Migrator;

use crate::access::{self, Verifier};
use crate::cockpit::Cockpit;
use crate::gate::{self, Gate};
use crate::settings::Settings;
use crate::{controllers, initializers};

pub struct App;

#[async_trait]
impl Hooks for App {
    fn app_name() -> &'static str {
        env!("CARGO_CRATE_NAME")
    }

    fn app_version() -> String {
        option_env!("COCKPIT_VERSION").unwrap_or("dev").to_owned()
    }

    async fn boot(mode: StartMode, environment: &Environment, config: Config) -> Result<BootResult> {
        create_app::<Self, Migrator>(mode, environment, config).await
    }

    async fn initializers(_ctx: &AppContext) -> Result<Vec<Box<dyn Initializer>>> {
        Ok(vec![Box::new(initializers::view_engine::ViewEngineInitializer)])
    }

    async fn after_context(ctx: AppContext) -> Result<AppContext> {
        let settings = Settings::from_config(ctx.config.settings.as_ref()).map_err(|e| Error::string(&e))?;
        let testing = ctx.environment == Environment::Test;
        let fake_whatsapp =
            settings.whatsapp == "fake" && matches!(ctx.environment, Environment::Test | Environment::Development);
        let mut cockpit = Cockpit::new(settings, testing).map_err(|e| Error::string(&e))?;
        if fake_whatsapp {
            cockpit = cockpit.with_fake_whatsapp();
        }
        ctx.shared_store.insert(Arc::new(cockpit));
        Ok(ctx)
    }

    async fn after_routes(router: axum::Router, ctx: &AppContext) -> Result<axum::Router> {
        let settings = &Cockpit::of(ctx)?.settings;
        let mode = access::resolve(&ctx.environment, &ctx.config.server.binding, &settings.access)
            .map_err(|e| Error::string(&format!("refusing to start: {e}")))?;
        if settings.hosts.is_empty() {
            return Err(Error::string("refusing to start: settings.hosts is empty"));
        }
        let gate = Arc::new(Gate {
            verifier: Verifier::new(mode),
            hosts: settings.hosts.iter().map(|host| host.to_ascii_lowercase()).collect(),
            version: Self::app_version(),
        });
        Ok(router.layer(axum::middleware::from_fn_with_state(gate, gate::layer)))
    }

    fn routes(_ctx: &AppContext) -> AppRoutes {
        AppRoutes::empty()
            .add_route(controllers::todos::routes())
            .add_route(controllers::folders::routes())
            .add_route(controllers::notes::routes())
            .add_route(controllers::undos::routes())
            .add_route(controllers::routines::routes())
            .add_route(controllers::planner::routes())
            .add_route(controllers::brain_view::routes())
            .add_route(controllers::asks::routes())
            .add_route(controllers::rewards::routes())
            .add_route(controllers::bookmarks::routes())
            .add_route(controllers::settings::routes())
            .add_route(controllers::whatsapp::routes())
    }

    async fn connect_workers(_ctx: &AppContext, _queue: &Queue) -> Result<()> {
        Ok(())
    }

    fn register_tasks(tasks: &mut Tasks) {
        tasks.register(crate::tasks::notify_recap::NotifyRecap);
    }

    async fn truncate(_ctx: &AppContext) -> Result<()> {
        Ok(())
    }

    async fn seed(_ctx: &AppContext, _base: &Path) -> Result<()> {
        Ok(())
    }
}
