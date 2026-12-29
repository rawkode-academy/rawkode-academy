import { execFileSync } from "node:child_process";

// A full CUE export can take longer than a single test on a busy runner.
// Evaluate this checkout once per process. Give each suite its own parsed
// copy, so an assertion that sorts an array cannot change another suite.
const cue = Bun.which("cue");
if (!cue) throw new Error("Install cue to check the Academy pipelines");
export const projectJSON = execFileSync(cue, ["export", ".:cuenv"], {
	cwd: import.meta.dir,
	encoding: "utf8",
	maxBuffer: 4 * 1024 * 1024,
	timeout: 120_000,
});
