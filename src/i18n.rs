//! FR/EN: French is the key, English the translation (the TS cockpit's `t()`), applied to the rendered page:
//! every text node and the `aria-label`, `placeholder`, `title` attributes that match the dictionary
//! (`assets/i18n/en.json`) or a pattern for the strings the server composes. Brain content (todo texts, note titles) is
//! left as written.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::{Captures, Regex};

static EN: LazyLock<HashMap<String, String>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../assets/i18n/en.json")).unwrap_or_default());

const DAYS: [(&str, &str); 7] = [
    ("lundi", "Mondays"),
    ("mardi", "Tuesdays"),
    ("mercredi", "Wednesdays"),
    ("jeudi", "Thursdays"),
    ("vendredi", "Fridays"),
    ("samedi", "Saturdays"),
    ("dimanche", "Sundays"),
];
const DOW: [(&str, &str); 7] =
    [("lun", "Mon"), ("mar", "Tue"), ("mer", "Wed"), ("jeu", "Thu"), ("ven", "Fri"), ("sam", "Sat"), ("dim", "Sun")];
const MONTHS: [(&str, &str); 12] = [
    ("janv.", "Jan"),
    ("févr.", "Feb"),
    ("mars", "Mar"),
    ("avr.", "Apr"),
    ("mai", "May"),
    ("juin", "Jun"),
    ("juil.", "Jul"),
    ("août", "Aug"),
    ("sept.", "Sep"),
    ("oct.", "Oct"),
    ("nov.", "Nov"),
    ("déc.", "Dec"),
];
const LONG_DAYS: [(&str, &str); 7] = [
    ("lundi", "Monday"),
    ("mardi", "Tuesday"),
    ("mercredi", "Wednesday"),
    ("jeudi", "Thursday"),
    ("vendredi", "Friday"),
    ("samedi", "Saturday"),
    ("dimanche", "Sunday"),
];
const LONG_MONTHS: [(&str, &str); 12] = [
    ("janvier", "January"),
    ("février", "February"),
    ("mars", "March"),
    ("avril", "April"),
    ("mai", "May"),
    ("juin", "June"),
    ("juillet", "July"),
    ("août", "August"),
    ("septembre", "September"),
    ("octobre", "October"),
    ("novembre", "November"),
    ("décembre", "December"),
];

fn lookup(table: &[(&str, &'static str)], key: &str) -> String {
    table.iter().find(|(fr, _)| *fr == key).map_or(key, |(_, en)| en).to_owned()
}

type Render = fn(&Captures) -> String;
type Rule = (Regex, Render);

static PATTERNS: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    let rules: Vec<(&str, Render)> = vec![
        (r"^(.+) prévues$", |m| format!("{} planned", &m[1])),
        (r"^(.+) en retard$", |m| format!("{} late", &m[1])),
        (r"^(.+) d'agenda$", |m| format!("{} of calendar", &m[1])),
        (r"^(.+) libres$", |m| format!("{} free", &m[1])),
        (r"^reste (.+)$", |m| format!("{} left", &m[1])),
        (r"^dépasse de (.+)$", |m| format!("{} over", &m[1])),
        (r"^au-delà du temps libre$", |_| "beyond the free time".into()),
        (r"^(\d+)×/semaine$", |m| format!("{}×/week", &m[1])),
        (r"^tous les (\d+) jours$", |m| format!("every {} days", &m[1])),
        (r"^le (lundi|mardi|mercredi|jeudi|vendredi|samedi|dimanche)$", |m| format!("on {}", lookup(&DAYS, &m[1]))),
        (r"^((?:lun|mar|mer|jeu|ven|sam|dim)(?:, (?:lun|mar|mer|jeu|ven|sam|dim))+)$", |m| {
            m[1].split(", ").map(|d| lookup(&DOW, d)).collect::<Vec<_>>().join(", ")
        }),
        (r"^(lun|mar|mer|jeu|ven|sam|dim)\. (\d{1,2})$", |m| format!("{} {}", lookup(&DOW, &m[1]), &m[2])),
        (r"^échéance dans (\d+) j$", |m| format!("due in {} d", &m[1])),
        (r"^(\d{1,2}) (janv\.|févr\.|mars|avr\.|mai|juin|juil\.|août|sept\.|oct\.|nov\.|déc\.)( \d{4})?$", |m| {
            format!("{} {}{}", &m[1], lookup(&MONTHS, &m[2]), m.get(3).map_or("", |y| y.as_str()))
        }),
        (r"^(janv\.|févr\.|mars|avr\.|mai|juin|juil\.|août|sept\.|oct\.|nov\.|déc\.) (\d{4})$", |m| {
            format!("{} {}", lookup(&MONTHS, &m[1]), &m[2])
        }),
        (r"^(lundi|mardi|mercredi|jeudi|vendredi|samedi|dimanche) (\d{1,2}) (\p{L}+)$", |m| {
            format!("{} {} {}", lookup(&LONG_DAYS, &m[1]), &m[2], lookup(&LONG_MONTHS, &m[3]))
        }),
        (r"^T([1-4]) (\d{4})$", |m| format!("Q{} {}", &m[1], &m[2])),
        // #33: the page headers of the TS cockpit's look
        (r"^(Lundi|Mardi|Mercredi|Jeudi|Vendredi|Samedi|Dimanche) (\d{1,2}) (\p{L}+)$", |m| {
            format!("{} {} {}", lookup(&LONG_DAYS, &m[1].to_lowercase()), &m[2], lookup(&LONG_MONTHS, &m[3]))
        }),
        (r"^(janvier|février|mars|avril|mai|juin|juillet|août|septembre|octobre|novembre|décembre) (\d{4})$", |m| {
            format!("{} {}", lookup(&LONG_MONTHS, &m[1]), &m[2])
        }),
        (r"^(?:Semaine du|Du) (\d{1,2}) au (\d{1,2}) (\S+)$", |m| {
            format!("{}–{} {}", &m[1], &m[2], lookup(&MONTHS, &m[3]))
        }),
        (r"^(?:Semaine du|Du) (\d{1,2}) (\S+) au (\d{1,2}) (\S+)$", |m| {
            format!("{} {} – {} {}", &m[1], lookup(&MONTHS, &m[2]), &m[3], lookup(&MONTHS, &m[4]))
        }),
        (r"^(.+) prévues sur (.+) de temps libre$", |m| format!("{} planned of {} free time", &m[1], &m[2])),
        (r"^(\d+) todos? à planifier$", |m| format!("{} todo{} to plan", &m[1], if &m[1] == "1" { "" } else { "s" })),
        (r"^(\d+) objectifs?$", |m| format!("{} goal{}", &m[1], if &m[1] == "1" { "" } else { "s" })),
        (r"^(\d+) en avance$", |m| format!("{} ahead", &m[1])),
        (r"^Prochaine tâche : (.+) — pourquoi : (.+)$", |m| format!("Next task: {} — why: {}", &m[1], tr(&m[2]))),
        (r"^Prochaine tâche : (.+)$", |m| format!("Next task: {}", &m[1])),
        (r"^(Projet|Domaine|Ressource|Archive|Note) · note$", |m| {
            let kind = match &m[1] {
                "Projet" => "Project",
                "Domaine" => "Area",
                "Ressource" => "Resource",
                "Archive" => "Archive",
                _ => "Note",
            };
            format!("{kind} · note")
        }),
        (r"^En retard sur le plan \((\d+) attendus\)$", |m| format!("Behind plan ({} expected)", &m[1])),
        (r"^Fait : (.+)$", |m| format!("Done: {}", &m[1])),
        (r"^Ajoutée : (.+)$", |m| format!("Added: {}", &m[1])),
        (r"^Modifiée : (.+)$", |m| format!("Edited: {}", &m[1])),
        (r"^Reportée au (.+?) : (.+)$", |m| format!("Moved to {}: {}", tr(&m[1]), &m[2])),
        (r"^Validée : (.+)$", |m| format!("Checked in: {}", &m[1])),
        (r"^Plus validée aujourd'hui : (.+)$", |m| format!("No longer checked in today: {}", &m[1])),
        (r"^Liste mise à jour : (.+)$", |m| format!("List updated: {}", &m[1])),
        (r"^Échangé : (.+)$", |m| format!("Redeemed: {}", &m[1])),
        (r"^moment de la journée illisible : (.+)$", |m| format!("unreadable time of day: {}", &m[1])),
        (r"^objectif inconnu : (.+)$", |m| format!("unknown goal: {}", &m[1])),
        (r"^Favoris mis à jour : (.+)$", |m| format!("Bookmarks updated: {}", &m[1])),
        (r"^Tu as déjà posé (\d+) questions dans l'heure : réessaie un peu plus tard\.$", |m| {
            format!("You already asked {} questions this hour: try again a bit later.", &m[1])
        }),
        (r"^Pas touchée depuis (\d+) jours$", |m| format!("Untouched for {} days", &m[1])),
        (r"^(\d+) todos?$", |m| format!("{} todo{}", &m[1], if &m[1] == "1" { "" } else { "s" })),
        (r"^Pourquoi : (.+)$", |m| format!("Why: {}", tr(&m[1]))),
        (
            r"^Au plus (\d+) questions par heure · dépensé ce mois : (.+) sur (.+)\. Rien n'est écrit dans le brain\.$",
            |m| {
                format!(
                    "At most {} questions an hour · spent this month: {} of {}. Nothing is written to the brain.",
                    &m[1], &m[2], &m[3]
                )
            },
        ),
        (r"^(.+) › (.+)$", |m| format!("{} › {}", tr(&m[1]), tr(&m[2]))),
        (r"^(.+) → (.+)$", |m| format!("{} → {}", tr(&m[1]), tr(&m[2]))),
        (r"^Routines : (.+)$", |m| format!("Routines: {}", &m[1])),
        (r"^(\d+) liens? cassés?$", |m| format!("{} broken link{}", &m[1], if &m[1] == "1" { "" } else { "s" })),
        (
            r"^(Retirer la validation|Valider|Échanger|Cocher|Décocher|Mettre en haut|Épingler|Désépingler) : (.+)$",
            |m| {
                let verb = match &m[1] {
                    "Retirer la validation" => "Uncheck",
                    "Valider" => "Check in",
                    "Échanger" => "Redeem",
                    "Cocher" => "Tick",
                    "Décocher" => "Untick",
                    "Épingler" => "Pin",
                    "Désépingler" => "Unpin",
                    _ => "Move to top",
                };
                format!("{verb}: {}", &m[2])
            },
        ),
    ];
    rules.into_iter().filter_map(|(re, to)| Some((Regex::new(re).ok()?, to))).collect()
});

/// The English of a French string: dictionary, then patterns, then the parts of a « · » / « — » phrase.
pub fn tr(text: &str) -> String {
    let key = text.replace('’', "'");
    if let Some(en) = EN.get(&key) {
        return en.clone();
    }
    for (re, to) in PATTERNS.iter() {
        if let Some(m) = re.captures(&key) {
            return to(&m);
        }
    }
    if key.contains(" · ") || key.contains(" — ") {
        return key
            .split(" — ")
            .map(|half| half.split(" · ").map(tr).collect::<Vec<_>>().join(" · "))
            .collect::<Vec<_>>()
            .join(" — ");
    }
    text.to_owned()
}

static TEXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r">([^<>]+)<").expect("text regex"));
static ATTRS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#" (aria-label|placeholder|title)="([^"]*)""#).expect("attribute regex"));

fn unescape(text: &str) -> String {
    text.replace("&#39;", "'").replace("&#x27;", "'").replace("&quot;", "\"").replace("&amp;", "&")
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('"', "&quot;").replace('\'', "&#39;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Translates a text node, keeping its surrounding white space; unchanged when nothing matches.
fn node(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return raw.to_owned();
    }
    let plain = unescape(trimmed);
    let en = tr(&plain);
    if en == plain {
        return raw.to_owned();
    }
    let start = raw.len() - raw.trim_start().len();
    let end = raw.trim_end().len();
    format!("{}{}{}", &raw[..start], escape(&en), &raw[end..])
}

/// The page in English: text nodes (outside `<script>` and `<style>`) and readable attributes.
pub fn english(html: &str) -> String {
    let html = html.replacen("<html lang=\"fr\"", "<html lang=\"en\"", 1);
    let html = TEXT.replace_all(&html, |m: &Captures| format!(">{}<", node(&m[1])));
    ATTRS.replace_all(&html, |m: &Captures| format!(" {}=\"{}\"", &m[1], node(&m[2]))).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dictionary_and_the_patterns() {
        assert_eq!(tr("Aujourd’hui"), "Today");
        assert_eq!(
            tr("1h prévues · 30 min en retard · 6h libres · reste 4h30"),
            "1h planned · 30 min late · 6h free · 4h30 left"
        );
        assert_eq!(tr("12 déc."), "12 Dec");
        assert_eq!(tr("T1 2027"), "Q1 2027");
        assert_eq!(tr("lundi 7 décembre"), "Monday 7 December");
        assert_eq!(tr("lundi 7 décembre → dimanche 13 décembre"), "Monday 7 December → Sunday 13 December");
        assert_eq!(tr("Valider : Méditation"), "Check in: Méditation");
        assert_eq!(tr("0 lien cassé"), "0 broken links");
        assert_eq!(tr("Une todo du brain"), "Une todo du brain", "brain content stays as written");
        assert_eq!(tr("Mardi 8 décembre"), "Tuesday 8 December");
        assert_eq!(tr("Semaine du 7 au 13 déc."), "7–13 Dec");
        assert_eq!(tr("4h40 prévues · 4 todos à planifier"), "4h40 planned · 4 todos to plan");
        assert_eq!(tr("1h25 prévues sur 2h30 de temps libre"), "1h25 planned of 2h30 free time");
    }

    #[test]
    fn a_page_is_translated_without_touching_values() {
        let page = r#"<html lang="fr"><b>2</b> en retard<input value="Aujourd'hui" placeholder="Texte"><p>Write the report</p>"#;
        let en = english(page);
        assert!(en.starts_with(r#"<html lang="en""#));
        assert!(en.contains("late<input"));
        assert!(en.contains(r#"value="Aujourd'hui""#));
        assert!(en.contains(r#"placeholder="Text""#));
        assert!(en.contains("Write the report"));
    }
}
