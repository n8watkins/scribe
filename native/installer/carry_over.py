"""The data half of the carry-over scenario (native/installer/bridge.ps1).

Run with `python -I` on the throwaway runner only, with no Scribe running:

  seed      --plan P --data D           writes the plan's invented state into
                                        the data folder a Tauri release made,
                                        in that release's own format
  snapshot  --data D --out F            what the data folder holds, as JSON
  expect    --plan P --snap F --label L every seeded value is in the snapshot
  compare   --before A --after B --label L [--newer]
                                        nothing changed between two snapshots;
                                        --newer: a newer version ran between
                                        them, so what it added (a setting, a
                                        later schema) is a note
  backup    --data D [--before A] --label L
                                        the installed native app's one-time
                                        backup (D\before-native) is there,
                                        readable, and (given A) the data as
                                        the release left it

`expect`, `compare` and `backup` print one JSON object a line:
{"ok": true|false|null, "title": ..., "detail": ...}; null is a note.

How the seed stays in the release's format:
- settings: the release's own `app_settings` JSON (written at its first
  start) is read, only the plan's named fields are changed (a name the
  release did not write is refused, as app/e2e/windows/run.py's
  patch_settings does), and it is written back;
- history: rows go into the release's own `transcripts` table, every column
  named in the plan checked against the table's columns, in the shape the
  engine writes (RFC 3339 times, word and character counts, the clip's
  absolute path under clips/<id>.wav, as dictation.rs save_audio_clip);
- replacements: lines appended to the release's replacements.txt in its
  `heard -> written` format (replacements_file.rs), the header kept.
The release is then started on the result, and `expect` proves it kept
every value (a value it could not read would be reset by db.rs's lenient
settings load and show up there).
"""

from __future__ import annotations

import argparse
import datetime
import hashlib
import json
import sqlite3
import sys
import wave
from pathlib import Path

DB_NAME = "scribe.sqlite3"
SETTINGS_KEY = "app_settings"
REPLACEMENTS = "replacements.txt"
# replacements_file.rs HEADER, written only when the release made no file.
HEADER = (
    '# Scribe replacements: one "heard -> written" per line.\n'
    "# Matching ignores case and only matches whole words; longer phrases are applied first.\n"
    "# Lines starting with # are comments. Format guide: Words > Replacements > Format.\n"
)
# Keys of the settings table that a run may change without the user doing
# anything: compared, but a difference is a note, not a failure.
VOLATILE_ROWS = {"whats_new_seen_version", "github_sync_activity", "last_transcript_id", "last_transcript_buffer"}


def emit(ok, title: str, detail: str = "") -> None:
    print(json.dumps({"ok": ok, "title": title, "detail": detail}, ensure_ascii=True))


def connect(data: Path) -> sqlite3.Connection:
    db = data / DB_NAME
    if not db.exists():
        raise SystemExit(f"no database at {db}")
    return sqlite3.connect(str(db), timeout=10)


def seed(plan: dict, data: Path) -> None:
    now = datetime.datetime.now(datetime.timezone.utc)
    with connect(data) as conn:
        row = conn.execute("SELECT value FROM settings WHERE key = ?", (SETTINGS_KEY,)).fetchone()
        if not row:
            raise SystemExit("the release saved no settings at its first start")
        settings = json.loads(row[0])
        for name, value in plan["settings"].items():
            if name not in settings:
                raise SystemExit(f"{name} is not a setting this release writes")
            if isinstance(value, dict):
                for inner in value:
                    if inner not in settings[name]:
                        raise SystemExit(f"{name}.{inner} is not a setting this release writes")
                settings[name].update(value)
            else:
                settings[name] = value
        for name, value in plan.get("unknownSettings", {}).items():
            if name in settings:
                raise SystemExit(f"{name} is a real setting; the probe needs an unknown name")
            settings[name] = value
        conn.execute(
            "UPDATE settings SET value = ?, updated_at = ? WHERE key = ?",
            (json.dumps(settings, separators=(",", ":")), now.isoformat(), SETTINGS_KEY),
        )

        columns = {r[1] for r in conn.execute("PRAGMA table_info(transcripts)")}
        clips = data / "clips"
        for entry in plan["history"]:
            created = now - datetime.timedelta(minutes=entry["minutesAgo"])
            text = entry["text"]
            values = {
                "id": entry["id"],
                "text": text,
                "created_at": created.isoformat(),
                "duration_ms": 1000 + 100 * len(text),
                "word_count": len(text.split()),
                "character_count": len(text),
                "model_id": "small.en-q5_1",
                "language": "en",
                "output_mode": "auto_paste",
                "paste_method": "clipboard_paste",
                "transcription_latency_ms": 420,
                "is_note": 1 if entry.get("note") else 0,
                "audio_path": None,
            }
            if entry.get("clip"):
                clips.mkdir(parents=True, exist_ok=True)
                clip = clips / f"{entry['id']}.wav"
                with wave.open(str(clip), "wb") as out:
                    out.setnchannels(1)
                    out.setsampwidth(2)
                    out.setframerate(16000)
                    out.writeframes(b"\x00\x00" * 16000)
                values["audio_path"] = str(clip)
            missing = [name for name in values if name not in columns]
            if missing:
                raise SystemExit(f"the release's transcripts table has no {', '.join(missing)}")
            names = ", ".join(values)
            marks = ", ".join("?" for _ in values)
            conn.execute(f"INSERT INTO transcripts ({names}) VALUES ({marks})", list(values.values()))

    path = data / REPLACEMENTS
    text = path.read_text(encoding="utf-8") if path.exists() else HEADER
    if text and not text.endswith("\n"):
        text += "\n"
    text += "".join(f"{heard} -> {written}\n" for heard, written in plan["replacements"])
    path.write_text(text, encoding="utf-8", newline="\n")
    print(f"seeded {len(plan['settings'])} settings, {len(plan['history'])} history rows, "
          f"{len(plan['replacements'])} replacements in {data}")


def sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def snapshot(data: Path, out: Path) -> None:
    snap = read_snapshot(connect(data), data)
    out.write_text(json.dumps(snap, indent=1, sort_keys=True), encoding="utf-8")
    print(f"snapshot of {data}: {len(snap['settings'])} settings, {len(snap['transcripts'])} history rows, "
          f"schema version {snap['userVersion']}, {len(snap['clips'])} clips -> {out}")


def read_snapshot(connection: sqlite3.Connection, data: Path) -> dict:
    with connection as conn:
        rows = {k: v for k, v in conn.execute("SELECT key, value FROM settings")}
        settings = json.loads(rows.pop(SETTINGS_KEY))
        cur = conn.execute("SELECT * FROM transcripts ORDER BY id")
        names = [d[0] for d in cur.description]
        transcripts = [dict(zip(names, r)) for r in cur.fetchall()]
        schema = sorted(r[0] for r in conn.execute("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL"))
        version = conn.execute("PRAGMA user_version").fetchone()[0]
    replacements = data / REPLACEMENTS
    clips = data / "clips"
    snap = {
        "settings": settings,
        "settingsRows": rows,
        "transcripts": transcripts,
        "schema": schema,
        "userVersion": version,
        "replacements": replacements.read_text(encoding="utf-8") if replacements.exists() else None,
        "clips": {p.name: sha(p) for p in sorted(clips.glob("*"))} if clips.exists() else {},
    }
    connection.close()
    return snap


def backup(data: Path, before: dict | None, label: str) -> None:
    """The one-time backup the installed native app takes at its first start
    (crates/scribe-core/src/before_native.rs): recorded as taken, a database SQLite reads
    and checks, and, given the snapshot taken before the native app ran, the
    user's settings, history and replacements exactly as the release left
    them. Opened read-only, so the check changes nothing."""
    state_file = data / "native-switch.json"
    state = json.loads(state_file.read_text(encoding="utf-8")) if state_file.exists() else None
    emit(bool(state) and state.get("backup") == "taken",
         f"{label}: the switch's state file records the backup as taken", short(state))
    folder = data / "before-native"
    db = folder / DB_NAME
    emit(db.is_file(), f"{label}: before-native holds a copy of the database", str(db))
    if not db.is_file():
        return
    try:
        conn = sqlite3.connect(f"file:{db.as_posix()}?mode=ro", uri=True, timeout=10)
        check = conn.execute("PRAGMA quick_check").fetchone()[0]
        snap = read_snapshot(conn, folder)
    except sqlite3.Error as error:
        emit(False, f"{label}: the backed-up database is readable", f"sqlite: {type(error).__name__}")
        return
    emit(check == "ok", f"{label}: the backed-up database passes SQLite's check", check)
    emit(len(snap["settings"]) > 0, f"{label}: the backed-up database holds the settings",
         f"{len(snap['settings'])} settings, {len(snap['transcripts'])} history rows")
    sides = [p.name for p in folder.glob(f"{DB_NAME}-*")]
    emit(not sides, f"{label}: the backup is one self-contained file (no -wal or -shm beside it)", ", ".join(sides))
    if before is None:
        return
    emit(snap["settings"] == before["settings"] and snap["settingsRows"] == before["settingsRows"],
         f"{label}: the backup's settings are the release's, value for value")
    emit(snap["transcripts"] == before["transcripts"],
         f"{label}: the backup's history is the release's, row for row ({len(snap['transcripts'])} rows)")
    emit(snap["schema"] == before["schema"] and snap["userVersion"] == before["userVersion"],
         f"{label}: the backup's schema is the release's (version {snap['userVersion']})")
    emit(snap["replacements"] == before["replacements"],
         f"{label}: the backup's replacements.txt is the release's, byte for byte")


def short(value) -> str:
    text = json.dumps(value, ensure_ascii=True)
    return text if len(text) <= 120 else text[:117] + "..."


def expect(plan: dict, snap: dict, label: str) -> None:
    settings = snap["settings"]
    wrong = []
    for name, want in plan["settings"].items():
        have = settings.get(name)
        if isinstance(want, dict):
            have = {k: (have or {}).get(k) for k in want}
        if have != want:
            wrong.append(f"{name}: {short(have)}, set {short(want)}")
    emit(not wrong, f"{label}: all {len(plan['settings'])} seeded settings hold the values set",
         "; ".join(wrong[:8]))
    for name, value in plan.get("unknownSettings", {}).items():
        kept = settings.get(name) == value
        emit(None, f"{label}: the unknown settings key {name} is {'kept' if kept else 'dropped'}")
    rows = {t["id"]: t for t in snap["transcripts"]}
    lost = [e["id"] for e in plan["history"] if rows.get(e["id"], {}).get("text") != e["text"]]
    emit(not lost, f"{label}: all {len(plan['history'])} history rows and the note are there, word for word",
         f"missing or changed: {', '.join(lost)}")
    notes = [e["id"] for e in plan["history"] if e.get("note") and rows.get(e["id"], {}).get("is_note") != 1]
    emit(not notes, f"{label}: the note is still a note", ", ".join(notes))
    clipped = [e for e in plan["history"] if e.get("clip")]
    gone = [e["id"] for e in clipped if f"{e['id']}.wav" not in snap["clips"]
            or not (rows.get(e["id"], {}).get("audio_path") or "").endswith(f"{e['id']}.wav")]
    emit(not gone, f"{label}: the saved clip and its link are there", ", ".join(gone))
    text = snap["replacements"] or ""
    absent = [f"{h} -> {w}" for h, w in plan["replacements"] if f"{h} -> {w}" not in text.splitlines()]
    emit(not absent, f"{label}: replacements.txt has all {len(plan['replacements'])} replacements", "; ".join(absent))


def compare(before: dict, after: dict, label: str, newer: bool = False) -> None:
    a, b = before["settings"], after["settings"]
    if newer:
        added = sorted(set(b) - set(a))
        if added:
            emit(None, f"{label}: settings the newer version added", ", ".join(added))
        b = {k: v for k, v in b.items() if k in a}
        # So may a group of settings, as the hotkeys.
        for name in [k for k in b if isinstance(a[k], dict) and isinstance(b[k], dict)]:
            inner = sorted(set(b[name]) - set(a[name]))
            if inner:
                emit(None, f"{label}: {name} the newer version added", ", ".join(inner))
                b[name] = {k: v for k, v in b[name].items() if k in a[name]}
    changed = [f"{k}: {short(a.get(k))} -> {short(b.get(k))}" for k in sorted(set(a) | set(b)) if a.get(k) != b.get(k)]
    emit(not changed, f"{label}: the settings are value for value as before", "; ".join(changed[:10]))
    ra, rb = before["settingsRows"], after["settingsRows"]
    for key in sorted(set(ra) | set(rb)):
        if ra.get(key) == rb.get(key):
            continue
        detail = f"{key}: {short(ra.get(key))} -> {short(rb.get(key))}"
        if key in VOLATILE_ROWS or (newer and key not in ra):
            emit(None, f"{label}: the settings table's {key} changed", detail)
        else:
            emit(False, f"{label}: the settings table's {key} is as before", detail)
    ta = {t["id"]: t for t in before["transcripts"]}
    tb = {t["id"]: t for t in after["transcripts"]}
    if newer:
        # A later schema may add columns; those the older one had must hold.
        columns = {name for row in ta.values() for name in row}
        tb = {i: {k: v for k, v in row.items() if k in columns} for i, row in tb.items()}
    differ = [i for i in sorted(set(ta) | set(tb)) if ta.get(i) != tb.get(i)]
    emit(not differ,
         f"{label}: the history table is row for row as before ({len(tb)} rows)",
         f"{len(ta)} rows before; differing: {', '.join(differ[:6])}")
    detail = (f"version {before['userVersion']} -> {after['userVersion']}; "
              f"{len(set(after['schema']) ^ set(before['schema']))} statements differ")
    if newer and after["userVersion"] > before["userVersion"]:
        emit(None, f"{label}: the newer version upgraded the database schema", detail)
    else:
        emit(before["schema"] == after["schema"] and before["userVersion"] == after["userVersion"],
             f"{label}: the database schema is unchanged (version {after['userVersion']})", detail)
    emit(before["replacements"] == after["replacements"], f"{label}: replacements.txt is byte for byte as before")
    emit(before["clips"] == after["clips"], f"{label}: the clips folder is byte for byte as before",
         f"{short(before['clips'])} -> {short(after['clips'])}")


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("command", choices=["seed", "snapshot", "expect", "compare", "backup"])
    parser.add_argument("--plan")
    parser.add_argument("--data")
    parser.add_argument("--out")
    parser.add_argument("--snap")
    parser.add_argument("--before")
    parser.add_argument("--after")
    parser.add_argument("--newer", action="store_true")
    parser.add_argument("--label", default="")
    args = parser.parse_args()
    load = lambda p: json.loads(Path(p).read_text(encoding="utf-8"))  # noqa: E731
    if args.command == "seed":
        seed(load(args.plan), Path(args.data))
    elif args.command == "snapshot":
        snapshot(Path(args.data), Path(args.out))
    elif args.command == "expect":
        expect(load(args.plan), load(args.snap), args.label)
    elif args.command == "backup":
        backup(Path(args.data), load(args.before) if args.before else None, args.label)
    else:
        compare(load(args.before), load(args.after), args.label, args.newer)


if __name__ == "__main__":
    sys.exit(main())
