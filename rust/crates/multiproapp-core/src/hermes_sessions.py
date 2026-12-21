# Run by chats.rs with Hermes's own Python and from its own checkout (read in Hermes 1.0.6).
#   list <home>            -> [{"id","title","updated","folder","archived"}]
#   copy <from> <to> <id>… -> {"copied","skipped"}
# The first home is opened read-only. Export and import are Hermes's own, so the search index, the
# counters and the parts of a compacted session come out right.
import json, sys
from pathlib import Path

out, sys.stdout = sys.stdout, sys.stderr  # nothing of Hermes's may mix with the answer
from persistence.conversation.sessions import SessionQuery, SessionWindow
from persistence_assembly import open_persistence, open_persistence_reader, profile_scope

what, home, *rest = sys.argv[1:]
with open_persistence_reader(Path(home)) as store:
    if what == "list":
        found = store.sessions.list_sessions(
            SessionQuery(min_message_count=1, include_archived=True, include_pinned=True), SessionWindow(limit=None))
        answer = []
        for e in found:
            s = e.session
            answer.append({"id": s.session_id, "title": s.title or e.preview or "", "folder": s.cwd or "",
                           "updated": int(e.last_active or s.started_at or 0), "archived": bool(s.archived)})
    else:
        from hermes_cli.session_export import to_legacy_export_dict
        groups = []
        for sid in rest[1:]:
            whole = store.maintenance.export_session_lineage(sid, include_inactive=True)
            if whole is None:
                sys.exit("no session " + sid)
            groups.append([to_legacy_export_dict(part) for part in whole.segments])
if what == "copy":
    answer = {"copied": 0, "skipped": 0}
    # Hermes caps an import at 5 MB a session, for files sent to its web page. These come from its own
    # database on this computer, and a long session is larger than that.
    import persistence.sqlite.housekeeping._portability as limits
    for name in [n for n in dir(limits) if n.startswith("IMPORT_MAX_")]:
        setattr(limits, name, 1 << 40)
    target = open_persistence(profile_scope(home=Path(rest[0])))
    try:
        for rows in groups:
            done = target.maintenance.import_sessions(rows)
            if not done.ok:
                sys.exit(str(done.errors))
            answer["copied" if done.imported else "skipped"] += 1
    finally:
        target.close()
json.dump(answer, out)
