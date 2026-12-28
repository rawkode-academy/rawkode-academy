// `node --experimental-transform-types scripts/run-monitor.ts sync|drift`
// Exits 1 with the problem printed last, 0 when healthy.
import { monitors, STATUS_URL, type Status } from "./monitor.ts";

const kind = process.argv[2] as keyof typeof monitors | undefined;
if (!kind || !(kind in monitors)) { console.error("usage: run-monitor.ts sync|drift"); process.exit(2); }

let status: Status | undefined;
try {
  const response = await fetch(STATUS_URL, { signal: AbortSignal.timeout(30000) });
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  status = await response.json() as Status;
} catch (error) { console.error(`Reading ${STATUS_URL} failed: ${error instanceof Error ? error.message : String(error)}`); }

// The drift monitor has nothing to say when the status can't be read: the sync monitor reports that.
const problem = monitors[kind](status);
if (!problem) { console.log(`${kind}: healthy`); process.exit(0); }
console.error(`\nPROBLEM (${kind}): ${problem}\n\nStatus: ${STATUS_URL}`);
process.exit(1);
