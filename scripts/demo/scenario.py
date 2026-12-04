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
# A worker's steps run this many times longer (demo.py --work).
WORK = float(os.environ.get("SKIFF_DEMO_WORK", "1") or 1)

# ---------------------------------------------------------------------------
# The story. One command per Host; each hands off to two project Skippers.
# ---------------------------------------------------------------------------

HOSTS = {
    "nimbus": {
        "command": "Ferrylight 4.2 ships Thursday. Customers need to export invoices to CSV: add it to the API and to the billing page, with tests, and tell me what is left.",
        "plan_title": "Invoice CSV export for 4.2",
        "intro": "Two pieces of work, one hand-off each:\n1. ledger-api: a CSV export endpoint, with tests.\n2. billing-web: an Export CSV button on the invoices page.",
        "handoffs": [
            ("ledger-api", "CSV export endpoint", "Add GET /invoices/export.csv to ledger-api: stream the rows as CSV, accept the same filters as GET /invoices, and add tests for an empty set, a large set and quoting."),
            ("billing-web", "Export button on invoices", "Add an Export CSV button to the invoices page in billing-web. It calls GET /invoices/export.csv with the page's current filters and downloads the file."),
        ],
        "summary": "Invoice CSV export is ready for 4.2.\n\n- ledger-api: GET /invoices/export.csv streams rows with the /invoices filters; 22 tests pass, 10k rows export in 0.8 s.\n- billing-web: Export CSV button on the invoices page, uses the current filters; tests and lint pass.\n\nLeft for you: merge the two branches together, and the release note line.",
    },
    "granite": {
        "command": "Since Kestrel 3.8.1 some Android users cannot log in, and tonight's migration window needs the ledger table split. Find and fix the login bug, and get migration 0042 ready and tried on staging.",
        "plan_title": "Kestrel login fix and migration 0042",
        "intro": "Two pieces of work, one hand-off each:\n1. kestrel-mobile: find and fix the Android login bug.\n2. kestrel-api: write migration 0042 and try it on staging.",
        "handoffs": [
            ("kestrel-mobile", "Android login fix", "Find why login fails for some Android users since 3.8.1, fix it, and add a regression test."),
            ("kestrel-api", "Migration 0042 on staging", "Write migration 0042 that splits ledger_entries into ledger_entries and ledger_postings, run it on staging, and report how long it took."),
        ],
        "summary": "Both pieces are done.\n\n- kestrel-mobile: the token refresh raced the login call on cold start; the refresh now waits for the login. Regression test added; 3.8.2 build is green.\n- kestrel-api: migration 0042 ran on staging in 41.7 s, 1,284,412 rows moved, row counts match. Ready for tonight's window.",
    },
    "lantern": {
        "command": "Publish the Q3 usage report for Brightwater: refresh the pipeline numbers, check them against Q2, and put the report on the docs site.",
        "plan_title": "Q3 usage report",
        "intro": "Two pieces of work, one hand-off each:\n1. usage-pipeline: rebuild the Q3 numbers and check them against Q2.\n2. docs-site: publish the report page.",
        "handoffs": [
            ("usage-pipeline", "Q3 aggregation", "Run the Q3 usage aggregation again from the raw events, compare the totals with Q2, and export q3_usage.csv."),
            ("docs-site", "Q3 report page", "Add the Q3 usage report page to docs-site from q3_usage.csv, with the monthly chart and the top regions table, and build the site."),
        ],
        "summary": "The Q3 usage report is live on the docs site.\n\n- usage-pipeline: Q3 totals rebuilt from raw events: 48.2M sessions, up 12.4% on Q2; no gaps found.\n- docs-site: /reports/q3-usage with the monthly chart and the top regions table; the site builds with no broken links.",
    },
}

# Each project Skipper starts these workers, one task each. Step times are
# script seconds; a worker's steps run SKIFF_DEMO_WORK times longer (demo.py
# --work), so a long run keeps the workers busy for minutes.
#
#   ("think", secs, verb)            the spinner, with a verb
#   ("say", text)                    a line of the agent's own text
#   ("read", path, lines)            a Read call
#   ("diff", path, line, [lines])    an Update call with its hunk: " ", "+", "-"
#   ("write", path, [lines])         a Write call for a new file
#   ("bash", cmd, output, secs)      a Bash call and its output
#   ("approve", cmd, why, tool, output, secs)  stops at an approval prompt
PROJECTS = {
    "ledger-api": {
        "plan": "Three workers: the endpoint, its tests, and the OpenAPI entry.",
        "report": "Hand-off done: GET /invoices/export.csv streams CSV with the /invoices filters. 26 tests pass, a 10k-row export takes 0.8 s, the OpenAPI spec lints clean.",
        "workers": [
            {
                "name": "csv export endpoint", "title": "Export endpoint",
                "task": "Add the route GET /invoices/export.csv in src/routes/invoices.ts. Stream the rows, and reuse the filter parsing of GET /invoices.",
                "steps": [
                    ("think", 3, "Reading"), ("read", "src/routes/invoices.ts", 184), ("read", "src/db/invoices.ts", 97),
                    ("think", 4, "Planning"),
                    ("say", "The list route parses filters in parseInvoiceQuery(). I'll reuse it and stream rows from the cursor query."),
                    ("diff", "src/routes/invoices.ts", 44, [
                        " router.get('/invoices', listInvoices);",
                        "+router.get('/invoices/export.csv', async (req, res) => {",
                        "+  const filters = parseInvoiceQuery(req.query);",
                        "+  res.type('text/csv').attachment(exportName(filters));",
                        "+  res.write(csvRow(INVOICE_COLUMNS));",
                        "+  for await (const row of cursorInvoices(filters)) res.write(csvRow(row));",
                        "+  res.end();",
                        "+});",
                    ]),
                    ("think", 3, "Writing"),
                    ("write", "src/csv.ts", [
                        "export function csvRow(values: unknown[]): string {",
                        "  return values.map(cell).join(',') + '\\r\\n';",
                        "}",
                        "",
                        "function cell(v: unknown): string {",
                        "  const s = v == null ? '' : String(v);",
                        "  return /[\",\\r\\n]/.test(s) ? `\"${s.replace(/\"/g, '\"\"')}\"` : s;",
                        "}",
                    ]),
                    ("think", 2, "Running"),
                    ("bash", "npm test -- invoices", "PASS  tests/invoices.test.ts (18 tests)\n  ✓ lists invoices by status (41 ms)\n  ✓ filters by customer and date (38 ms)\n  ✓ export.csv sends the header row (22 ms)\n  ✓ export.csv uses the list filters (35 ms)\n\nTests:       18 passed, 18 total\nTime:        4.12 s", 7),
                    ("think", 3, "Checking"),
                    ("bash", "npx tsc --noEmit", "(no output)", 4),
                ],
                "result": "GET /invoices/export.csv streams rows through the cursor query, with the filters of GET /invoices. csvRow() quotes commas, quotes and newlines. 18 tests pass, tsc is clean.",
            },
            {
                "name": "csv export tests", "title": "Export tests",
                "task": "Write tests for GET /invoices/export.csv: an empty set, 10,000 rows, one filter, and values with commas and quotes.",
                "steps": [
                    ("think", 3, "Reading"), ("read", "tests/invoices.test.ts", 212), ("read", "tests/helpers/seed.ts", 64),
                    ("think", 4, "Writing tests"),
                    ("write", "tests/invoices.export.test.ts", [
                        "import { seedInvoices, get } from './helpers';",
                        "",
                        "describe('GET /invoices/export.csv', () => {",
                        "  it('gives only the header for an empty set', async () => {",
                        "    const res = await get('/invoices/export.csv?status=void');",
                        "    expect(res.text.trim().split('\\r\\n')).toHaveLength(1);",
                        "  });",
                        "",
                        "  it('streams 10,000 rows', async () => {",
                        "    await seedInvoices(10_000);",
                        "    const res = await get('/invoices/export.csv');",
                        "    expect(res.text.split('\\r\\n')).toHaveLength(10_002);",
                        "  });",
                        "",
                        "  it('escapes commas and quotes', async () => {",
                        "    await seedInvoices(1, { customer: 'Hale, \"North\" Ltd' });",
                        "    const res = await get('/invoices/export.csv');",
                        "    expect(res.text).toContain('\"Hale, \"\"North\"\" Ltd\"');",
                        "  });",
                        "});",
                    ]),
                    ("think", 2, "Running"),
                    ("bash", "npm test -- export", "FAIL  tests/invoices.export.test.ts\n  ✓ gives only the header for an empty set (31 ms)\n  ✓ streams 10,000 rows (812 ms)\n  ✕ escapes commas and quotes (14 ms)\n\n  Expected substring: \"\\\"Hale, \\\"\\\"North\\\"\\\" Ltd\\\"\"\n  Received string:    \"...,Hale, \\\"North\\\" Ltd,...\"\n\nTests:       1 failed, 2 passed, 3 total", 6),
                    ("think", 4, "Investigating"),
                    ("say", "The route writes the customer name before csvRow() sees it: exportName() builds the row by hand. It should go through csvRow()."),
                    ("diff", "src/routes/invoices.ts", 52, [
                        "   for await (const row of cursorInvoices(filters)) {",
                        "-    res.write(`${row.id},${row.customer},${row.total}\\r\\n`);",
                        "+    res.write(csvRow([row.id, row.customer, row.total, row.status]));",
                        "   }",
                    ]),
                    ("think", 2, "Running"),
                    ("bash", "npm test -- export", "PASS  tests/invoices.export.test.ts\n  ✓ gives only the header for an empty set (29 ms)\n  ✓ streams 10,000 rows (798 ms)\n  ✓ filters by status (44 ms)\n  ✓ escapes commas and quotes (12 ms)\n\nTests:       4 passed, 4 total\nTime:        2.31 s", 6),
                ],
                "result": "4 tests in tests/invoices.export.test.ts: empty set, 10k rows (0.8 s), status filter, quoting. The quoting test caught a hand-built row in the route; it now goes through csvRow(). All pass.",
            },
            {
                "name": "openapi entry", "title": "OpenAPI entry",
                "task": "Add GET /invoices/export.csv to openapi.yaml with its query parameters and the text/csv response, and lint the spec.",
                "steps": [
                    ("think", 3, "Reading"), ("read", "openapi.yaml", 1240),
                    ("think", 5, "Writing"),
                    ("diff", "openapi.yaml", 318, [
                        "   /invoices:",
                        "     $ref: './paths/invoices.yaml'",
                        "+  /invoices/export.csv:",
                        "+    get:",
                        "+      summary: Export invoices as CSV",
                        "+      parameters:",
                        "+        - $ref: '#/components/parameters/InvoiceStatus'",
                        "+        - $ref: '#/components/parameters/DateRange'",
                        "+      responses:",
                        "+        '200':",
                        "+          content: { text/csv: { schema: { type: string } } }",
                    ]),
                    ("think", 3, "Running"),
                    ("bash", "npx redocly lint openapi.yaml", "validating openapi.yaml...\nopenapi.yaml: validated in 412ms\n\nWoohoo! Your API description is valid. 🎉", 5),
                    ("think", 4, "Checking"),
                    ("bash", "npm run docs:build", "> ledger-api@4.2.0 docs:build\n> redocly build-docs openapi.yaml -o dist/api.html\n\n🎉 bundled successfully in: dist/api.html (1.9 MiB)", 6),
                ],
                "result": "openapi.yaml has GET /invoices/export.csv with the status and date filters and a text/csv response. The spec lints clean and the docs build.",
            },
        ],
    },
    "billing-web": {
        "plan": "Two workers: the button, and an end-to-end test for the download.",
        "report": "Hand-off done: the invoices page has an Export CSV button that downloads with the current filters. Unit and end-to-end tests pass.",
        "workers": [
            {
                "name": "export csv button", "title": "Export CSV button",
                "task": "Add an Export CSV button to src/pages/Invoices.tsx. It calls /invoices/export.csv with the current filters and saves the file.",
                "steps": [
                    ("think", 3, "Reading"), ("read", "src/pages/Invoices.tsx", 241), ("read", "src/api/invoices.ts", 63),
                    ("think", 4, "Planning"),
                    ("say", "The filters live in useInvoiceFilters(). The button builds the same query string and fetches the CSV as a blob."),
                    ("diff", "src/api/invoices.ts", 17, [
                        " export const listInvoices = (f: InvoiceFilters) => api.get('/invoices', { params: f });",
                        "+",
                        "+export async function exportInvoices(f: InvoiceFilters) {",
                        "+  const res = await api.get('/invoices/export.csv', { params: f, responseType: 'blob' });",
                        "+  saveAs(res.data, `invoices-${today()}.csv`);",
                        "+}",
                    ]),
                    ("diff", "src/pages/Invoices.tsx", 88, [
                        "       <Toolbar>",
                        "         <StatusFilter value={filters.status} onChange={setStatus} />",
                        "+        <Button onClick={() => exportInvoices(filters)} icon={<Download />}>",
                        "+          Export CSV",
                        "+        </Button>",
                        "       </Toolbar>",
                    ]),
                    ("think", 3, "Running"),
                    ("bash", "pnpm test -- Invoices", " ✓ src/pages/Invoices.test.tsx (9 tests) 1.31s\n   ✓ shows the Export CSV button\n   ✓ sends the current filters\n\n Test Files  1 passed (1)\n      Tests  9 passed (9)\n   Duration  2.84s", 6),
                    ("think", 3, "Checking"),
                    ("bash", "pnpm lint", "✔ No lint errors", 4),
                ],
                "result": "Export CSV button on the invoices page; exportInvoices() sends the current filters and saves invoices-YYYY-MM-DD.csv. 9 tests and lint pass.",
            },
            {
                "name": "export e2e test", "title": "Export end-to-end test",
                "task": "Add a Playwright test: filter the invoices page by status, press Export CSV, and check the downloaded file's rows.",
                "steps": [
                    ("think", 4, "Reading"), ("read", "e2e/invoices.spec.ts", 96), ("read", "playwright.config.ts", 41),
                    ("think", 5, "Writing tests"),
                    ("write", "e2e/export.spec.ts", [
                        "test('exports the filtered invoices', async ({ page }) => {",
                        "  await page.goto('/invoices?status=paid');",
                        "  const [file] = await Promise.all([",
                        "    page.waitForEvent('download'),",
                        "    page.getByRole('button', { name: 'Export CSV' }).click(),",
                        "  ]);",
                        "  const rows = (await readFile(await file.path(), 'utf8')).trim().split('\\n');",
                        "  expect(rows[0]).toBe('id,customer,total,status');",
                        "  expect(rows.slice(1).every(r => r.endsWith(',paid'))).toBe(true);",
                        "});",
                    ]),
                    ("think", 3, "Running"),
                    ("bash", "pnpm exec playwright test e2e/export.spec.ts", "Running 3 tests using 3 workers\n\n  ✓  1 [chromium] › export.spec.ts:3 › exports the filtered invoices (2.4s)\n  ✓  2 [firefox] › export.spec.ts:3 › exports the filtered invoices (3.1s)\n  ✓  3 [webkit] › export.spec.ts:3 › exports the filtered invoices (2.9s)\n\n  3 passed (5.6s)", 9),
                ],
                "result": "e2e/export.spec.ts filters by status, downloads the CSV and checks every row. Passes on chromium, firefox and webkit.",
            },
        ],
    },
    "kestrel-mobile": {
        "plan": "Three workers: one finds and fixes the bug, one reproduces the cold start on devices, one reads the crash logs.",
        "report": "Hand-off done: on a cold start the token refresh raced the login request. The refresh now waits for the login. Reproduced on 4 devices before, 0 after. Regression test added, the 3.8.2 build is green.",
        "workers": [
            {
                "name": "android login bug", "title": "Android login bug",
                "task": "Find why login fails for some Android users since 3.8.1. Fix it and add a regression test.",
                "steps": [
                    ("think", 3, "Reading"),
                    ("bash", "git log --oneline v3.8.0..v3.8.1 -- app/src/auth", "a41c9e2 Refresh tokens on app start\n7d02b13 Move session store to DataStore\n19be0f4 Bump okhttp to 4.12", 2),
                    ("read", "app/src/auth/SessionManager.kt", 156), ("read", "app/src/auth/TokenRefresher.kt", 88),
                    ("think", 6, "Investigating"),
                    ("say", "Found it: since a41c9e2 the refresher runs on app start. On a cold start it can send the old refresh token while the login call is still in flight, and the server revokes the new session."),
                    ("diff", "app/src/auth/TokenRefresher.kt", 31, [
                        "     suspend fun refreshIfStale() {",
                        "-        if (!store.isStale()) return",
                        "+        loginGate.await() // do not refresh while a login is in flight",
                        "+        if (!store.isStale()) return",
                        "         val token = store.refreshToken() ?: return",
                    ]),
                    ("think", 3, "Writing tests"),
                    ("write", "app/src/test/auth/ColdStartLoginTest.kt", [
                        "class ColdStartLoginTest {",
                        "    @Test",
                        "    fun `refresh waits for an in-flight login`() = runTest {",
                        "        val api = FakeAuthApi(loginDelay = 300.milliseconds)",
                        "        val session = SessionManager(api, FakeStore(stale = true))",
                        "        launch { session.login(\"ana@example.test\", \"pw\") }",
                        "        session.refresher.refreshIfStale()",
                        "        assertEquals(listOf(\"login\", \"refresh\"), api.calls)",
                        "    }",
                        "}",
                    ]),
                    ("think", 3, "Running"),
                    ("bash", "./gradlew testDebugUnitTest --tests '*auth*'", "> Task :app:compileDebugKotlin\n> Task :app:testDebugUnitTest\n\nColdStartLoginTest > refresh waits for an in-flight login PASSED\nSessionManagerTest > 11 tests PASSED\nTokenRefresherTest > 6 tests PASSED\n\nBUILD SUCCESSFUL in 38s\n27 actionable tasks: 6 executed, 21 up-to-date", 9),
                ],
                "result": "Cause: a41c9e2 made TokenRefresher run on app start; on a cold start it raced the login call and the server revoked the new session. Fix: the refresher waits for loginGate. ColdStartLoginTest guards it; the auth tests pass.",
            },
            {
                "name": "cold start repro", "title": "Cold-start repro on devices",
                "task": "Reproduce the Android login failure on the device farm: cold start, log in, check the session. Run it on 3.8.1 and on the fix branch.",
                "steps": [
                    ("think", 3, "Reading"), ("read", "scripts/farm/cold_start_login.sh", 58),
                    ("think", 3, "Running"),
                    ("bash", "scripts/farm/cold_start_login.sh --build 3.8.1 --runs 20", "device               runs  failed\nPixel 6 (14)           20       7\nPixel 8 (15)           20       5\nGalaxy A54 (14)        20       9\nMoto G Power (13)      20      11\n\n32 of 80 cold starts lost the session", 12),
                    ("think", 4, "Investigating"),
                    ("say", "32 of 80 cold starts fail on 3.8.1. The slower devices fail more, as a race would. Now the fix branch."),
                    ("think", 3, "Running"),
                    ("bash", "scripts/farm/cold_start_login.sh --build fix/refresh-waits-for-login --runs 20", "device               runs  failed\nPixel 6 (14)           20       0\nPixel 8 (15)           20       0\nGalaxy A54 (14)        20       0\nMoto G Power (13)      20       0\n\n0 of 80 cold starts lost the session", 12),
                ],
                "result": "Device farm, 20 cold starts per device: 3.8.1 loses the session in 32 of 80 runs (worst on Moto G Power, 11 of 20). The fix branch: 0 of 80.",
            },
            {
                "name": "login crash logs", "title": "Crash log check",
                "task": "Read the last 7 days of Android crash and auth error logs since 3.8.1, and say which errors belong to the login failure.",
                "steps": [
                    ("think", 3, "Reading"),
                    ("bash", "crashctl query --app kestrel-android --since 7d --version 3.8.1 --group-by error", "count  error\n 4188  AuthError: refresh_token_revoked\n  913  SessionMissing on HomeViewModel.init\n  211  SocketTimeoutException\n   38  IllegalStateException: Fragment not attached", 5),
                    ("think", 4, "Investigating"),
                    ("bash", "crashctl query --app kestrel-android --since 7d --error refresh_token_revoked --field ms_since_launch --histogram", "ms since launch   count\n     0 –  500      1302\n   500 – 1000      2241\n  1000 – 2000       597\n  2000 +             48", 5),
                    ("say", "Most refresh_token_revoked errors come in the first second after launch: that is the cold-start race. SessionMissing follows from it. The timeouts are older and not related."),
                    ("think", 4, "Writing"),
                    ("write", "notes/3.8.1-login-errors.md", [
                        "# 3.8.1 login errors (7 days)",
                        "",
                        "- refresh_token_revoked: 4,188, 85% in the first second after launch. The cold-start race.",
                        "- SessionMissing on HomeViewModel.init: 913. Follows from the revoked session.",
                        "- SocketTimeoutException: 211. Same rate as 3.8.0, not related.",
                    ]),
                    ("think", 4, "Checking"),
                ],
                "result": "4,188 refresh_token_revoked errors in 7 days, 85% within one second of launch: the cold-start race. 913 SessionMissing errors follow from it. Timeouts are unrelated. Notes in notes/3.8.1-login-errors.md.",
            },
        ],
    },
    "kestrel-api": {
        "plan": "Two workers: one writes migration 0042 and runs it on staging, one writes the backfill check.",
        "report": "Hand-off done: migration 0042 ran on staging in 41.7 s. 1,284,412 rows moved into ledger_postings, and the backfill check finds the totals equal.",
        "workers": [
            {
                "name": "migration 0042", "title": "Migration 0042 dry run",
                "task": "Write migration 0042 that splits ledger_entries into ledger_entries and ledger_postings. Test it locally, then run it on staging and report the time and row counts.",
                "steps": [
                    ("think", 3, "Reading"), ("read", "db/schema.sql", 412), ("read", "migrations/0041_add_currency.sql", 38),
                    ("think", 4, "Writing the migration"),
                    ("write", "migrations/0042_split_ledger_entries.sql", [
                        "BEGIN;",
                        "CREATE TABLE ledger_postings (",
                        "  id          bigserial PRIMARY KEY,",
                        "  entry_id    bigint NOT NULL REFERENCES ledger_entries(id),",
                        "  account_id  bigint NOT NULL,",
                        "  amount      numeric(18,2) NOT NULL,",
                        "  currency    char(3) NOT NULL",
                        ");",
                        "INSERT INTO ledger_postings (entry_id, account_id, amount, currency)",
                        "  SELECT id, account_id, amount, currency FROM ledger_entries;",
                        "ALTER TABLE ledger_entries DROP COLUMN account_id, DROP COLUMN amount;",
                        "CREATE INDEX ledger_postings_entry_id ON ledger_postings (entry_id);",
                        "COMMIT;",
                    ]),
                    ("think", 3, "Running"),
                    ("bash", "make test-migrations", "migrate 0041 → 0042 on a scratch database ... ok (1.8 s)\nrollback 0042 ... ok (0.9 s)\nmigrate 0041 → 0042 again ... ok (1.7 s)\nrow counts match (1,000 sample rows)", 6),
                    ("say", "The migration and its rollback pass locally. Now it runs on staging."),
                    ("approve", "psql \"$STAGING_DATABASE_URL\" -f migrations/0042_split_ledger_entries.sql", "Apply migration 0042 to the staging database", "psql",
                     "BEGIN\nCREATE TABLE\nINSERT 0 1284412\nALTER TABLE\nCREATE INDEX\nCOMMIT\nTime: 41712.338 ms (00:41.712)", 9),
                    ("bash", "psql \"$STAGING_DATABASE_URL\" -c 'select count(*) from ledger_postings'", " count\n---------\n 1284412\n(1 row)", 2),
                    ("think", 3, "Checking"),
                ],
                "result": "migrations/0042_split_ledger_entries.sql with a rollback. Staging: 41.7 s, 1,284,412 rows moved to ledger_postings, counts match ledger_entries.",
            },
            {
                "name": "postings backfill check", "title": "Backfill check",
                "task": "Write scripts/check_postings.py: compare per-account totals in ledger_entries before 0042 with ledger_postings after it. Run it on a local copy of staging.",
                "steps": [
                    ("think", 4, "Reading"), ("read", "scripts/check_balances.py", 77), ("read", "db/schema.sql", 412),
                    ("think", 5, "Writing"),
                    ("write", "scripts/check_postings.py", [
                        "\"\"\"Per-account totals before and after migration 0042 must be equal.\"\"\"",
                        "BEFORE = \"SELECT account_id, currency, sum(amount) FROM snap.ledger_entries GROUP BY 1, 2\"",
                        "AFTER = \"SELECT account_id, currency, sum(amount) FROM ledger_postings GROUP BY 1, 2\"",
                        "",
                        "def main(db):",
                        "    before, after = dict(rows(db, BEFORE)), dict(rows(db, AFTER))",
                        "    diff = {k: (before.get(k), after.get(k)) for k in before.keys() | after.keys()",
                        "            if before.get(k) != after.get(k)}",
                        "    print(f\"{len(before)} accounts, {len(diff)} differ\")",
                        "    return 1 if diff else 0",
                    ]),
                    ("think", 3, "Running"),
                    ("bash", "python scripts/check_postings.py --db staging-copy", "loading snapshot snap.ledger_entries ... 1,284,412 rows\napplying 0042 ... ok (38.2 s)\n18,377 accounts, 0 differ\ntotals: 41,982,113.07 USD · 6,203,558.40 EUR · 912,004.15 GBP", 11),
                    ("think", 3, "Checking"),
                ],
                "result": "scripts/check_postings.py compares per-account totals before and after 0042. On a staging copy: 18,377 accounts, 0 differ.",
            },
        ],
    },
    "usage-pipeline": {
        "plan": "Two workers: one reruns the aggregation, one compares it with Q2.",
        "report": "Hand-off done: Q3 has 48.2M sessions, up 12.4% on Q2. No missing days. q3_usage.csv is exported.",
        "workers": [
            {
                "name": "q3 aggregation", "title": "Q3 aggregation",
                "task": "Run the Q3 usage aggregation again from the raw events, check for missing days, and export q3_usage.csv.",
                "steps": [
                    ("think", 3, "Reading"), ("read", "jobs/aggregate_usage.py", 132), ("read", "jobs/config/quarters.yaml", 24),
                    ("think", 2, "Running"),
                    ("bash", "python jobs/aggregate_usage.py --quarter 2026Q3", "reading events 2026-07-01..2026-09-30\n  july       15,804,118 sessions\n  august     16,092,551 sessions\n  september  16,316,235 sessions\n92 days, 0 missing\nsessions 48,212,904\nactive accounts 18,377\nwrote out/q3_usage.csv (1,104 rows)", 14),
                    ("think", 3, "Checking"),
                    ("bash", "python jobs/check_gaps.py out/q3_usage.csv", "92 of 92 days present\nno region with a zero day\nmax day-over-day change: +4.1% (2026-09-01)", 4),
                ],
                "result": "Q3 rebuilt from raw events: 48,212,904 sessions, 18,377 active accounts. 92 of 92 days present. out/q3_usage.csv has 1,104 rows.",
            },
            {
                "name": "q2 comparison", "title": "Q2 comparison",
                "task": "Compare the Q3 usage totals with Q2 by region and by plan, and flag any change above 25%.",
                "steps": [
                    ("think", 4, "Reading"), ("read", "jobs/compare.py", 88),
                    ("think", 3, "Running"),
                    ("bash", "python jobs/compare.py 2026Q2 2026Q3 --by region", "region          Q2           Q3        change\nnorth-america   19,402,113   21,377,045   +10.2%\neurope          14,118,560   15,904,212   +12.6%\nasia-pacific     6,977,804    8,402,330   +20.4%\nlatin-america    2,391,077    2,529,317    +5.8%\ntotal           42,889,554   48,212,904   +12.4%", 10),
                    ("think", 3, "Running"),
                    ("bash", "python jobs/compare.py 2026Q2 2026Q3 --by plan --flag 25", "plan        change\nfree         +8.9%\nteam        +14.2%\nbusiness    +16.0%\nenterprise  +27.3%  ⚑ above 25%", 8),
                    ("say", "Enterprise is up 27.3%: two new accounts in August explain it. Everything else is within 25%."),
                    ("think", 3, "Writing"),
                ],
                "result": "Q3 vs Q2: +12.4% sessions overall; asia-pacific +20.4% leads. Only enterprise is above 25% (+27.3%), from two new accounts in August.",
            },
        ],
    },
    "docs-site": {
        "plan": "Two workers: one writes the report page, one builds the monthly chart.",
        "report": "Hand-off done: /reports/q3-usage has the monthly chart and the top regions table. The site builds with no broken links.",
        "workers": [
            {
                "name": "q3 report page", "title": "Q3 report page",
                "task": "Add the page reports/q3-usage.md from q3_usage.csv, with the top regions table and the Q2 comparison, and build the site.",
                "steps": [
                    ("think", 3, "Reading"), ("read", "reports/q2-usage.md", 74), ("read", "data/q3_usage.csv", 1104),
                    ("think", 5, "Writing"),
                    ("write", "reports/q3-usage.md", [
                        "---",
                        "title: Q3 2026 usage",
                        "---",
                        "",
                        "# Q3 2026 usage",
                        "",
                        "Brightwater had 48.2M sessions in Q3, up 12.4% on Q2.",
                        "",
                        "<UsageChart quarter=\"2026Q3\" />",
                        "",
                        "| Region | Sessions | vs Q2 |",
                        "|---|---|---|",
                        "| North America | 21.4M | +10.2% |",
                        "| Europe | 15.9M | +12.6% |",
                    ]),
                    ("think", 3, "Running"),
                    ("bash", "npm run build", "building 214 pages\n  ✓ reports/q2-usage\n  ✓ reports/q3-usage\n✓ link check: 0 broken\nbuilt in 9.8s", 8),
                    ("think", 2, "Checking"),
                ],
                "result": "reports/q3-usage.md: top regions table and the Q2 comparison, with the monthly chart. The site builds; the link check finds 0 broken links.",
            },
            {
                "name": "monthly usage chart", "title": "Monthly chart",
                "task": "Make components/UsageChart.astro take a quarter and draw monthly sessions from the CSV, with Q2 as a faint line behind.",
                "steps": [
                    ("think", 3, "Reading"), ("read", "components/UsageChart.astro", 51),
                    ("think", 5, "Writing"),
                    ("diff", "components/UsageChart.astro", 4, [
                        "-const { months } = Astro.props;",
                        "+const { quarter } = Astro.props;",
                        "+const months = await monthlySessions(quarter);",
                        "+const prev = await monthlySessions(previousQuarter(quarter));",
                        " ---",
                        " <svg viewBox=\"0 0 640 240\" role=\"img\">",
                        "+  <Line points={prev} class=\"faint\" />",
                        "   <Line points={months} />",
                    ]),
                    ("think", 3, "Running"),
                    ("bash", "npm run test -- UsageChart", " ✓ components/UsageChart.test.ts (5)\n   ✓ draws three months for a quarter\n   ✓ draws the previous quarter faint\n\n Test Files  1 passed (1)\n      Tests  5 passed (5)", 6),
                    ("think", 3, "Checking"),
                    ("bash", "npm run build -- --filter reports", "building 2 pages\n  ✓ reports/q2-usage\n  ✓ reports/q3-usage\nbuilt in 2.1s", 4),
                ],
                "result": "UsageChart takes a quarter, reads the monthly sessions from the CSV and draws the previous quarter as a faint line. 5 tests pass, the report pages build.",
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


def put(cwd, path, lines):
    """Writes the lines into the project, so the Changes list shows the file."""
    full = os.path.join(cwd, path)
    new = not os.path.exists(full)
    os.makedirs(os.path.dirname(full), exist_ok=True)
    with open(full, "a") as f:
        f.write("\n".join(lines) + "\n")
    return new


def step(a, s, cwd, k=1.0):
    """Plays one step. `k` stretches its time (a worker's steps take WORK)."""
    kind = s[0]
    if kind == "think":
        a.think(s[1] * k, s[2])
    elif kind == "say":
        a.say(s[1])
    elif kind == "read":
        a.tool("Read", s[1], f"Read {s[2]} lines", secs=1.2 * k)
    elif kind == "diff":
        path, line, lines = s[1], s[2], s[3]
        put(cwd, path, [l[1:] for l in lines if l[0] != "-"])
        a.tool("Update", path, secs=2.0 * k)
        a.add("diff", (path, line, lines))
    elif kind == "write":
        path, lines = s[1], s[2]
        put(cwd, path, lines)
        a.tool("Write", path, secs=2.0 * k)
        a.add("new", (path, lines))
    elif kind == "bash":
        a.tool("Bash", s[1], None, secs=s[3] * k)
        a.add("out", s[2])
    elif kind == "approve":
        cmd, why, tool, out, secs = s[1], s[2], s[3], s[4], s[5]
        if a.approve(cmd, why, tool):
            a.think(secs * k, "Running")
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
        if not step(a, s, cwd, WORK):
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
                     show=f"skiff new --agent claude --name \"{w['name']}\"", brief=f"started {w['name']}", secs=1).stdout
        sid = out.strip().split()[-1] if out.strip() else ""
        a.bash(f"skiff wait {sid} --for idle --timeout 40", secs=0.5, hide=True)
        out = a.bash(
            f"skiff ledger add --pane {sid} --task {shlex.quote(w['task'])} --title {shlex.quote(w['title'])} --parent {hid} --send --enter",
            show=f"skiff ledger add --pane {sid[:8]} --title \"{w['title']}\" --send",
            brief=f"task sent to {w['name']}", secs=1).stdout
        tasks.append((field(out, "uid"), field(out, "result"), sid, w))
    names = ", ".join(w["name"] for _, _, _, w in tasks)
    a.say(f"Started {len(tasks)} {'worker' if len(tasks) == 1 else 'workers'}: {names}. I'll wait for them and report the hand-off.")

    def ended():
        return sum(1 for _, r, _, _ in tasks if r and os.path.exists(r))

    # The Skipper stays in its turn on `skiff wait` while its workers run.
    ids = " ".join(sid[:8] for _, _, sid, _ in tasks)
    a.add("tool", ("Bash", f"skiff wait {ids} --for done"))
    while ended() < len(tasks):
        a.think(2, f"Waiting on {len(tasks) - ended()} of {len(tasks)}")
    a.add("out", f"{len(tasks)} of {len(tasks)} tasks ended")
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
                 show=f"skiff ledger add --plan --title \"{h['plan_title']}\"", secs=1,
                 brief=lambda o: f"plan {field(o, 'uid')}").stdout
    plan = field(out, "uid")
    handoffs = []
    for proj, title, task in h["handoffs"]:
        a.think(2, "Handing off")
        out = a.bash(f"skiff ledger handoff {proj} {shlex.quote(task)} --title {shlex.quote(title)} --parent {plan}",
                     show=f"skiff ledger handoff {proj} --title \"{title}\"", secs=1,
                     brief=lambda o, proj=proj: f"hand-off {field(o, 'uid')} · started the {proj} Skipper").stdout
        handoffs.append((field(out, "uid"), proj, title))
    projs = " and ".join(p for _, p, _ in handoffs)
    a.say(f"Handed off to the {projs} Skippers. I'll report when both are done.")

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
    a.bash(f"skiff ledger report {plan}", secs=0.8, brief=f"plan {plan} reported")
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
