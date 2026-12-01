"""What each simulated agent does in the demo (scripts/demo).

The fake `claude` (bin/claude) calls `run(agent)`. It reads each prompt and
plays the script that matches it: an Admiral's command, a hand-off to a
project Skipper, or a worker's task. Every `skiff` command here runs for
real in the agent's pane, so the ledger, the Recorder and the session state
log fill as they would with real agents. Names and projects are made up.
"""
import json
import os
import re
import shlex
import subprocess
import threading
import time

HOST = os.environ.get("SKIFF_DEMO_HOST", "")
SPEED = float(os.environ.get("SKIFF_DEMO_SPEED", "1") or 1) / 1.6
SRC = os.environ.get("SKIFF_DEMO_SRC", "")

# ---------------------------------------------------------------------------
# The story. One command per Host; each hands off to two project Skippers.
# ---------------------------------------------------------------------------

HOSTS = {
    "nimbus": {
        "command": "Ferrylight 4.2 ships Thursday. Customers need to export invoices to CSV: add it to the API and to the billing page, with tests, and tell me what is left.",
        "plan_title": "Invoice CSV export for 4.2",
        "intro": "Two projects: the API needs the export endpoint, the billing page needs a button that calls it. I'll add a plan and hand one part to each project Skipper.",
        "handoffs": [
            ("ledger-api", "CSV export endpoint", "Add GET /invoices/export.csv to ledger-api: stream the rows as CSV, accept the same filters as GET /invoices, and add tests for an empty set, a large set and quoting."),
            ("billing-web", "Export button on invoices", "Add an Export CSV button to the invoices page in billing-web. It calls GET /invoices/export.csv with the page's current filters and downloads the file."),
        ],
        "summary": "Invoice CSV export is ready for 4.2.\n\n- ledger-api: GET /invoices/export.csv streams rows with the /invoices filters; 22 tests pass, 10k rows export in 0.8 s.\n- billing-web: Export CSV button on the invoices page, uses the current filters; tests and lint pass.\n\nLeft for you: merge the two branches together, and the release note line.",
    },
    "granite": {
        "command": "Since Kestrel 3.8.1 some Android users cannot log in, and tonight's migration window needs the ledger table split. Find and fix the login bug, and get migration 0042 ready and tried on staging.",
        "plan_title": "Kestrel login fix and migration 0042",
        "intro": "Two separate pieces of work: the login bug is in kestrel-mobile, the migration in kestrel-api. One hand-off each.",
        "handoffs": [
            ("kestrel-mobile", "Android login fix", "Find why login fails for some Android users since 3.8.1, fix it, and add a regression test."),
            ("kestrel-api", "Migration 0042 on staging", "Write migration 0042 that splits ledger_entries into ledger_entries and ledger_postings, run it on staging, and report how long it took."),
        ],
        "summary": "Both pieces are done.\n\n- kestrel-mobile: the token refresh raced the login call on cold start; the refresh now waits for the login. Regression test added; 3.8.2 build is green.\n- kestrel-api: migration 0042 ran on staging in 41.7 s, 1,284,412 rows moved, row counts match. Ready for tonight's window.",
    },
    "lantern": {
        "command": "Publish the Q3 usage report for Brightwater: refresh the pipeline numbers, check them against Q2, and put the report on the docs site.",
        "plan_title": "Q3 usage report",
        "intro": "The numbers come from usage-pipeline and the page goes on docs-site. I'll hand one part to each Skipper.",
        "handoffs": [
            ("usage-pipeline", "Q3 aggregation", "Run the Q3 usage aggregation again from the raw events, compare the totals with Q2, and export q3_usage.csv."),
            ("docs-site", "Q3 report page", "Add the Q3 usage report page to docs-site from q3_usage.csv, with the monthly chart and the top regions table, and build the site."),
        ],
        "summary": "The Q3 usage report is live on the docs site.\n\n- usage-pipeline: Q3 totals rebuilt from raw events: 48.2M sessions, up 12.4% on Q2; no gaps found.\n- docs-site: /reports/q3-usage with the monthly chart and the top regions table; the site builds with no broken links.",
    },
}

# Each project Skipper starts these workers, one task each.
PROJECTS = {
    "ledger-api": {
        "plan": "Two workers: one writes the endpoint, one writes the tests.",
        "report": "Hand-off done: GET /invoices/export.csv streams CSV with the /invoices filters. 22 tests pass, a 10k-row export takes 0.8 s.",
        "workers": [
            {
                "name": "csv export endpoint", "title": "Export endpoint",
                "task": "Add the route GET /invoices/export.csv in src/routes/invoices.ts. Stream the rows, and reuse the filter parsing of GET /invoices.",
                "steps": [
                    ("think", 3, "Reading"), ("read", "src/routes/invoices.ts", 184), ("read", "src/db/invoices.ts", 97),
                    ("think", 4, "Planning"), ("say", "The list route parses filters in parseInvoiceQuery(). I'll reuse it and stream rows from the cursor query."),
                    ("edit", "src/routes/invoices.ts", 46, 3, "router.get('/invoices/export.csv', async (req, res) => {"),
                    ("edit", "src/csv.ts", 31, 0, "export function csvRow(values: unknown[]): string {"),
                    ("think", 3, "Running"), ("bash", "npm test -- invoices", "PASS  tests/invoices.test.ts (18 tests)\nTests: 18 passed, 18 total\nTime: 4.12 s", 5),
                ],
                "result": "GET /invoices/export.csv streams rows through the cursor query, with the filters of GET /invoices. csvRow() quotes commas, quotes and newlines. 18 existing tests pass.",
            },
            {
                "name": "csv export tests", "title": "Export tests",
                "task": "Write tests for GET /invoices/export.csv: an empty set, 10,000 rows, one filter, and values with commas and quotes.",
                "steps": [
                    ("think", 4, "Reading"), ("read", "tests/invoices.test.ts", 212), ("think", 5, "Writing tests"),
                    ("edit", "tests/invoices.export.test.ts", 88, 0, "describe('GET /invoices/export.csv', () => {"),
                    ("think", 3, "Running"), ("bash", "npm test -- export", "PASS  tests/invoices.export.test.ts\n  ✓ empty set gives only the header (31 ms)\n  ✓ 10,000 rows stream in 0.8 s (812 ms)\n  ✓ status filter (44 ms)\n  ✓ commas and quotes are escaped (12 ms)\nTests: 4 passed, 4 total", 7),
                ],
                "result": "4 tests in tests/invoices.export.test.ts: empty set, 10k rows (0.8 s), status filter, quoting. All pass.",
            },
        ],
    },
    "billing-web": {
        "plan": "One worker for the button and its download.",
        "report": "Hand-off done: the invoices page has an Export CSV button that downloads with the current filters. Tests and lint pass.",
        "workers": [
            {
                "name": "export csv button", "title": "Export CSV button",
                "task": "Add an Export CSV button to src/pages/Invoices.tsx. It calls /invoices/export.csv with the current filters and saves the file.",
                "steps": [
                    ("think", 3, "Reading"), ("read", "src/pages/Invoices.tsx", 241), ("read", "src/api/invoices.ts", 63),
                    ("think", 4, "Planning"), ("say", "The filters live in useInvoiceFilters(). The button builds the same query string and fetches the CSV as a blob."),
                    ("edit", "src/pages/Invoices.tsx", 24, 2, "<Button onClick={exportCsv} icon={<Download />}>Export CSV</Button>"),
                    ("edit", "src/api/invoices.ts", 17, 0, "export async function exportInvoices(filters: InvoiceFilters) {"),
                    ("think", 3, "Running"), ("bash", "pnpm test -- Invoices && pnpm lint", "✓ src/pages/Invoices.test.tsx (9 tests) 1.31s\nTest Files  1 passed (1)\nTests  9 passed (9)\n\n✔ No lint errors", 6),
                ],
                "result": "Export CSV button on the invoices page; exportInvoices() sends the current filters and saves invoices-YYYY-MM-DD.csv. 9 tests and lint pass.",
            },
        ],
    },
    "kestrel-mobile": {
        "plan": "One worker: find the cause in the auth flow, fix it, add a regression test.",
        "report": "Hand-off done: on a cold start the token refresh raced the login request. The refresh now waits for the login. Regression test added, the 3.8.2 build is green.",
        "workers": [
            {
                "name": "android login bug", "title": "Android login bug",
                "task": "Find why login fails for some Android users since 3.8.1. Fix it and add a regression test.",
                "steps": [
                    ("think", 3, "Reading"), ("bash", "git log --oneline v3.8.0..v3.8.1 -- app/src/auth", "a41c9e2 Refresh tokens on app start\n7d02b13 Move session store to DataStore", 2),
                    ("read", "app/src/auth/SessionManager.kt", 156), ("read", "app/src/auth/TokenRefresher.kt", 88),
                    ("think", 6, "Investigating"),
                    ("say", "Found it: since a41c9e2 the refresher runs on app start. On a cold start it can send the old refresh token while the login call is still in flight, and the server revokes the new session."),
                    ("edit", "app/src/auth/TokenRefresher.kt", 12, 4, "loginGate.await() // do not refresh while a login is in flight"),
                    ("edit", "app/src/test/auth/ColdStartLoginTest.kt", 54, 0, "fun `refresh waits for an in-flight login`() = runTest {"),
                    ("think", 3, "Running"), ("bash", "./gradlew testDebugUnitTest --tests '*auth*'", "> Task :app:testDebugUnitTest\nColdStartLoginTest > refresh waits for an in-flight login PASSED\nSessionManagerTest PASSED (11 tests)\nBUILD SUCCESSFUL in 38s", 8),
                ],
                "result": "Cause: a41c9e2 made TokenRefresher run on app start; on a cold start it raced the login call and the server revoked the new session. Fix: the refresher waits for loginGate. ColdStartLoginTest guards it; the auth tests pass.",
            },
        ],
    },
    "kestrel-api": {
        "plan": "One worker writes migration 0042, checks it locally, then runs it on staging.",
        "report": "Hand-off done: migration 0042 ran on staging in 41.7 s. 1,284,412 rows moved into ledger_postings and the counts match.",
        "workers": [
            {
                "name": "migration 0042", "title": "Migration 0042 dry run",
                "task": "Write migration 0042 that splits ledger_entries into ledger_entries and ledger_postings. Test it locally, then run it on staging and report the time and row counts.",
                "steps": [
                    ("think", 3, "Reading"), ("read", "db/schema.sql", 412), ("read", "migrations/0041_add_currency.sql", 38),
                    ("think", 4, "Writing the migration"),
                    ("edit", "migrations/0042_split_ledger_entries.sql", 64, 0, "CREATE TABLE ledger_postings ("),
                    ("think", 3, "Running"), ("bash", "make test-migrations", "migrate 0041 → 0042 on a scratch database ... ok\nrollback 0042 ... ok\nrow counts match (1,000 sample rows)", 6),
                    ("say", "The migration and its rollback pass locally. Now it runs on staging."),
                    ("approve", "psql \"$STAGING_DATABASE_URL\" -f migrations/0042_split_ledger_entries.sql", "Apply migration 0042 to the staging database", "psql",
                     "BEGIN\nCREATE TABLE\nINSERT 0 1284412\nALTER TABLE\nCREATE INDEX\nCOMMIT\nTime: 41712.338 ms (00:41.712)", 9),
                    ("bash", "psql \"$STAGING_DATABASE_URL\" -c 'select count(*) from ledger_postings'", " count\n---------\n 1284412\n(1 row)", 2),
                ],
                "result": "migrations/0042_split_ledger_entries.sql with a rollback. Staging: 41.7 s, 1,284,412 rows moved to ledger_postings, counts match ledger_entries.",
            },
        ],
    },
    "usage-pipeline": {
        "plan": "One worker reruns the aggregation and checks it against Q2.",
        "report": "Hand-off done: Q3 has 48.2M sessions, up 12.4% on Q2. No missing days. q3_usage.csv is exported.",
        "workers": [
            {
                "name": "q3 aggregation", "title": "Q3 aggregation",
                "task": "Run the Q3 usage aggregation again from the raw events, compare the totals with Q2, and export q3_usage.csv.",
                "steps": [
                    ("think", 3, "Reading"), ("read", "jobs/aggregate_usage.py", 132),
                    ("think", 2, "Running"), ("bash", "python jobs/aggregate_usage.py --quarter 2026Q3", "reading events 2026-07-01..2026-09-30\n92 days, 0 missing\nsessions 48,212,904\nactive accounts 18,377\nwrote out/q3_usage.csv (1,104 rows)", 12),
                    ("bash", "python jobs/compare.py 2026Q2 2026Q3", "sessions        +12.4%\nactive accounts  +6.1%\nmedian length    -0.3%", 3),
                    ("think", 3, "Checking"),
                ],
                "result": "Q3 rebuilt from raw events: 48,212,904 sessions (+12.4% on Q2), 18,377 active accounts (+6.1%). 92 of 92 days present. out/q3_usage.csv has 1,104 rows.",
            },
        ],
    },
    "docs-site": {
        "plan": "One worker builds the report page.",
        "report": "Hand-off done: /reports/q3-usage has the monthly chart and the top regions table. The site builds with no broken links.",
        "workers": [
            {
                "name": "q3 report page", "title": "Q3 report page",
                "task": "Add the page reports/q3-usage.md from q3_usage.csv, with the monthly sessions chart and the top regions table, and build the site.",
                "steps": [
                    ("think", 3, "Reading"), ("read", "reports/q2-usage.md", 74), ("read", "components/UsageChart.astro", 51),
                    ("think", 5, "Writing"),
                    ("edit", "reports/q3-usage.md", 81, 0, "# Q3 2026 usage"),
                    ("think", 2, "Running"), ("bash", "npm run build", "building 214 pages\n✓ reports/q3-usage\n✓ link check: 0 broken\nbuilt in 9.8s", 7),
                ],
                "result": "reports/q3-usage.md: monthly sessions chart, top 10 regions table, Q2 comparison. The site builds; the link check finds 0 broken links.",
            },
        ],
    },
}

# ---------------------------------------------------------------------------


def quiet(cmd):
    """Runs a command with no trace on the screen."""
    p = subprocess.run(["/bin/sh", "-c", cmd], capture_output=True, text=True)
    return p.stdout


def ledger_rows():
    try:
        rows = json.loads(quiet("skiff ledger ls --all --json") or "[]")
    except ValueError:
        return []
    return rows.get("tasks", rows.get("rows", [])) if isinstance(rows, dict) else rows


def field(text, key):
    m = re.search(rf"^{key} (\S+)", text, re.M)
    return m.group(1) if m else None


def short(text, n=60):
    return text if len(text) <= n else text[: n - 1] + "…"


def step(a, s, cwd):
    kind = s[0]
    if kind == "think":
        a.think(s[1], s[2])
    elif kind == "say":
        a.say(s[1])
    elif kind == "read":
        a.tool("Read", s[1], f"Read {s[2]} lines", secs=1.2)
    elif kind == "edit":
        path, plus, minus, line = s[1], s[2], s[3], s[4]
        full = os.path.join(cwd, path)
        new = not os.path.exists(full)
        os.makedirs(os.path.dirname(full), exist_ok=True)
        with open(full, "a") as f:
            f.write(line + "\n" + "\n".join(f"  // {i}" for i in range(max(0, plus - 1))) + "\n")
        name = "Write" if new else "Update"
        what = f"Wrote {plus} lines to {path}" if new else f"Updated {path} with {plus} additions and {minus} removals"
        a.tool(name, path, f"{what}\n  + {line}", secs=2.0)
    elif kind == "bash":
        a.tool("Bash", s[1], None, secs=s[3])
        a.add("out", s[2])
    elif kind == "approve":
        cmd, why, tool, out, secs = s[1], s[2], s[3], s[4], s[5]
        if a.approve(cmd, why, tool):
            a.think(secs, "Running")
            a.add("out", out)
        else:
            a.say("Stopped before staging. Tell me how you want it run.")
            return False
    return True


# ---- workers -------------------------------------------------------------

def find_worker(prompt):
    for proj, p in PROJECTS.items():
        for w in p["workers"]:
            if w["task"][:60] in prompt:
                return proj, w
    return None, None


def worker(a, prompt, w):
    cwd = os.getcwd()
    a.title = w["title"]
    for s in w["steps"]:
        if not step(a, s, cwd):
            return
    path = re.search(r"Write your result to (\S+?)\.?$", prompt.strip())
    if path:
        a.write_file(path.group(1), f"# {w['title']}\n\n{w['result']}\n")
    a.say(w["result"])


# ---- project Skippers ----------------------------------------------------

class Watch:
    """Starts the report turn when the work it waits for is done, if the
    watcher's own line has not come by then."""

    def __init__(self, a, ready, line):
        self.a, self.ready, self.line = a, ready, line
        self.done = False
        threading.Thread(target=self.loop, daemon=True).start()

    def loop(self):
        seen = None
        while not self.done:
            time.sleep(1.5)
            if self.a.busy or self.a.prompts:
                seen = None
                continue
            if self.ready():
                seen = seen or time.time()
                if time.time() - seen > 4 / SPEED and not self.done:
                    self.a.inject(self.line())
                    return
            else:
                seen = None


def skipper(a, prompt, proj):
    p = PROJECTS[proj]
    hid = re.search(r"Hand-off (\w+):", prompt).group(1)
    result = re.search(r"write the result to (\S+), then run", prompt).group(1)
    a.title = f"{proj} Skipper"
    a.think(2, "Reading")
    if "Then take this hand-off" in prompt:
        a.tool("Read", "SKILL.md", "Read 412 lines", secs=1)
        a.tool("Read", "SKIPPER.md", "Read 58 lines", secs=1)
    a.think(2, "Planning")
    a.say(p["plan"])
    src = os.path.join(SRC, proj)
    tasks = []
    for w in p["workers"]:
        out = a.bash(f"skiff new --agent claude --name {shlex.quote(w['name'])} --cwd {shlex.quote(src)}",
                     show=f"skiff new --agent claude --name \"{w['name']}\" --cwd {src.replace(os.path.dirname(SRC) + '/', '')}", secs=1).stdout
        sid = out.strip().split()[-1] if out.strip() else ""
        a.bash(f"skiff wait {sid} --for idle --timeout 40", secs=0.5)
        out = a.bash(
            f"skiff ledger add --pane {sid} --task {shlex.quote(w['task'])} --title {shlex.quote(w['title'])} --parent {hid} --send --enter",
            show=f"skiff ledger add --pane {sid} --task \"{short(w['task'])}\" --title \"{w['title']}\" --parent {hid} --send --enter",
            secs=1).stdout
        tasks.append((field(out, "uid"), field(out, "result"), sid, w))
    names = ", ".join(w["name"] for _, _, _, w in tasks)
    a.say(f"Started {len(tasks)} {'worker' if len(tasks) == 1 else 'workers'}: {names}. I'll report the hand-off when they are done.")

    def ready():
        return all(r and os.path.exists(r) for _, r, _, _ in tasks)

    def line():
        panes = ", ".join(f"pane {w['name']} {sid[:8]}" for _, _, sid, w in tasks)
        return f"[watch] hand-off {hid}: {len(tasks)} of {len(tasks)} tasks ended: {panes}"

    watch = Watch(a, ready, line)
    while True:
        msg = a.next_prompt()
        if not ready():
            a.think(1.5, "Checking")
            left = sum(1 for _, r, _, _ in tasks if not (r and os.path.exists(r)))
            a.say(f"{left} of {len(tasks)} still at work. Waiting for them.")
            continue
        watch.done = True
        break
    a.think(2, "Reading results")
    for uid, r, sid, w in tasks:
        a.bash(f"skiff peek {sid} -n 8 >/dev/null; skiff seen {sid}; head -3 {shlex.quote(r)}", show=f"cat {os.path.relpath(r, os.path.dirname(result))}", secs=0.8)
        a.bash(f"skiff ledger update {uid} --state done --result {shlex.quote(r)}", secs=0.6)
    body = "\n".join(f"- {w['title']}: {w['result']}" for _, _, _, w in tasks)
    a.write_file(result, f"# {proj}\n\n{p['report']}\n\n{body}\n")
    a.bash(f"skiff ledger update {hid} --state done --result {shlex.quote(result)}", show=f"skiff ledger update {hid} --state done --result result.md", secs=0.8)
    a.say(p["report"])
    while True:
        a.next_prompt()
        a.think(1.5, "Checking")
        a.say(f"Hand-off {hid} is reported. Nothing open.")


# ---- Admiral ---------------------------------------------------------------

def admiral(a, prompt, h):
    a.title = "Admiral"
    a.think(4, "Planning")
    a.say(h["intro"])
    out = a.bash(f"skiff ledger add --plan --task {shlex.quote(h['command'])} --title {shlex.quote(h['plan_title'])}",
                 show=f"skiff ledger add --plan --task \"{short(h['command'])}\" --title \"{h['plan_title']}\"", secs=1).stdout
    plan = field(out, "uid")
    handoffs = []
    for proj, title, task in h["handoffs"]:
        a.think(2, "Handing off")
        out = a.bash(f"skiff ledger handoff {proj} {shlex.quote(task)} --title {shlex.quote(title)} --parent {plan}",
                     show=f"skiff ledger handoff {proj} \"{short(task)}\" --title \"{title}\" --parent {plan}", secs=1).stdout
        handoffs.append((field(out, "uid"), proj, title))
    projs = " and ".join(p for _, p, _ in handoffs)
    a.say(f"Handed off to the {projs} Skippers under plan {plan}. I'll report when both are done.")

    def states():
        rows = {r.get("uid"): r for r in ledger_rows()}
        return [rows.get(u, {}).get("state") for u, _, _ in handoffs]

    def ready():
        return all(s == "done" for s in states())

    def line():
        return f"[watch] the {handoffs[-1][1]} Skipper reported hand-off {handoffs[-1][0]}"

    watch = Watch(a, ready, line)
    while True:
        a.next_prompt()
        if ready():
            watch.done = True
            break
        a.think(1.5, "Checking")
        done = [p for (u, p, _), s in zip(handoffs, states()) if s == "done"]
        left = [p for (u, p, _), s in zip(handoffs, states()) if s != "done"]
        if done:
            a.say(f"{', '.join(done)} reported. Waiting on {', '.join(left)}.")
        else:
            a.say(f"Still at work: {', '.join(left)}.")
    a.think(2, "Reading results")
    rows = {r.get("uid"): r for r in ledger_rows()}
    for uid, proj, _ in handoffs:
        path = rows.get(uid, {}).get("result_path") or ""
        a.bash(f"head -3 {shlex.quote(path)}", show=f"cat projects/{proj}/results/{os.path.basename(os.path.dirname(path))}/result.md", secs=0.8)
    a.bash(f"skiff ledger report {plan}", secs=0.8)
    a.say(h["summary"])
    while True:
        a.next_prompt()
        a.think(1.5, "Checking")
        a.say(f"Plan {plan} is done and reported.")


# ---------------------------------------------------------------------------

def run(a):
    while True:
        prompt = a.next_prompt()
        h = HOSTS.get(HOST)
        if h and h["command"][:60] in prompt:
            admiral(a, prompt, h)
        elif "Hand-off " in prompt and os.path.basename(os.getcwd()) in PROJECTS:
            skipper(a, prompt, os.path.basename(os.getcwd()))
        else:
            proj, w = find_worker(prompt)
            if w:
                worker(a, prompt, w)
                continue
            a.think(2, "Reading")
            if "First steps" in prompt or "skill" in prompt.lower():
                a.say("Read the skill and the instructions. Ready.")
            elif prompt.startswith("[watch]"):
                a.say("Noted. Nothing to do.")
            else:
                a.say("Done.")
