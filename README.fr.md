# loco-cockpit

Portage **expérimental** d'un cockpit de productivité personnel (une interface web sur un « second brain » Markdown
versionné dans git) vers [Loco](https://loco.rs) 1.4 (« Rails pour Rust » : Axum 0.8 + SeaORM 2 + Tera 2), Rust 1.99+,
SQLite, formulaires HTML rendus côté serveur et un petit `app.js` (pas de build frontend).

Il a été écrit pour comparer des frameworks sur une vraie application, non triviale : la même application a été
portée, fonction pour fonction, vers Laravel for Go, Laravel for Rust, Phoenix LiveView et Loco. L'application
d'origine reste en TypeScript.

> ⚠️ **Non maintenu. Aucune garantie. Pas fait pour la production en l'état.** Publié comme référence pour la
> comparaison. Les issues et PR ne seront probablement pas traitées.

English version: [README.md](README.md).

## Fonctions

- **Todos** lues dans les `Roadmap.md` d'un « second brain » Markdown (arborescence PARA : `areas/`, `projects/`,
  `resources/`, `archives/`) : en retard / aujourd'hui / à venir, ajouter, modifier, cocher, reporter — chaque écriture
  est **un commit git** dans la copie du brain, avec **Annuler** (revert de ce commit). Simple POST → redirection → GET,
  sans JavaScript obligatoire.
- Planificateur **Aujourd'hui / Semaine** avec capacité par jour, **routines** (`[every:: …]`) avec journal et séries.
- Navigation dans le **brain** : arborescence, lecteur de notes Markdown (pulldown-cmark, HTML brut retiré), recherche,
  carte des liens.
- **Demander au brain** (optionnel : éteint sans fichier de clé d'API ; plafond mensuel et limite horaire).
- Objectifs, récompenses (points), favoris, listes, revue hebdomadaire.
- Web push (VAPID), FR/EN (traduction côté serveur de la page rendue), palettes en CSS, PWA installable avec vue hors
  ligne et file de coches hors ligne.
- Page WhatsApp derrière un trait `WhatsAppClient` avec un **faux client en mémoire seulement**
  (`WHATSAPP_CLIENT=fake`, en test et en développement). Aucun vrai client WhatsApp, aucun appairage.
- Auth : JWT Cloudflare Access vérifié **dans l'app** (couche Axum la plus externe, fail closed) ; contournement de dev
  seulement avec `LOCO_ENV=development` sur `127.0.0.1`. Le `forgery_protection` de Loco refuse les formulaires cross-site.
- Les clés de l'équipe Access factice des tests sont générées au lancement des tests (aucune clé privée dans le dépôt).

## Lancer en local avec le brain de démo

Prérequis : Rust 1.99+ (édition 2024), un compilateur C, git, Python 3 (générateur du brain de démo).

```sh
cargo test                               # tests run on the tiny fixture brain in tests/fixtures/brain
python3 demo/gen_brain.py demo-brain     # a FICTIONAL brain: 16 areas/projects, ~400 todos, ~300 notes (git repo)
LOCO_ENV=development ACCESS_DEV_BYPASS=true BRAIN_PATH=demo-brain cargo run -- start   # http://127.0.0.1:4386
```

`BRAIN_PATH` doit pointer vers une **copie** de brain : l'application y commite (sans jamais pousser). Le brain de démo
est entièrement fictif. Les dossiers privés (`areas/family`, `areas/kids`, `areas/finance`, `projects/legal`,
`resources/identity`) sont masqués sauf avec `BRAIN_SHOW_PRIVATE=true`. Pour mesurer, utiliser le build release : le
build debug est plusieurs fois plus lent.

## Production

Cet export ne contient pas le script de déploiement ni les unités systemd privés (ils décrivent un serveur précis).
Construire avec `cargo build --release` et lancer `cockpit-loco start` depuis un dossier qui contient `config/` et
`assets/`, avec `LOCO_ENV=production`, `DATABASE_URL`, `BRAIN_PATH`, `ACCESS_TEAM_DOMAIN`, `ACCESS_AUD`,
`ACCESS_ALLOWED_EMAILS` (voir `config/production.yaml`).

Sans `ACCESS_TEAM_DOMAIN` (https) + `ACCESS_AUD`, l'application refuse de démarrer en production.

## Benchmarks

La même application a été portée et mesurée quatre fois, dans la même session, avec le même protocole (dépôts frères : [Laravel Go](https://github.com/kiru42/laravel-go-cockpit), [Laravel Rust](https://github.com/kiru42/laravel-rust-cockpit), [Phoenix](https://github.com/kiru42/phoenix-liveview-cockpit)). `bench/` contient les scripts et les résultats bruts de **ce** portage ; le tableau ci-dessous reprend les médianes des quatre (VPS partagé de 6 vCPU, application limitée à 2 CPU, brain fictif identique ; méthode et min–max dans `bench/results/summary.json` de chaque dépôt).

| Mesure | [Laravel Go](https://github.com/kiru42/laravel-go-cockpit) | [Laravel Rust](https://github.com/kiru42/laravel-rust-cockpit) | [Phoenix](https://github.com/kiru42/phoenix-liveview-cockpit) | [Loco](https://github.com/kiru42/loco-cockpit) |
|---|---|---|---|---|
| Tâches (HTML), req/s à 16 connexions | 43 | 66 | 6 | 86 |
| Tâches (HTML), p95 à 16 connexions (ms) | 913 | 527 | 3 085 | 295 |
| Dossiers, req/s à 16 connexions | 51 | 95 | 15 | 226 |
| Mémoire au repos après démarrage, RSS (Mo) | 31,6 | 33,9 | 218,7 | 20,3 |
| Pic de mémoire sous charge, RSS (Mo) | 108,6 | 409,6 | 477,3 | 125,4 |
| Démarrage jusqu'au premier 200 (ms) | 88 | 37 | 3 948 | 51 |
| Build release à froid (s) | 191 | 748 | 130 | 518 |
| Build de dev après une modif (s) | 12,4 | 8,9 | 3,8 | 8,8 |
| Suite de tests (s) | 25,0 | 16,0 | 22,8 | 18,3 |
| Artefact livré (Mo) | 46,1 | 48,5 | 91,9 | 30,6 |
| CI GitHub Actions, médiane (s) | 59 | 102 | 30 | 59 |

## Licence

MIT © 2026 Kiruban Premkumar — voir [LICENSE](LICENSE). Le squelette de l'application vient du starter Loco
(`loco new`), Apache-2.0 — voir [LICENSE-LOCO](LICENSE-LOCO).
