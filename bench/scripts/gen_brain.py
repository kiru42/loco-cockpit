#!/usr/bin/env python3
"""Synthetic, fully FICTIONAL second brain for benchmarking both cockpit ports (same file formats as the tests' fixture).

Usage: python3 gen_brain.py <dir> [--today YYYY-MM-DD] [--seed N]
Layout (PARA): 8 areas + 8 projects (16 folders with About.md + Roadmap.md), ~400 todos (dated, undated, routines,
done, sub-tasks), ~300 Markdown notes under resources/ (reference, sources, books) with Markdown and [[wiki]] links,
lists, bookmarks, annual goals, capacity, routine log, points log. Deterministic for a given seed and --today.
The directory becomes a git repository with one commit (the apps commit every write).
"""
import os, random, shutil, subprocess, sys
from datetime import date, timedelta

args = sys.argv[1:]
ROOT = args[0]
TODAY = date.fromisoformat(args[args.index("--today") + 1]) if "--today" in args else date.today()
SEED = int(args[args.index("--seed") + 1]) if "--seed" in args else 42
rnd = random.Random(SEED)
d = lambda n: (TODAY + timedelta(days=n)).isoformat()

shutil.rmtree(ROOT, ignore_errors=True)
def w(rel, body):
    p = os.path.join(ROOT, rel)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "w") as f:
        f.write(body)

AREAS = [("ai", "AI practice", "Pratique IA"), ("blog", "Blog", "Blog"), ("health", "Health", "Santé"), ("home", "Home", "Maison"),
         ("learning", "Learning", "Apprentissage"), ("garden", "Garden", "Jardin"), ("music", "Music", "Musique"),
         ("work-life-balance", "Balance", "Équilibre")]
PROJECTS = [("orchard-app", "Orchard app", "active"), ("kitchen-renovation", "Kitchen renovation", "active"),
            ("marathon-2027", "Marathon 2027", "active"), ("photo-archive", "Photo archive", "active"),
            ("open-source-cli", "Open-source CLI", "active"), ("language-course", "Language course", "paused"),
            ("conference-talk", "Conference talk", "active"), ("board-game", "Board game prototype", "paused")]
GOALS = ["W-1", "W-2", "H-1", "H-2", "H-3", "L-1", "L-2", "B-1"]
VERBS = ["Write", "Review", "Plan", "Fix", "Draft", "Order", "Call", "Book", "Clean", "Test", "Sketch", "Read", "Update",
         "Prepare", "Compare", "Measure", "Publish", "Sort", "Refactor", "Document"]
OBJECTS = ["the landing page", "the budget sheet", "the release notes", "the training plan", "the garden beds", "the slides",
           "the backup script", "the reading notes", "the playlist", "the paint samples", "the API client", "the README",
           "the shopping list", "the photo index", "the conference abstract", "the test suite", "the onboarding guide",
           "the weekly menu", "the bike tyres", "the tool shed"]
EST = ["5m", "10m", "15m", "20m", "30m", "45m", "1h", "1h30", "2h", "3h"]
WHEN = ["morning", "afternoon", "evening", "20:00", "matin", "soir"]
EVERY = ["day", "2d", "weekdays", "mon", "tue", "wed", "thu", "fri", "sat", "3/week", "2/week"]

def todo(i, folder):
    text = f"{rnd.choice(VERBS)} {rnd.choice(OBJECTS)} #{i}"
    attrs = []
    if rnd.random() < .45: attrs.append(f"[goal:: {rnd.choice(GOALS)}]")
    r = rnd.random()
    if r < .55: attrs.append(f"[due:: {d(rnd.randint(-10, 40))}]")
    elif r < .65: attrs.append(f"[due:: {(TODAY.replace(day=1) + timedelta(days=40)).strftime('%Y-%m')}]")
    elif r < .70: attrs.append("[due:: 2027-Q2]")
    if rnd.random() < .7: attrs.append(f"[est:: {rnd.choice(EST)}]")
    if rnd.random() < .12: attrs.append(f"[plan:: {d(rnd.randint(0, 6))}] [slot:: {rnd.choice(['morning', 'afternoon', 'evening'])}]")
    if rnd.random() < .05: attrs.append("[prio:: haute]")
    return text, " ".join(attrs)

routines, n_todos, all_folders = [], 0, []
for kind, items in (("areas", [(s, en, "active") for s, en, _ in AREAS]), ("projects", PROJECTS)):
    for slug, title, status in items:
        folder = f"{kind}/{slug}"
        all_folders.append(folder)
        w(f"{folder}/About.md", f"---\nstatus: {status}\ntype: {kind[:-1]}\nsummary: {title}, a fictional {kind[:-1]} for benchmarks\n---\n\n# {title}\n\n"
          f"A fictional {kind[:-1]} used to benchmark the cockpit ports. See [the guide](../../resources/reference/Guide.md).\n")
        lines = [f"# {title} roadmap", "", "## Now"]
        for _ in range(rnd.randint(18, 26)):
            n_todos += 1
            text, attrs = todo(n_todos, folder)
            if rnd.random() < .15:
                lines.append(f"- [x] {text} {attrs} [done:: {d(-rnd.randint(1, 60))}]".replace("  ", " "))
            else:
                lines.append(f"- [ ] {text} {attrs}".rstrip())
                if rnd.random() < .08:
                    n_todos += 1
                    lines.append(f"  - [ ] Sub-step of #{n_todos - 1} [est:: 15m]")
        lines += ["", "## Routines"]
        for _ in range(rnd.randint(1, 2)):
            n_todos += 1
            rt = f"{rnd.choice(['Stretch', 'Practice scales', 'Water the plants', 'Read 20 pages', 'Inbox zero', 'Walk', 'Journal'])} ({slug} {n_todos})"
            routines.append((folder, rt))
            lines.append(f"- [ ] {rt} [every:: {rnd.choice(EVERY)}] [when:: {rnd.choice(WHEN)}] [est:: {rnd.choice(EST[:5])}] [short:: {rt.split(' (')[0]}]")
        w(f"{folder}/Roadmap.md", "\n".join(lines) + "\n")

for folder, _ in [(f, 0) for f in all_folders]:
    mine = [r for f, r in routines if f == folder]
    if not mine: continue
    log = []
    for n in range(1, 60):
        for r in mine:
            if rnd.random() < .6: log.append(f"- {d(-n)} · {r}")
    w(f"{folder}/Routine Log.md", "# Routine Log\n\n" + "\n".join(log) + "\n")

w("archives/old-blog/About.md", "---\ntype: project\nstatus: done\n---\n\n# Old blog\n")
w("archives/old-blog/Roadmap.md", "- [ ] Archived todo [due:: 2026-01-01]\n")

# ~300 notes
TOPICS = ["habits", "testing", "gardening", "sourdough", "typography", "databases", "caching", "running", "sleep", "music theory",
          "woodwork", "photography", "negotiation", "writing", "type systems", "concurrency", "accessibility", "maps", "budgets", "chess"]
notes = []
for i in range(1, 301):
    topic = rnd.choice(TOPICS)
    if i <= 200: rel = f"resources/reference/{topic.title()} {i:03d}.md"
    elif i <= 260: rel = f"resources/sources/{d(-i)} Talk on {topic} {i:03d}.md"
    else: rel = f"resources/reference/Books/Book - On {topic.title()} {i:03d}.md"
    notes.append(rel)
for i, rel in enumerate(notes):
    topic = rel.split("/")[-1][:-3]
    links = rnd.sample(notes, 3)
    body = [f"---\ndistill: {rnd.randint(0, 3)}\ntype: reference\n---\n", f"# {topic}\n",
            f"Fictional notes about **{topic.lower()}**, written for a benchmark. " * rnd.randint(2, 5), "",
            "## Key ideas", ""] + [f"- Idea {k}: {rnd.choice(VERBS).lower()} {rnd.choice(OBJECTS)} before the deadline." for k in range(rnd.randint(4, 12))] + [
            "", "| Item | Value |", "|---|---|"] + [f"| {rnd.choice(TOPICS)} | {rnd.randint(1, 99)} |" for _ in range(rnd.randint(2, 6))] + [
            "", "See also " + ", ".join(f"[{os.path.basename(l)[:-3]}](/{l.replace(' ', '%20')})" for l in links[:2]) + f" and [[{os.path.basename(links[2])[:-3]}]].",
            "", "```sh\necho 'code block'\n```", ""]
    w(rel, "\n".join(body))
w("resources/reference/Guide.md", "---\ntype: reference\ndistill: 3\n---\n\n# Guide\n\nHow this fictional brain is organised: areas, projects, resources, archives.\n")
w("resources/sources/INDEX.md", "# Sources\n\n| Filed | Source | Kind | Pages updated |\n|---|---|---|---|\n" +
  "\n".join(f"| {n.split('/')[-1][:10]} | [{n.split('/')[-1][:-3]}]({n.split('/')[-1].replace(' ', '%20')}) | talk | Guide |" for n in notes[200:260]) + "\n")

w("resources/lists/Shopping.md", "# Shopping\n\n" + "\n".join(f"- [ ] {x}" for x in ["Milk", "Bread", "Eggs", "Coffee", "Apples", "Rice"]) + "\n")
w("resources/lists/Games.md", "---\nrewards: true\n---\n\n# Games\n\n- [ ] Puzzle game (25€) [karma:: 100] [horizon:: 2027-06]\n- [ ] Board game expansion (40€)\n- [x] Indie game [cost:: 40] [done:: " + d(-5) + "]\n")
w("resources/lists/Points Log.md", f"# Points Log\n\n- {d(-5)} · -40 · Games · Indie game\n")
w("resources/bookmarks/Bookmarks.md", "# Bookmarks\n\n## 0 INBOX\n\n" + "\n".join(f"- [Example link {i}](https://example.com/{i})" for i in range(1, 21)) +
  "\n\n## 3 RESOURCES\n\n### Tech\n\n" + "\n".join(f"- [Doc {i}](https://docs.example.org/{i}) [goal:: W-1]" for i in range(1, 31)) + "\n* [Pinned tool](https://tool.example.org) [pin:: true]\n\n## 4 ARCHIVE\n")
w("areas/life-goals/About.md", "---\nstatus: active\ntype: area\n---\n\n# Life goals\n")
w("areas/life-goals/Annual Goals.md", "# Annual Goals\n\n## Work — ship things\n\n| # | SMART goal | Measure | Deadline |\n|---|---|---|---|\n"
  "| W-1 | **Ship** the CLI | 1/4 → 4 releases | 2027-11 |\n| W-2 | Give a talk | 0 → 1 | 2027-06 |\n\n## Health\n\n| # | SMART goal | Measure | Deadline |\n|---|---|---|---|\n"
  "| H-1 | Run a marathon | 0 → 1 | 2027-10 |\n| H-2 | Sleep 7h | 7h/night | 2027-11 |\n| H-3 | Walk more | 10 000 steps | 2027-11 |\n\n## Learning\n\n| # | SMART goal | Measure | Deadline |\n|---|---|---|---|\n"
  "| L-1 | Read 24 books | 3/24 → 24/24 | 2027-11 |\n| L-2 | Learn a language | A2 → B1 | 2027-09 |\n| B-1 | ⏸ Board game prototype | 0 → 1 | **paused** |\n")
w("areas/work-life-balance/Capacity.md", "# Capacity\n\n## Per weekday\n- mon: 3h\n- tue: 3h\n- wed: 3h\n- thu: 3h\n- fri: 2h\n- sat: 4h\n- sun: 4h\n")
w("AGENTS.md", "# Fictional brain\n\nSynthetic brain generated by gen_brain.py for benchmarks. Nothing here is real.\n")

git = lambda *a: subprocess.run(["git", "-C", ROOT, *a], check=True, capture_output=True)
git("init", "-q", "-b", "main"); git("add", "-A")
git("-c", "user.name=bench", "-c", "user.email=bench@example.com", "-c", "commit.gpgsign=false", "commit", "-qm", "fictional brain")
md = sum(1 for _, _, fs in os.walk(ROOT) for f in fs if f.endswith(".md"))
print(f"ok {ROOT} today={TODAY} seed={SEED} folders={len(all_folders)} todos={n_todos} notes={len(notes)} md_files={md}")
