/** The words of a Skipper Remove that the Host refused (#307), for Settings › Skippers and the Remove project dialog. */
import { t } from "../i18n";
import { scopeName } from "../workspace/model";

/** The word for one refusal. */
export function refusal(scope: string, why: string): string {
  const name = scopeName(scope);
  const key = why === "running" ? "skipper.refusedRunning" : why === "open_work" ? "skipper.refusedOpen" : why === "no_sessions" ? "skipper.refusedNoSessions" : why === "no_ledger" ? "skipper.refusedNoLedger" : null;
  return key ? t(key, { name }) : t("skipper.refusedOther", { name, error: why });
}
