// `bun scripts/run-monitor.ts`
// Exits 1 with the problem printed last, 0 when healthy or not live yet.
import { problemWith, STATUS_URL, type Status } from "./monitor.ts";

let status: Status | undefined;
try {
  const response = await fetch(STATUS_URL, { signal: AbortSignal.timeout(30000) });
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  status = await response.json() as Status;
} catch (error) { console.log(`Reading ${STATUS_URL} failed (${error instanceof Error ? error.message : String(error)}); the Worker isn't live, not alerting.`); }

const problem = problemWith(status);
if (!problem) { console.log("Video updates are clean."); process.exit(0); }
console.error(`\nPROBLEM: ${problem}\n\nStatus: ${STATUS_URL}`);
process.exit(1);
