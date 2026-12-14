// Trusted sidecar configuration only. Never run a command from a tool input,
// a Git checkout or the runner's credential.helper settings.
import { spawnSync } from "node:child_process";
import { lstatSync, realpathSync } from "node:fs";
import { isAbsolute, join } from "node:path";
import { z } from "zod";

const credential = z.object({
	secret: z.string().regex(/^tartan_git_[A-Za-z0-9_-]{43}$/),
	expires_at: z.number().int().positive(),
});

export function gitCache(directory) {
	if (!directory) return;
	const stat = lstatSync(directory);
	if (
		!isAbsolute(directory) ||
		realpathSync(directory) !== directory ||
		!stat.isDirectory() ||
		stat.uid !== process.getuid() ||
		(stat.mode & 0o077) !== 0
	)
		throw new Error(
			"Git cache requires a private directory owned by this user",
		);

	return (cloneUrl, response) => {
		const { secret, expires_at } = credential.parse(response);
		const seconds = Math.min(300, Math.floor((expires_at - Date.now()) / 1000));
		if (seconds < 1) throw new Error("Expired Git credential");
		const { status } = spawnSync(
			"git",
			[
				"credential-cache",
				"--socket=" + join(directory, "socket"),
				"--timeout=" + seconds,
				"store",
			],
			{
				cwd: "/",
				env: {
					PATH: process.env.PATH,
					HOME: directory,
					GIT_CONFIG_NOSYSTEM: "1",
					GIT_CONFIG_GLOBAL: "/dev/null",
				},
				input:
					"url=" +
					cloneUrl +
					"\nusername=tartan\npassword=" +
					secret +
					"\npassword_expiry_utc=" +
					Math.floor(expires_at / 1000) +
					"\n\n",
				stdio: ["pipe", "ignore", "ignore"],
				timeout: 5000,
			},
		);
		if (status !== 0) throw new Error("Git cache unavailable");
		return expires_at;
	};
}
