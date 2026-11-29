import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { V86 } from "v86";
import wasmUrl from "v86/build/v86.wasm?url";
import "./style.css";
import { resolve } from "./environments";

const params = new URLSearchParams(location.search);
const slug = params.get("video");
const embed = params.get("embed") === "1";
const { env, known } = resolve(slug);

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

document.body.classList.toggle("embed", embed);
$("video-title").textContent = env.title;
if (slug && known) {
	const link = $<HTMLAnchorElement>("video-link");
	link.href = `https://rawkode.academy/watch/${encodeURIComponent(slug)}`;
	link.hidden = false;
}
$("start-note").textContent = known
	? "Downloads about 10 MB, then boots in a few seconds."
	: "No environment is attached to this video yet, so you get the default sandbox.";

const term = new Terminal({
	cursorBlink: true,
	convertEol: false,
	fontSize: 14,
	fontFamily: "ui-monospace, SFMono-Regular, Menlo, Consolas, monospace",
	theme: { background: "#0b1020", foreground: "#d7e0f5", cursor: "#00e5a8" },
});
const fit = new FitAddon();
term.loadAddon(fit);
term.open($("terminal"));
fit.fit();
new ResizeObserver(() => fit.fit()).observe($("terminal"));

const dot = $("dot");
function setStatus(text: string, state: "idle" | "boot" | "ready" | "error") {
	$("status").textContent = text;
	dot.dataset.state = state;
}
setStatus("Idle", "idle");

let emulator: V86 | null = null;
let ready = false;
let startedAt = 0;

function sendLine(command: string) {
	if (!emulator || !ready) return;
	emulator.serial0_send(`${command}\n`);
	term.focus();
}

// Steps: "Run" types the command into the guest, as if from the keyboard.
const stepList = $("steps");
for (const step of env.steps) {
	const li = document.createElement("li");
	const text = document.createElement("div");
	text.className = "step-text";
	const label = document.createElement("strong");
	label.textContent = step.label;
	const code = document.createElement("code");
	code.textContent = step.command;
	text.append(label, code);
	if (step.note) {
		const note = document.createElement("span");
		note.className = "muted";
		note.textContent = step.note;
		text.append(note);
	}
	const run = document.createElement("button");
	run.type = "button";
	run.className = "run";
	run.textContent = "Run";
	run.disabled = true;
	run.addEventListener("click", () => sendLine(step.command));
	li.append(text, run);
	stepList.append(li);
}
const runButtons = () => stepList.querySelectorAll<HTMLButtonElement>("button.run");

function boot() {
	$("start").hidden = true;
	$("restart").hidden = true;
	term.reset();
	term.writeln("\x1b[2mBooting Linux in your browser…\x1b[0m");
	setStatus("Booting", "boot");
	ready = false;
	startedAt = performance.now();

	emulator = new V86({
		wasm_path: wasmUrl,
		memory_size: 128 * 1024 * 1024,
		vga_memory_size: 2 * 1024 * 1024,
		bios: { url: "/vm/seabios.bin" },
		vga_bios: { url: "/vm/vgabios.bin" },
		bzimage: { url: "/vm/buildroot-bzimage68.bin" },
		cmdline: "tsc=reliable mitigations=off random.trust_cpu=on",
		autostart: true,
		disable_keyboard: true,
		disable_mouse: true,
		disable_speaker: true,
	});

	// Guest serial console -> xterm, batched per animation frame.
	let pending: number[] = [];
	let scheduled = false;
	let seen = "";
	let banner = false;
	emulator.add_listener("serial0-output-byte", (byte: number) => {
		pending.push(byte);
		if (!scheduled) {
			scheduled = true;
			requestAnimationFrame(() => {
				scheduled = false;
				const chunk = Uint8Array.from(pending);
				pending = [];
				term.write(chunk);
			});
		}
		if (!ready) {
			seen = (seen + String.fromCharCode(byte)).slice(-200);
			// The image auto-logs in as root: init scripts print a banner,
			// then the shell prompt ("~% ") appears.
			if (seen.includes("Enable networking")) banner = true;
			if (banner && /[%#$] $/.test(seen)) onReady();
		}
	});
}

function onReady() {
	if (ready) return;
	ready = true;
	const seconds = ((performance.now() - startedAt) / 1000).toFixed(1);
	setStatus(`Ready (booted in ${seconds}s)`, "ready");
	runButtons().forEach((b) => (b.disabled = false));
	$("restart").hidden = false;
	term.focus();
}

// Keyboard -> guest serial console.
term.onData((data) => emulator?.serial0_send(data));

$("start-btn").addEventListener("click", boot);
$("restart").addEventListener("click", () => {
	emulator?.destroy();
	emulator = null;
	runButtons().forEach((b) => (b.disabled = true));
	boot();
});

if (params.get("autostart") === "1") boot();
