// @vitest-environment node
import { existsSync, globSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, it } from "vitest";

const system = fileURLToPath(new URL("../styled-system", import.meta.url));

/** Node resolves no extensions, and apps that render or test on the server load these files with it. */
it("generates imports that Node can follow", () => {
	const lost = globSync("**/*.js", { cwd: system }).flatMap((file) => {
		const source = readFileSync(join(system, file), "utf8");
		return [...source.matchAll(/from\s*["'](\.[^"']+)["']/g)].filter((m) => !existsSync(join(system, dirname(file), m[1]!)) || !m[1]!.endsWith(".js")).map((m) => `${file} → ${m[1]}`);
	});
	expect(lost).toEqual([]);
});
