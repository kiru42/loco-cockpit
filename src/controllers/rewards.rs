//! « Objectifs », « Récompenses » and « Listes »: the brain's goals, points and never-ending lists.

use axum::Form;
use loco_rs::prelude::*;
use serde::Deserialize;
use serde_json::json;

use crate::brain::{self, ListOp};
use crate::cockpit::Cockpit;
use crate::controllers::todos::clip;
use crate::controllers::writes;
use crate::views;

/// Each pillar's goals with their progress and whether they are behind their plan.
#[debug_handler]
async fn goals(
    ViewEngine(v): ViewEngine<TeraView>,
    State(ctx): State<AppContext>,
    page: views::Page,
) -> Result<Response> {
    let cockpit = Cockpit::of(&ctx)?;
    let today = cockpit.today();
    let reader = cockpit.brain();
    let goals = views::blocking(move || reader.goals(today)).await?.map_err(|e| Error::string(&e.to_string()))?;
    let mut pillars: Vec<(String, Vec<brain::Goal>)> = Vec::new();
    for goal in goals {
        match pillars.last_mut() {
            Some((name, goals)) if *name == goal.pillar => goals.push(goal),
            _ => pillars.push((goal.pillar.clone(), vec![goal])),
        }
    }
    let count = |state: &str| pillars.iter().flat_map(|(_, goals)| goals).filter(|goal| goal.state == state).count();
    let total: usize = pillars.iter().map(|(_, goals)| goals.len()).sum();
    let sub = format!(
        "{total} objectif{} · {} en avance · {} en retard",
        if total > 1 { "s" } else { "" },
        count("ahead"),
        count("behind")
    );
    let pillars: Vec<_> = pillars.into_iter().map(|(name, goals)| json!({ "name": name, "goals": goals })).collect();
    let day = crate::controllers::planner::capitalised(&crate::controllers::todos::day_title(today));
    page.render(&v, "rewards/goals.html", "goals", json!({ "pillars": pillars, "day": day, "sub": sub }))
}

/// The balance, Karma, the reward lists' items with their price, the Karma tiers.
#[debug_handler]
async fn rewards(
    ViewEngine(v): ViewEngine<TeraView>,
    State(ctx): State<AppContext>,
    page: views::Page,
) -> Result<Response> {
    let cockpit = Cockpit::of(&ctx)?;
    let today = cockpit.today();
    let reader = cockpit.brain();
    let (wallet, all) = views::blocking(move || Ok::<_, brain::Error>((reader.wallet(today)?, reader.lists()?)))
        .await?
        .map_err(|e| Error::string(&e.to_string()))?;
    let (mut lists, mut tiers) = (Vec::new(), Vec::new());
    for list in all.into_iter().filter(|list| list.rewards) {
        let mut items = Vec::new();
        for item in list.items {
            if let Some(karma) = item.karma {
                tiers.push(json!({ "text": item.text, "karma": karma, "horizon": item.horizon, "list": list.name, "unlocked": item.done }));
            } else if !item.done {
                items.push(item);
            }
        }
        if !items.is_empty() {
            lists.push(json!({ "name": list.name, "file": list.file, "items": items }));
        }
    }
    let balance = wallet.balance;
    page.render(
        &v,
        "rewards/rewards.html",
        "rewards",
        json!({ "wallet": wallet, "balance": balance, "lists": lists, "tiers": tiers }),
    )
}

/// Every never-ending list of the brain.
#[debug_handler]
async fn lists(
    ViewEngine(v): ViewEngine<TeraView>,
    State(ctx): State<AppContext>,
    page: views::Page,
) -> Result<Response> {
    let reader = Cockpit::of(&ctx)?.brain();
    let lists = views::blocking(move || reader.lists()).await?.map_err(|e| Error::string(&e.to_string()))?;
    page.render(&v, "rewards/lists.html", "lists", json!({ "lists": lists }))
}

#[derive(Debug, Deserialize)]
pub struct ListItemForm {
    file: String,
    action: String,
    text: Option<String>,
    n: Option<usize>,
    to: Option<usize>,
    item: Option<String>,
    back: Option<String>,
}

/// Adds, ticks or moves a list item, one commit, with « Annuler ».
#[debug_handler]
async fn change(State(ctx): State<AppContext>, Form(form): Form<ListItemForm>) -> Result<Response> {
    let today = Cockpit::of(&ctx)?.today();
    if !matches!(form.action.as_str(), "add" | "toggle" | "move") {
        return writes::done(Err(brain::Error::BadInput), "", form.back.as_deref());
    }
    let op = ListOp {
        action: form.action,
        text: clip(form.text.as_deref().unwrap_or_default(), 200),
        n: form.n.unwrap_or(0),
        to: form.to.unwrap_or(0),
        item: clip(form.item.as_deref().unwrap_or_default(), 400),
    };
    let what = if op.action == "add" { op.text.clone() } else { op.item.clone() };
    let file = clip(&form.file, 512);
    let outcome = writes::run(&ctx, move |brain| brain.change_list(&file, &op, today)).await?;
    writes::done(outcome, &format!("Liste mise à jour : {what}"), form.back.as_deref())
}

#[derive(Debug, Deserialize)]
pub struct RedemptionForm {
    file: String,
    n: Option<usize>,
    item: String,
    back: Option<String>,
}

/// « Échanger »: ticks the reward and logs its price in the Points Log, one commit, with « Annuler ».
#[debug_handler]
async fn redeem(State(ctx): State<AppContext>, Form(form): Form<RedemptionForm>) -> Result<Response> {
    let today = Cockpit::of(&ctx)?.today();
    let (file, item, n) = (clip(&form.file, 512), clip(&form.item, 400), form.n.unwrap_or(0));
    let outcome = writes::run(&ctx, move |brain| brain.redeem(&file, n, &item, today)).await?;
    let message = match &outcome {
        Ok(redemption) => format!("Échangé : {} (-{} pts)", redemption.text, redemption.price),
        Err(_) => String::new(),
    };
    writes::done(outcome.map(|redemption| redemption.commit), &message, form.back.as_deref())
}

/// « Revue »: the backlog to sort out and the brain lines to fix.
#[debug_handler]
async fn review(
    ViewEngine(v): ViewEngine<TeraView>,
    State(ctx): State<AppContext>,
    page: views::Page,
) -> Result<Response> {
    let cockpit = Cockpit::of(&ctx)?;
    let today = cockpit.today();
    let reader = cockpit.brain();
    let review = views::blocking(move || reader.review(today)).await?.map_err(|e| Error::string(&e.to_string()))?;
    let triage: Vec<_> = review
        .triage
        .items
        .iter()
        .map(|stale| json!({ "card": crate::controllers::todos::cards(std::slice::from_ref(&stale.todo))[0], "days": stale.days }))
        .collect();
    page.render(
        &v,
        "rewards/review.html",
        "review",
        json!({ "triage": triage, "total": review.triage.total, "issues": review.issues, "moves": brain::moves(today) }),
    )
}

pub fn routes() -> Routes {
    Routes::new()
        .add("/rewards/redemptions", post(redeem))
        .add("/review", get(review))
        .add("/goals", get(goals))
        .add("/rewards", get(rewards))
        .add("/lists", get(lists))
        .add("/lists/items", post(change))
}
