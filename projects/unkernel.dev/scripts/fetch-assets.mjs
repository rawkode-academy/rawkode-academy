// Downloads the VM boot assets (BIOS + Linux kernel image) into public/vm and
// verifies their SHA-256, so the repository carries no binaries and a changed
// upstream file fails the build instead of shipping silently.
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const dir = join(import.meta.dirname, "..", "public", "vm");

const assets = [
	{
		file: "seabios.bin",
		url: "https://raw.githubusercontent.com/copy/v86/master/bios/seabios.bin",
		sha256: "73e3f359102e3a9982c35fce98eb7cd08f18303ac7f1ba6ebfbe6cdc1c244d98",
	},
	{
		file: "vgabios.bin",
		url: "https://raw.githubusercontent.com/copy/v86/master/bios/vgabios.bin",
		sha256: "a4bc0d80cc3ca028c73dafa8fee396b8d054ce87ebd8abfbd31b06b437607880",
	},
	{
		// Buildroot Linux 6.8, busybox userland, getty on the serial console.
		file: "buildroot-bzimage68.bin",
		url: "https://i.copy.sh/buildroot-bzimage68.bin",
		sha256: "507a759c70ab7a490a233be454d0b5b88bc667956a410b531cb4edc091e2eb1c",
	},
];

mkdirSync(dir, { recursive: true });

for (const { file, url, sha256 } of assets) {
	const path = join(dir, file);
	const sum = (b) => createHash("sha256").update(b).digest("hex");
	if (existsSync(path) && sum(readFileSync(path)) === sha256) continue;

	const res = await fetch(url);
	if (!res.ok) throw new Error(`${url}: HTTP ${res.status}`);
	const body = new Uint8Array(await res.arrayBuffer());
	if (sum(body) !== sha256) throw new Error(`${file}: checksum mismatch`);
	writeFileSync(path, body);
	console.log(`fetched ${file}`);
}
