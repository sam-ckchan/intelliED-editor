#!/usr/bin/env python3
"""Project search results must not change a file by a stray key.

Searches a scratch project through `edctl` (`spec/automation.md`) and compares
the files on disk after each step: keys do nothing until a click into a line or
Enter on it. Typing starts right after Enter in the search field, so while the
search still runs.

Run from the repo root after `cargo build -p ed -p control`:

    python3 test/search_results.py
"""

import json
import os
import re
import subprocess
import sys
import tempfile
import time

EDCTL = os.path.join(os.path.dirname(__file__), "..", "target", "debug", "edctl")
FILES = 400
HINT = "Click into a line or press Enter to edit"


def edctl(*args):
    result = subprocess.run([EDCTL, *args], capture_output=True, text=True)
    if result.returncode != 0:
        raise RuntimeError(f"edctl {' '.join(args)}: {result.stderr.strip()}")
    return result.stdout


def keys(*keystrokes):
    for keystroke in keystrokes:
        edctl("keys", keystroke)


def texts():
    return [(text["text"], text["bounds"]) for e in json.loads(edctl("tree", "--json"))["elements"] for text in e["texts"]]


def shows(text):
    return any(text in shown for shown, _ in texts())


def wait_for(condition, what):
    for _ in range(50):
        if condition():
            return
        time.sleep(0.1)
    raise RuntimeError(f"timed out: {what}")


def has_results(count):
    return lambda: any(re.fullmatch(rf"\d+/{count}", text) for text, _ in texts())


class Project:
    def __init__(self):
        self.root = tempfile.mkdtemp(prefix="intellied-search-test-")
        for i in range(FILES):
            with open(os.path.join(self.root, f"a{i:03}.txt"), "w") as file:
                file.write(f"first {i}\nneedle {i}\nlast\n" + "filler\n" * 200)
        subprocess.run(["git", "init", "-q", self.root], check=True)
        self.saved = self.contents()

    def contents(self):
        names = sorted(name for name in os.listdir(self.root) if name.endswith(".txt"))
        return {name: open(os.path.join(self.root, name)).read() for name in names}

    def changes(self):
        """Files changed since the last call, as they are after saving."""
        keys("cmd-s")
        time.sleep(0.4)
        before, self.saved = self.saved, self.contents()
        return {name: text for name, text in self.saved.items() if text != before[name]}


failures = []


def check(name, condition, detail=""):
    print(("ok    " if condition else "FAIL  ") + name + ("" if condition else f": {detail}"))
    if not condition:
        failures.append(name)


def search(query):
    keys("cmd-shift-f", "cmd-a")
    edctl("type", query)
    keys("enter")


def click_line(text):
    bounds = next(b for shown, b in texts() if shown.strip() == text)
    edctl("click", "--at", f"{bounds['x'] + bounds['width'] - 2},{bounds['y'] + bounds['height'] / 2}")


def main():
    project = Project()
    launched = edctl("launch", "--fresh", project.root)
    os.environ["ED_CONTROL_SOCKET"] = re.search(r"^socket (\S+)", launched, re.MULTILINE).group(1)
    time.sleep(2)

    search("needle")
    edctl("type", "xyz")
    wait_for(has_results(FILES), "results")
    check("typing right after Enter, while it searches", not project.changes(), "a file changed")

    search("needle")
    wait_for(has_results(FILES), "results")
    time.sleep(0.5)
    edctl("type", "x")
    check("an ignored key shows the hint", shows(HINT))
    keys("backspace", "delete", "tab", "cmd-x", "cmd-v", "cmd-backspace", "alt-backspace", "cmd-enter", "cmd-d")
    check("keys that edit do nothing", not (changed := project.changes()), changed.keys())

    keys("down", "shift-right", "cmd-c", "cmd-g")
    edctl("type", "x")
    check("moving, selecting and copying don't unlock", not (changed := project.changes()), changed.keys())

    keys("cmd-shift-f")
    wait_for(has_results(FILES), "results")
    search("needle")
    time.sleep(1)
    keys("enter")
    check("Enter on a line changes nothing itself", not (changed := project.changes()), changed.keys())
    keys("end")
    edctl("type", "Q")
    changed = project.changes()
    check("after it typing edits", list(changed) == ["a000.txt"] and "needle 0Q\n" in changed["a000.txt"], changed.keys())

    search("needle")
    time.sleep(1)
    edctl("type", "x")
    check("a new search locks again", not (changed := project.changes()), changed.keys())
    keys("cmd-z")
    changed = project.changes()
    check("undo takes back an edit", "needle 0\n" in changed.get("a000.txt", ""), changed.keys())

    click_line("needle 1")
    edctl("type", "C")
    changed = project.changes()
    check("a click into a line unlocks", list(changed) == ["a001.txt"], changed.keys())

    search("last")
    time.sleep(1)
    edctl("type", "x")
    check("another search locks again", not (changed := project.changes()), changed.keys())

    edctl("quit")
    print("search_results: " + ("FAILED" if failures else "ok"))
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
