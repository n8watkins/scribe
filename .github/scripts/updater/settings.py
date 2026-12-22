"""Changes Scribe's stored settings for the update test job
(.github/workflows/updater.yml), the way the app's own patch does: named
fields only, in the settings row of its database. Scribe must not be running.

Usage: python settings.py <scribe.sqlite3> '<json object of settings>'
       python settings.py <scribe.sqlite3> <name>     prints that setting
"""

import json
import sqlite3
import sys

database, argument = sys.argv[1], sys.argv[2]
patch = json.loads(argument) if argument.startswith("{") else None
with sqlite3.connect(database) as connection:
    row = connection.execute("SELECT value FROM settings WHERE key = 'app_settings'").fetchone()
    if not row:
        sys.exit("Scribe saved no settings on its first run")
    settings = json.loads(row[0])
    if patch is None:
        print(settings[argument])
        sys.exit()
    for name, value in patch.items():
        if name not in settings:
            sys.exit(f"{name} is not a setting")
        settings[name] = value
    connection.execute(
        "UPDATE settings SET value = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE key = 'app_settings'",
        (json.dumps(settings),),
    )
print(f"Settings changed: {', '.join(f'{name}={value}' for name, value in patch.items())}")
