<script setup lang="ts">
import { button } from "@rawkodeacademy/design-system";
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { message, postJson } from "../lib/client.ts";
import { encodeFingerprint } from "../lib/fingerprint.ts";
import { fingerprintVideo } from "../lib/fingerprint-browser.ts";
import type { Segment } from "../lib/diff.ts";
import { durationDelta, formatTimestamp } from "../lib/format.ts";

// What changed in a cut, without rewatching it. The portal compared the two
// cuts' fingerprints (see diff.ts) and hands over the stretches that are
// different; this lists them and plays each one as the old stretch, with its
// audio, followed by the new stretch (side by side is an option, but it hides
// audio fixes: you can only listen to one thing at a time). It can play only
// the changes, one after another.
export interface FixedComment {
	id: string;
	body: string;
	timestampMs: number | null;
	/** Where that moment is in the new cut; null when it was cut. */
	afterMs: number | null;
}

const props = defineProps<{
	reviewId: string;
	before: number;
	after: number;
	/** Null when either cut has no fingerprint, so only the comments are known. */
	segments: Segment[] | null;
	/** Share of the longer cut that is unchanged, 0 to 1. */
	unchanged: number | null;
	fixed: FixedComment[];
	stillOpen: number;
	durationDeltaMs: number | null;
	comparable: boolean;
	/** Cuts (of these two) with no fingerprint yet. */
	missing: number[];
	/** Staff can work out a missing fingerprint here, from the cut in the drafts bucket. */
	canAnalyse: boolean;
}>();

/** Open this far ahead of a change, and stay this far past it, so the viewer sees the lead-in. */
const LEAD_S = 2;
const TAIL_S = 2;
/** A comment's moment: this long after it, on each side. */
const MOMENT_S = 4;

const LABEL: Record<Segment["kind"], string> = {
	same: "Unchanged",
	edited: "Edited on screen",
	replaced: "Replaced",
	changed: "Changed",
	sound: "Sound changed",
	removed: "Cut from the video",
	added: "New in this cut",
};

const steps = computed(() => (props.segments ?? []).filter((s) => s.kind !== "same"));
const timeline = computed(() => props.segments ?? []);
/** Whether the sound was compared: a "sound" stretch can only come from that. */
const hasSound = computed(() => timeline.value.some((s) => s.kind === "sound"));
const range = (r: [number, number]) => (r[0] === r[1] ? null : `${formatTimestamp(r[0])}–${formatTimestamp(r[1])}`);

const opened = ref(false);
/** Off by default: before then after, each with its sound. On: both at once, the old side muted. */
const sideBySide = ref(false);
/** Sequential playback order; "swap" flips it to after, then before. */
const afterFirst = ref(false);
/** The side on show in sequential mode. */
const side = ref<"before" | "after">("before");
const phase = ref<"idle" | "playing" | "done">("idle");
const auto = ref(false);
const step = ref(-1);
const note = ref<string | null>(null);
const error = ref("");
const loading = ref(false);
const stage = ref<HTMLElement | null>(null);
const left = ref<HTMLVideoElement | null>(null);
const right = ref<HTMLVideoElement | null>(null);
let queue: ("before" | "after")[] = [];
// After minus before, in seconds: the later cut moves when something is trimmed or inserted.
let offset = 0;
let ends: [number, number] = [Infinity, Infinity];
let starts: [number, number] = [0, 0];
let poll: ReturnType<typeof setInterval> | undefined;

// A cut delivered without a fingerprint is fingerprinted here, by staff, once: the browser streams
// it from the drafts bucket, works the fingerprint out and stores it beside the cut. Then the page
// reloads and everyone sees the changes.
const analysing = ref<{ version: number; percent: number } | null>(null);
const analyseError = ref("");
const analyse = async () => {
	analyseError.value = "";
	try {
		for (const version of props.missing) {
			analysing.value = { version, percent: 0 };
			const fp = await fingerprintVideo(
				() => fetchUrl(version),
				(done, total) => (analysing.value = { version, percent: Math.round((done / total) * 100) }),
			);
			if (!fp) throw new Error(`This browser couldn't read cut ${version}: it may not decode the video, or the drafts bucket refused the read`);
			const target = await postJson<{ url: string; headers: Record<string, string> }>("/api/cuts/fingerprint", { reviewId: props.reviewId, version });
			const stored = await fetch(target.url, { method: "PUT", headers: target.headers, body: new Blob([encodeFingerprint(fp) as BlobPart]) });
			if (!stored.ok) throw new Error(`Storing the fingerprint failed (HTTP ${stored.status})`);
		}
		location.reload();
	} catch (cause) {
		analysing.value = null;
		analyseError.value = message(cause);
	}
};
onMounted(() => {
	if (props.canAnalyse && props.missing.length > 0 && !props.segments) void analyse();
});

const fetchUrl = async (cut: number) => {
	const response = await fetch(`/api/cuts/play?review=${encodeURIComponent(props.reviewId)}&cut=${cut}`);
	const result = (await response.json().catch(() => ({}))) as { url?: string; error?: string };
	if (!response.ok || !result.url) throw new Error(result.error ?? "Couldn't load the video");
	return result.url;
};

const load = (el: HTMLVideoElement, url: string, at: number) =>
	new Promise<void>((resolve) => {
		el.addEventListener(
			"loadedmetadata",
			() => {
				el.currentTime = Math.max(at, 0);
				resolve();
			},
			{ once: true },
		);
		el.src = url;
	});

const seeked = (el: HTMLVideoElement) => new Promise<void>((resolve) => el.addEventListener("seeked", () => resolve(), { once: true }));

// A signed URL lapses in minutes: renew it in place and keep the viewer's spot.
const recover = async (el: HTMLVideoElement, cut: number) => {
	const at = el.currentTime;
	const playing = !el.paused;
	try {
		await load(el, await fetchUrl(cut), at);
		if (playing) void el.play();
	} catch (cause) {
		error.value = message(cause);
	}
};

/** Further apart than this, the other side is moved; closer is left alone, which also stops echoes. */
const DRIFT_S = 0.3;

const align = (from: HTMLVideoElement, to: HTMLVideoElement, delta: number) => {
	const target = Math.max(from.currentTime + delta, 0);
	if (Math.abs(to.currentTime - target) > DRIFT_S) to.currentTime = target;
};

const wire = (a: HTMLVideoElement, b: HTMLVideoElement, sign: 1 | -1) => {
	const delta = () => sign * offset;
	const together = () => sideBySide.value && !auto.value;
	a.addEventListener("play", () => {
		if (!together()) return;
		align(a, b, delta());
		if (b.paused) b.play().catch(() => undefined);
	});
	a.addEventListener("pause", () => {
		if (!together()) return;
		if (!b.paused) b.pause();
		align(a, b, delta());
	});
	a.addEventListener("seeked", () => together() && align(a, b, delta()));
};

/** Cue both cuts to a change: each side at its own time, so the same moment shows on both. */
const cue = async (beforeS: number, afterS: number, endsS: [number, number] = [Infinity, Infinity]) => {
	const a = left.value;
	const b = right.value;
	if (!a || !b) return;
	const from = Math.max(beforeS, 0);
	const to = Math.max(afterS, 0);
	offset = to - from;
	ends = endsS;
	starts = [from, to];
	a.pause();
	b.pause();
	a.currentTime = from;
	b.currentTime = to;
	await Promise.all([seeked(a), seeked(b)]);
};

const ready = async () => {
	opened.value = true;
	error.value = "";
	loading.value = true;
	await nextTick();
	const a = left.value;
	const b = right.value;
	if (!a || !b) return false;
	if (!a.src) {
		try {
			const [beforeUrl, afterUrl] = await Promise.all([fetchUrl(props.before), fetchUrl(props.after)]);
			await Promise.all([load(a, beforeUrl, 0), load(b, afterUrl, 0)]);
			a.addEventListener("error", () => void recover(a, props.before));
			b.addEventListener("error", () => void recover(b, props.after));
			wire(a, b, 1);
			wire(b, a, -1);
		} catch (cause) {
			error.value = message(cause);
			loading.value = false;
			return false;
		}
	}
	loading.value = false;
	return true;
};

const reveal = () => stage.value?.scrollIntoView({ behavior: "smooth", block: "nearest" });

const goTo = async (index: number, play = false) => {
	const s = steps.value[index];
	if (!s || !(await ready())) return;
	step.value = index;
	note.value = `${LABEL[s.kind]}: ${[range(s.before) && `before ${range(s.before)}`, range(s.after) && `after ${range(s.after)}`].filter(Boolean).join(", ")}`;
	await cue(s.before[0] / 1000 - LEAD_S, s.after[0] / 1000 - LEAD_S, [s.before[1] / 1000 + TAIL_S, s.after[1] / 1000 + TAIL_S]);
	reveal();
	if (play) await playStretch();
};

/** A fixed comment: the moment in the old cut, and wherever it went in the new one. */
const openComment = async (c: FixedComment) => {
	if (c.timestampMs === null || !(await ready())) return;
	step.value = -1;
	note.value = `${formatTimestamp(c.timestampMs)}: ${c.body}`;
	if (c.afterMs === null) note.value += " (this moment was cut)";
	const at = c.timestampMs / 1000 - LEAD_S;
	const afterAt = (c.afterMs ?? c.timestampMs) / 1000 - LEAD_S;
	await cue(at, afterAt, [at + LEAD_S + MOMENT_S, afterAt + LEAD_S + MOMENT_S]);
	reveal();
	await playStretch();
};

const openWhole = async () => {
	if (!(await ready())) return;
	step.value = -1;
	note.value = null;
	await cue(0, 0);
	reveal();
};

const video = (which: "before" | "after") => (which === "before" ? left.value : right.value);
const stretchEnd = (which: "before" | "after") => ends[which === "before" ? 0 : 1];
const stretchStart = (which: "before" | "after") => starts[which === "before" ? 0 : 1];
const finished = (v: HTMLVideoElement, end: number) => v.ended || v.currentTime >= end;

/** Show one side and play its stretch from the start, with sound. */
const startSide = async (which: "before" | "after") => {
	const v = video(which);
	const other = video(which === "before" ? "after" : "before");
	if (!v) return;
	other?.pause();
	side.value = which;
	v.currentTime = stretchStart(which);
	await v.play().catch(() => undefined);
};

/** Plays the current change. Before, then after (or the reverse after a swap), unless side by side is on. */
const playStretch = async () => {
	const a = left.value;
	const b = right.value;
	if (!a || !b) return;
	clearInterval(poll);
	phase.value = "playing";
	if (sideBySide.value) {
		a.currentTime = stretchStart("before");
		b.currentTime = stretchStart("after");
		await Promise.all([a.play(), b.play()]).catch(() => undefined);
	} else {
		queue = afterFirst.value ? ["after", "before"] : ["before", "after"];
		await startSide(queue.shift()!);
	}
	poll = setInterval(tick, 150);
};

const tick = () => {
	const a = left.value;
	const b = right.value;
	if (!a || !b) return;
	if (sideBySide.value) {
		if (finished(a, stretchEnd("before")) && !a.paused) a.pause();
		if (finished(b, stretchEnd("after")) && !b.paused) b.pause();
		if (!(finished(a, stretchEnd("before")) && finished(b, stretchEnd("after")))) return;
	} else {
		const v = video(side.value)!;
		if (!finished(v, stretchEnd(side.value))) return;
		v.pause();
		const next = queue.shift();
		if (next) {
			void startSide(next);
			return;
		}
	}
	// This change is done: the next one if we are playing only the changes, otherwise stop.
	if (auto.value && step.value + 1 < steps.value.length) void goTo(step.value + 1, true);
	else {
		clearInterval(poll);
		phase.value = "done";
		auto.value = false;
	}
};

/** Play only the changes: each change plays, then the next one starts. */
const playChanges = async (from = Math.max(step.value, 0)) => {
	auto.value = true;
	await goTo(from, true);
};

const stopChanges = () => {
	auto.value = false;
	clearInterval(poll);
	queue = [];
	left.value?.pause();
	right.value?.pause();
	if (phase.value === "playing") phase.value = "idle";
};

/** Play the current change again from the start. */
const replay = async () => {
	auto.value = false;
	await playStretch();
};

const swap = async () => {
	afterFirst.value = !afterFirst.value;
	await replay();
};

/** Look at one side on its own, from where it is. */
const showSide = (which: "before" | "after") => {
	auto.value = false;
	clearInterval(poll);
	queue = [];
	phase.value = "idle";
	video(which === "before" ? "after" : "before")?.pause();
	side.value = which;
};

watch(sideBySide, (on) => {
	if (left.value) left.value.muted = on;
	stopChanges();
	if (!on) side.value = "before";
});

// Turning side by side on after scrubbing one side keeps whatever alignment the viewer chose.
const toggleSideBySide = () => {
	sideBySide.value = !sideBySide.value;
	if (sideBySide.value && left.value && right.value) offset = right.value.currentTime - left.value.currentTime;
};

const close = () => {
	stopChanges();
	for (const el of [left.value, right.value]) {
		el?.pause();
		el?.removeAttribute("src");
		el?.load();
	}
	opened.value = false;
	step.value = -1;
	phase.value = "idle";
};

onBeforeUnmount(close);

/** An unchanged stretch that sits at a different time in the new cut. */
const moved = (s: Segment) => (Math.abs(s.after[0] - s.before[0]) < 1000 ? null : `now ${range(s.after)}`);
</script>

<template>
	<section class="changes" aria-labelledby="changes-title">
		<h2 id="changes-title">
			What changed since cut {{ before }}
			<span class="count">
				<template v-if="segments">{{ steps.length }} {{ steps.length === 1 ? "change" : "changes" }} · {{ Math.round((unchanged ?? 0) * 100) }}% unchanged · </template>{{ fixed.length }} fixed · {{ stillOpen }} still open<template v-if="durationDeltaMs !== null"> · {{ durationDelta(durationDeltaMs) }}</template>
			</span>
		</h2>

		<template v-if="segments">
			<p v-if="steps.length === 0" class="muted">Nothing on screen{{ hasSound ? " or in the sound" : "" }} changed between these cuts.</p>
			<ol v-else class="timeline">
				<li v-for="(s, i) in timeline" :key="i" :class="['seg', s.kind]">
					<span class="kind">{{ LABEL[s.kind] }}</span>
					<span class="where">
						<template v-if="s.kind === 'same'">{{ range(s.before) }}<template v-if="moved(s)"> ({{ moved(s) }})</template></template>
						<template v-else>
							<template v-if="range(s.before)">before {{ range(s.before) }}</template>
							<template v-if="range(s.before) && range(s.after)"> → </template>
							<template v-if="range(s.after)">after {{ range(s.after) }}</template>
						</template>
					</span>
					<button v-if="s.kind !== 'same' && comparable" class="link" :disabled="loading" @click="stopChanges(); goTo(steps.indexOf(s), true)">Compare</button>
				</li>
			</ol>
			<div v-if="steps.length > 0 && comparable" class="actions">
				<button :class="button({ variant: 'solid', size: 'sm' })" :disabled="loading" @click="auto ? stopChanges() : playChanges(0)">{{ auto ? "Stop" : "Play only the changes" }}</button>
				<span class="muted hint">Each change plays before, then after, with sound.</span>
			</div>
		</template>
		<template v-else>
			<p v-if="analysing" class="muted" role="status">Working out what changed on screen: reading cut {{ analysing.version }} in your browser, {{ analysing.percent }}%. Keep this page open; it takes a few minutes and only happens once.</p>
			<template v-else-if="canAnalyse && missing.length > 0">
				<p v-if="analyseError" class="error" role="alert">{{ analyseError }}</p>
				<button :class="button({ variant: 'outline', size: 'sm' })" @click="analyse()">Work out what changed</button>
			</template>
			<p v-else class="muted">This cut was delivered without a picture fingerprint, so the portal can't tell what changed on screen yet. Rawkode staff can generate it from this page. The comments fixed in it are below.</p>
		</template>

		<template v-if="fixed.length > 0">
			<h3>Comments fixed in this cut</h3>
			<ol class="list">
				<li v-for="c in fixed" :key="c.id" class="change">
					<span class="stamp" :class="{ general: c.timestampMs === null }">{{ c.timestampMs === null ? "General" : formatTimestamp(c.timestampMs) }}</span>
					<span class="text">{{ c.body }}</span>
					<button v-if="comparable && c.timestampMs !== null" class="link" :disabled="loading" @click="stopChanges(); openComment(c)">Before, then after</button>
				</li>
			</ol>
		</template>
		<p v-if="!comparable" class="muted">Cuts delivered by link can't be played side by side.</p>
		<button v-else-if="!opened" :class="button({ variant: 'outline', size: 'sm' })" :disabled="loading" @click="openWhole()">Open both cuts</button>

		<div v-show="opened" ref="stage" class="stage">
			<p v-if="note" class="moment">{{ note }}</p>
			<div :class="['pair', { single: !sideBySide }]">
				<figure v-show="sideBySide || side === 'before'" :class="{ active: phase === 'playing' && side === 'before' }">
					<figcaption><span class="badge before">Before</span> cut {{ before }}</figcaption>
					<video ref="left" controls preload="metadata" playsinline></video>
				</figure>
				<figure v-show="sideBySide || side === 'after'" :class="{ active: phase === 'playing' && side === 'after' }">
					<figcaption><span class="badge after">After</span> cut {{ after }}</figcaption>
					<video ref="right" controls preload="metadata" playsinline></video>
				</figure>
			</div>
			<p v-if="loading" class="muted" role="status">Loading both cuts…</p>
			<p v-if="error" class="error" role="alert">{{ error }}</p>
			<div class="bar">
				<span v-if="!sideBySide" class="sides" role="group" aria-label="Which cut to show">
					<button :class="['tab', { on: side === 'before' }]" @click="showSide('before')">Before</button>
					<button :class="['tab', { on: side === 'after' }]" @click="showSide('after')">After</button>
				</span>
				<button v-if="phase !== 'idle'" class="link" :disabled="loading" @click="replay()">Replay</button>
				<button v-if="!sideBySide && phase !== 'idle'" class="link" :disabled="loading" @click="swap()">{{ afterFirst ? "Play before first" : "Play after first" }}</button>
				<button v-if="steps.length > 0" class="link" :disabled="step <= 0" @click="stopChanges(); goTo(step - 1, true)">Previous change</button>
				<button v-if="steps.length > 0" class="link" :disabled="step + 1 >= steps.length" @click="stopChanges(); goTo(step + 1, true)">Next change</button>
				<label><input type="checkbox" :checked="sideBySide" @change="toggleSideBySide" /> Side by side</label>
				<button class="link" @click="close">Close</button>
			</div>
			<p class="muted">Each change plays the old stretch with its sound, then the new one. Side by side mutes the old cut, so it can't show audio fixes.</p>
		</div>
	</section>
</template>

<style scoped>
.changes { border: 1px solid var(--colors-academy-border); border-radius: var(--radii-academy-m); background: var(--colors-academy-panel); padding: 1.25rem; margin: 0 0 1.5rem; font-family: var(--fonts-academy-text); color: var(--colors-academy-text); }
h2 { font-family: var(--fonts-academy-display); font-size: 1.125rem; margin: 0 0 0.75rem; display: flex; gap: 0.5rem; align-items: baseline; flex-wrap: wrap; }
h3 { font-family: var(--fonts-academy-display); font-size: 0.9375rem; margin: 1.25rem 0 0.5rem; }
.count { font-family: var(--fonts-academy-mono); font-size: 0.75rem; font-weight: 600; color: var(--colors-academy-text-muted); }
.muted { color: var(--colors-academy-text-muted); font-size: 0.9375rem; margin: 0.5rem 0; }
.timeline { list-style: none; margin: 0 0 1rem; padding: 0; display: grid; gap: 0.375rem; }
.seg { display: grid; grid-template-columns: 11rem minmax(0, 1fr) auto; gap: 0.75rem; align-items: baseline; padding: 0.375rem 0.625rem; border-left: 4px solid var(--colors-academy-border); font-size: 0.9375rem; }
.seg.same { color: var(--colors-academy-text-muted); font-size: 0.8125rem; }
.seg.removed { border-left-color: var(--colors-academy-status-rust); }
.seg.added { border-left-color: var(--colors-academy-status-moss, #2e7d32); }
.seg.replaced, .seg.edited, .seg.changed, .seg.sound { border-left-color: var(--colors-academy-accent); }
.kind { font-weight: 700; }
.seg.same .kind { font-weight: 400; }
.where { font-family: var(--fonts-academy-mono); font-size: 0.8125rem; overflow-wrap: anywhere; }
.actions { margin: 0 0 0.75rem; }
.list { list-style: none; margin: 0 0 1rem; padding: 0; display: grid; gap: 0.625rem; }
.change { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; gap: 0.75rem; align-items: baseline; }
.stamp { font-family: var(--fonts-academy-mono); font-size: 0.8125rem; font-weight: 600; color: var(--colors-academy-accent); }
.stamp.general { color: var(--colors-academy-text-muted); }
.text { overflow-wrap: anywhere; line-height: 1.5; }
.link { background: none; border: 0; padding: 0; color: var(--colors-academy-accent); cursor: pointer; font: inherit; text-decoration: underline; white-space: nowrap; }
.link:disabled { color: var(--colors-academy-text-muted); cursor: default; text-decoration: none; }
.stage { margin-top: 1rem; }
.moment { margin: 0 0 0.75rem; font-weight: 600; overflow-wrap: anywhere; }
.pair { display: grid; gap: 1rem; grid-template-columns: minmax(0, 1fr); }
@media (min-width: 48rem) { .pair:not(.single) { grid-template-columns: repeat(2, minmax(0, 1fr)); } }
figure.active video { outline: 3px solid var(--colors-academy-accent); }
.badge { display: inline-block; padding: 0.125rem 0.5rem; border-radius: var(--radii-academy-s, 0.25rem); background: var(--colors-academy-ink); color: #fff; font-size: 0.875rem; letter-spacing: 0.04em; text-transform: uppercase; margin-right: 0.25rem; }
.badge.after { background: var(--colors-academy-accent); }
.sides { display: inline-flex; border: 1px solid var(--colors-academy-border); border-radius: var(--radii-academy-m); overflow: hidden; }
.tab { background: none; border: 0; padding: 0.25rem 0.75rem; font: inherit; cursor: pointer; color: inherit; }
.tab.on { background: var(--colors-academy-accent); color: #fff; }
.hint { margin-left: 0.5rem; }
figure { margin: 0; }
figcaption { font-family: var(--fonts-academy-mono); font-size: 0.8125rem; font-weight: 700; margin-bottom: 0.375rem; }
video { width: 100%; aspect-ratio: 16 / 9; background: var(--colors-academy-ink); border-radius: var(--radii-academy-m); display: block; }
.bar { display: flex; gap: 1.25rem; align-items: center; margin-top: 0.75rem; font-size: 0.875rem; flex-wrap: wrap; }
.bar label { display: flex; gap: 0.5rem; align-items: center; }
.error { color: var(--colors-academy-status-rust); margin: 0.5rem 0 0; }
@media (max-width: 40rem) {
	.changes { padding: 1rem; }
	.seg { grid-template-columns: minmax(0, 1fr) auto; }
	.seg .where { grid-column: 1; grid-row: 2; }
	.change { grid-template-columns: auto minmax(0, 1fr); }
	.change .link { grid-column: 2; justify-self: start; }
}
</style>
