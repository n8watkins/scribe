"""What runs in the end-to-end test's real terminal window: it names the window
and writes down each line that is entered, one JSON string per line.

    conhost.exe python terminal.py --title T --out lines.jsonl
"""

import argparse
import ctypes
import json


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--title", required=True)
    parser.add_argument("--out", required=True)
    args = parser.parse_args()
    ctypes.windll.kernel32.SetConsoleTitleW(args.title)
    while True:
        line = input("> ")
        with open(args.out, "a", encoding="utf-8") as out:
            out.write(json.dumps(line) + "\n")


if __name__ == "__main__":
    main()
