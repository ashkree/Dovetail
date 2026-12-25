#!/usr/bin/env python3
"""Counts which Dovetail features were used on this machine (docs/research/feature-audit.md).

    python3 scripts/usage-counts.py

Reads Dovetail's saved data and changes nothing. Prints numbers only: no project names, no chat
text, no task titles.
"""
import collections, datetime, os, pathlib, re, sqlite3

DATA = pathlib.Path(os.environ.get("DOVETAIL_DATA_DIR", "~/.local/share/dovetail")).expanduser()
OLD = dict(ask_user="core_ask_user", report_status="core_report_status", log_decision="core_log_decision",
           create_task="tasks_create", list_tasks="tasks_list", get_task="tasks_get", update_task="tasks_update",
           archive_task="tasks_archive", start_slice="project_start_slice", archive_slice="project_archive_slice",
           add_project="project_add")
GROUPS = "core tasks efforts project research coordination canvas design home config maps".split()
# What to count, by name: a query that answers rows of (label, count).
QUERIES = {
    "Sessions": "select kind, count(*) from agents group by 1",
    "Inbox items": "select kind, count(*) from inbox_items group by 1",
    "Inbox answers": "select kind || ': ' || case when answer in ('allowed', 'denied', 'dismissed', 'accepted', "
                     "'slice archived', 'restarting') then answer when answer is null then 'none' else 'other' end, "
                     "count(*) from inbox_items group by 1",
    "Chat entries": "select kind, count(*) from conversation_entries group by 1",
    "Your messages go to": "select coalesce(a.kind, 'unknown'), count(*) from conversation_entries e "
                           "left join agents a on a.id = e.agent_id where e.kind = 'user' group by 1",
    "Tasks made by": "select case coordinator_created when 1 then 'coordinator' else 'you or an import' end, count(*) "
                     "from tasks group by 1",
    "Slices run by": "select driver, count(*) from agents where kind = 'slice' group by 1",
    "Criteria": "select state, count(*) from criteria group by 1",
}
TABLES = "tasks task_deps task_related decisions efforts research_rounds findings sources reports blocks cards " \
         "design_variants messages".split()


def main():
    files = [p for p in [DATA / "home/state.db", *sorted(DATA.glob("projects/*/state.db"))] if p.exists()]
    counts = collections.defaultdict(collections.Counter)
    tools, days = collections.Counter(), set()
    for path in files:
        db = sqlite3.connect(f"file:{path}?mode=ro", uri=True)

        def rows(sql):
            try:
                return db.execute(sql).fetchall()
            except sqlite3.Error:  # an older version without this table or column
                return []

        for name, sql in QUERIES.items():
            for label, n in rows(sql):
                counts[name][str(label)] += n
        for table in TABLES:
            for (n,) in rows(f"select count(*) from {table}"):
                counts["Saved records"][table] += n
        days |= {d for (d,) in rows("select distinct date(at_ms / 1000, 'unixepoch') from conversation_entries")}
        for (text,) in rows("select text from conversation_entries where kind = 'tool_summary'"):
            for part in re.split(r" · |\n|, ", text):
                found = re.match(r"\s*(?:mcp__?dovetail__?)?([a-z_]+)(?: ×(\d+))?", part)
                name = found and OLD.get(found[1], found[1])
                if name and name.split("_")[0] in GROUPS and "_" in name:
                    tools[name] += int(found[2] or 1)
    print(f"{len(files)} databases, {len(days)} days in use, {min(days, default='-')} to {max(days, default='-')}")
    counts["Dovetail tools called"] = tools
    for name, counter in counts.items():
        print(f"\n{name} ({sum(counter.values())})")
        for label, n in counter.most_common():
            print(f"  {n:6}  {label}")


main()
