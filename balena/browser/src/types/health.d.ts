// Health of the kiosk's data sources, for the warnings page and the warning chip.
// The data sidecar serves the same shapes on GET /health (balena/data/src/health.rs);
// window.KioskHealth (src/health.ts) merges that with sources the page fetches itself.

/** "soon": degraded or failing on and off. "needs_you": broken until someone acts. */
type KioskSeverity = "soon" | "needs_you";

type KioskHealthState = "ok" | "starting" | KioskSeverity;

/** What to do about an issue. kind "cli" means `kiosk-creds login <service>` on your computer. */
interface KioskFix {
  readonly kind: "cli" | "text";
  readonly service?: string;
  readonly text?: string;
}

interface KioskIssue {
  /** Short stable word: login_needed, stale, poll_failing, budget_low, ... */
  readonly code: string;
  readonly severity: KioskSeverity;
  readonly title: string;
  /** ISO time the issue was first seen; kept until it clears. */
  readonly since: string;
  readonly detail?: string;
  readonly fix?: KioskFix;
}

/** An issue as a source reports it; KioskHealth adds `since`. */
type KioskIssueInput = Omit<KioskIssue, "since">;

/** Mirrors SourceHealth in balena/data/src/health.rs; the sidecar leaves out null fields. */
interface KioskSourceHealth {
  readonly source: string;
  readonly label: string;
  readonly state: KioskHealthState;
  readonly last_ok_at?: string | null;
  readonly last_attempt_at?: string | null;
  readonly next_poll_at?: string | null;
  readonly stale_after_s?: number;
  readonly auth?: { readonly issued_at: string };
  readonly issues: readonly KioskIssue[];
}

interface KioskHealthReport {
  readonly checked_at: string;
  readonly sources: readonly KioskSourceHealth[];
}

/** How a page-side source describes itself to KioskHealth.source(). */
interface KioskSourceDef {
  /** Stable id, e.g. "tfl". Calling source() again with the same id returns the same reporter. */
  readonly source: string;
  readonly label: string;
  /** Data older than this is stale. */
  readonly staleAfterMs: number;
}

/**
 * What a page-side source (a tile fetching an API itself) calls to report health.
 * The common checks match the sidecar's: two failed updates in a row, stale data,
 * no data since the page loaded. Anything else goes through issues().
 */
interface KioskHealthReporter {
  /** An update succeeded: clears failures and staleness. */
  ok(): void;
  /** An update failed. `reason` is short and must not contain secrets or URLs with keys. */
  failed(reason: string): void;
  /** Replace this source's own issues (e.g. a budget running low). [] clears them. */
  issues(list: readonly KioskIssueInput[]): void;
}

interface KioskHealthApi {
  source(def: KioskSourceDef): KioskHealthReporter;
  /** The merged report: sidecar sources plus page-side ones. */
  report(): KioskHealthReport;
}

interface WindowEventMap {
  /** Fired on window whenever the merged health report changes. */
  "kiosk:health": CustomEvent<KioskHealthReport>;
}

interface Window {
  KioskHealth?: KioskHealthApi;
}
