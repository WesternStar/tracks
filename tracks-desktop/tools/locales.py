#!/usr/bin/env python3
"""Build the desktop app's locale files from the Rails ones.

    python3 tools/locales.py            # run from tracks-desktop/

Reads ../config/locales/*.yml and writes crates/tracks-app/locales/<code>.txt
for every language but English. `en.txt` is written by hand: it is the list of
keys the app uses, with the app's own wording. A key appears in another
language's file only when Rails has a translation for the phrase it maps to
below. Phrases Rails left in English are skipped, as are languages with
nothing translated. Anything missing falls back to English in the app.

Needs PyYAML.
"""
import pathlib
import sys

import yaml

HERE = pathlib.Path(__file__).resolve().parent.parent
RAILS = HERE.parent / "config" / "locales"
OUT = HERE / "crates" / "tracks-app" / "locales"

# App key -> Rails key.
MAP = {
    "nav.home": "layouts.navigation.home",
    "nav.starred": "layouts.navigation.starred",
    "nav.projects": "common.projects",
    "nav.contexts": "common.contexts",
    "nav.tickler": "layouts.navigation.tickler",
    "nav.recurring": "layouts.navigation.recurring_todos",
    "nav.calendar": "layouts.navigation.calendar",
    "nav.review": "common.review",
    "nav.done": "layouts.navigation.completed_tasks",
    "nav.notes": "common.notes",
    "nav.stats": "layouts.navigation.stats",
    "nav.preferences": "layouts.navigation.preferences",
    "nav.search": "common.search",
    "side.contexts": "sidebar.list_name_active_contexts",
    "side.hidden_contexts": "sidebar.list_name_hidden_contexts",
    "side.projects": "sidebar.list_name_active_projects",
    "side.hidden_projects": "sidebar.list_name_hidden_projects",
    "side.completed_projects": "sidebar.list_name_completed_projects",
    "side.tags": "stats.tags",
    "todo.edit": "todos.edit",
    "todo.delete": "todos.delete",
    "todo.notes": "todos.notes",
    "form.cancel": "common.cancel",
    "form.context": "common.context",
    "form.notes": "common.notes",
    "form.due": "todos.due",
    "form.show_from": "todos.show_from",
    "due.today": "todos.next_actions_due_date.due_today",
    "due.tomorrow": "todos.next_actions_due_date.due_tomorrow",
    "due.in_days": "models.preference.due_in",
    "due.on": "models.preference.due_on",
    "due.overdue_one": "todos.next_actions_due_date.overdue_by",
    "due.overdue_many": "todos.next_actions_due_date.overdue_by_plural",
    "list.completed": "todos.completed_actions",
    "list.deferred_pending": "todos.deferred_pending_actions",
    "button.add_project": "projects.add_project",
    "button.add_context": "contexts.add_context",
    "prefs.title": "layouts.navigation.preferences",
    "prefs.time_zone": "activerecord.attributes.preference.time_zone",
    "prefs.week_starts": "activerecord.attributes.preference.week_starts",
    "prefs.date_format": "activerecord.attributes.preference.date_format",
    "prefs.locale": "activerecord.attributes.preference.locale",
    "prefs.theme": "activerecord.attributes.preference.theme",
    "prefs.side_hidden_contexts": "activerecord.attributes.preference.show_hidden_contexts_in_sidebar",
    "prefs.side_hidden_projects": "activerecord.attributes.preference.show_hidden_projects_in_sidebar",
    "prefs.side_completed_projects": "activerecord.attributes.preference.show_completed_projects_in_sidebar",
}
# App key prefix -> Rails list key and the index of its first usable entry.
LISTS = {
    "day": ("date.day_names", 0),
    "day.abbr": ("date.abbr_day_names", 0),
    "month": ("date.month_names", 1),
    "month.abbr": ("date.abbr_month_names", 1),
}


def lookup(tree, dotted):
    for part in dotted.split("."):
        if not isinstance(tree, dict) or part not in tree:
            return None
        tree = tree[part]
    return tree


def clean(text):
    return " ".join(str(text).split())


def app_keys():
    keys = []
    for line in (OUT / "en.txt").read_text(encoding="utf-8").splitlines():
        if line.strip() and not line.startswith("#"):
            keys.append(line.split("=", 1)[0].strip())
    return keys


def main():
    known = set(app_keys())
    wanted = set(MAP) | {f"{p}.{i}" for p, (_, first) in LISTS.items()
                         for i in range(first, first + (7 if p.startswith("day") else 12))}
    missing = sorted(wanted - known)
    if missing:
        sys.exit(f"en.txt lacks keys this script maps: {', '.join(missing)}")

    english = yaml.safe_load((RAILS / "en.yml").read_text(encoding="utf-8"))["en"]

    def translated(tree, rails_key):
        """The phrase, unless it is missing or still the English placeholder."""
        value = lookup(tree, rails_key)
        if not isinstance(value, str) or not value.strip():
            return None
        return None if value == lookup(english, rails_key) else clean(value)

    for source in sorted(RAILS.glob("*.yml")):
        code = source.stem
        if code == "en":
            continue
        tree = yaml.safe_load(source.read_text(encoding="utf-8"))
        tree = tree.get(code) or next(iter(tree.values()))
        lines = [f"# Generated by tools/locales.py from config/locales/{source.name}. Do not edit."]
        for key in sorted(MAP):
            value = translated(tree, MAP[key])
            if value:
                lines.append(f"{key} = {value}")
        for prefix, (rails_key, first) in sorted(LISTS.items()):
            names = lookup(tree, rails_key)
            if not isinstance(names, list):
                continue
            for index, name in enumerate(names):
                if index >= first and isinstance(name, str) and name.strip():
                    lines.append(f"{prefix}.{index} = {clean(name)}")
        if len(lines) == 1:
            print(f"{code}: nothing translated, skipped")
            continue
        (OUT / f"{code}.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")
        print(f"{code}: {len(lines) - 1} phrases")


if __name__ == "__main__":
    main()
