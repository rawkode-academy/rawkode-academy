<script setup lang="ts">
import { button } from "@rawkodeacademy/design-system";
import { nextTick, onBeforeUnmount, ref } from "vue";
import { message } from "../lib/client.ts";
import { durationDelta, formatTimestamp } from "../lib/format.ts";
import type { CutComment } from "../lib/queries.ts";

// What changed in a cut, without rewatching it: the comments it fixed, and a
// side-by-side of the cut before and this one, opened at the moment of each.
const props = defineProps<{
	reviewId: string;
	before: number;
	after: number;
	fixed: CutComment[];
	stillOpen: number;
	durationDeltaMs: number | null;
	comparable: boolean;
}>();

/** Open this far ahead of the moment, so the viewer sees the lead-in. */
const LEAD_IN_MS = 3000;

const opened = ref(false);
const linked = ref(true);
const moment = ref<CutComment | null>(null);
const error = ref("");
const loading = ref(false);
const stage = ref<HTMLElement | null>(null);
const left = ref<HTMLVideoElement | null>(null);
const right = ref<HTMLVideoElement | null>(null);
// After minus before, in seconds: the "after" cut usually moves when something is trimmed.
let offset = 0;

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
	a.addEventListener("play", () => {
		if (!linked.value) return;
		align(a, b, delta());
		if (b.paused) b.play().catch(() => undefined);
	});
	a.addEventListener("pause", () => {
		if (!linked.value) return;
		if (!b.paused) b.pause();
		align(a, b, delta());
	});
	a.addEventListener("seeked", () => linked.value && align(a, b, delta()));
};

const open = async (change: CutComment | null) => {
	moment.value = change;
	error.value = "";
	opened.value = true;
	loading.value = true;
	await nextTick();
	const a = left.value;
	const b = right.value;
	if (!a || !b) return;
	try {
		const at = change?.comment.timestampMs != null ? (change.comment.timestampMs - LEAD_IN_MS) / 1000 : 0;
		const [beforeUrl, afterUrl] = await Promise.all([fetchUrl(props.before), fetchUrl(props.after)]);
		offset = 0;
		await Promise.all([load(a, beforeUrl, at), load(b, afterUrl, at)]);
		if (!a.dataset.wired) {
			a.dataset.wired = "1";
			wire(a, b, 1);
			wire(b, a, -1);
			a.addEventListener("error", () => void recover(a, props.before));
			b.addEventListener("error", () => void recover(b, props.after));
		}
		stage.value?.scrollIntoView({ behavior: "smooth", block: "nearest" });
	} catch (cause) {
		error.value = message(cause);
	} finally {
		loading.value = false;
	}
};

// Re-linking after scrubbing one side keeps whatever alignment the viewer chose.
const toggleLink = () => {
	linked.value = !linked.value;
	if (linked.value && left.value && right.value) offset = right.value.currentTime - left.value.currentTime;
};

const close = () => {
	for (const el of [left.value, right.value]) {
		el?.pause();
		el?.removeAttribute("src");
	}
	opened.value = false;
};

onBeforeUnmount(close);
</script>

<template>
	<section class="changes" aria-labelledby="changes-title">
		<h2 id="changes-title">
			What changed since cut {{ before }}
			<span class="count">
				{{ fixed.length }} fixed · {{ stillOpen }} still open<template v-if="durationDeltaMs !== null"> · {{ durationDelta(durationDeltaMs) }}</template>
			</span>
		</h2>
		<p v-if="fixed.length === 0" class="muted">No comments were marked fixed in this cut.</p>
		<ol v-else class="list">
			<li v-for="c in fixed" :key="c.comment.id" class="change">
				<span class="stamp" :class="{ general: c.comment.timestampMs === null }">{{ c.comment.timestampMs === null ? "General" : formatTimestamp(c.comment.timestampMs) }}</span>
				<span class="text">{{ c.comment.body }}</span>
				<button v-if="comparable && c.comment.timestampMs !== null" class="link" :disabled="loading" @click="open(c)">Before / after</button>
			</li>
		</ol>
		<button v-if="comparable && !opened" :class="button({ variant: 'outline', size: 'sm' })" :disabled="loading" @click="open(null)">Compare cut {{ before }} and cut {{ after }}</button>
		<p v-if="!comparable" class="muted">Cuts delivered by link can't be compared side by side.</p>

		<div v-show="opened" ref="stage" class="stage">
			<p v-if="moment" class="moment">
				<strong>{{ formatTimestamp(moment.comment.timestampMs ?? 0) }}</strong>: {{ moment.comment.body }}
			</p>
			<div class="pair">
				<figure>
					<figcaption>Before · cut {{ before }}</figcaption>
					<video ref="left" controls muted preload="metadata" playsinline></video>
				</figure>
				<figure>
					<figcaption>After · cut {{ after }}</figcaption>
					<video ref="right" controls preload="metadata" playsinline></video>
				</figure>
			</div>
			<p v-if="loading" class="muted" role="status">Loading both cuts…</p>
			<p v-if="error" class="error" role="alert">{{ error }}</p>
			<div class="bar">
				<label><input type="checkbox" :checked="linked" @change="toggleLink" /> Play together</label>
				<button class="link" @click="close">Close</button>
			</div>
			<p class="muted">Scrub one side to line the moment up, then keep "Play together" on to keep them in step. The "before" side is muted.</p>
		</div>
	</section>
</template>

<style scoped>
.changes { border: 1px solid var(--colors-academy-border); border-radius: var(--radii-academy-m); background: var(--colors-academy-panel); padding: 1.25rem; margin: 0 0 1.5rem; font-family: var(--fonts-academy-text); color: var(--colors-academy-text); }
h2 { font-family: var(--fonts-academy-display); font-size: 1.125rem; margin: 0 0 0.75rem; display: flex; gap: 0.5rem; align-items: baseline; flex-wrap: wrap; }
.count { font-family: var(--fonts-academy-mono); font-size: 0.75rem; font-weight: 600; color: var(--colors-academy-text-muted); }
.muted { color: var(--colors-academy-text-muted); font-size: 0.9375rem; margin: 0.5rem 0; }
.list { list-style: none; margin: 0 0 1rem; padding: 0; display: grid; gap: 0.625rem; }
.change { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; gap: 0.75rem; align-items: baseline; }
.stamp { font-family: var(--fonts-academy-mono); font-size: 0.8125rem; font-weight: 600; color: var(--colors-academy-accent); }
.stamp.general { color: var(--colors-academy-text-muted); }
.text { overflow-wrap: anywhere; line-height: 1.5; }
.link { background: none; border: 0; padding: 0; color: var(--colors-academy-accent); cursor: pointer; font: inherit; text-decoration: underline; white-space: nowrap; }
.stage { margin-top: 1rem; }
.moment { margin: 0 0 0.75rem; }
.pair { display: grid; gap: 1rem; grid-template-columns: minmax(0, 1fr); }
@media (min-width: 48rem) { .pair { grid-template-columns: repeat(2, minmax(0, 1fr)); } }
figure { margin: 0; }
figcaption { font-family: var(--fonts-academy-mono); font-size: 0.8125rem; font-weight: 700; margin-bottom: 0.375rem; }
video { width: 100%; aspect-ratio: 16 / 9; background: var(--colors-academy-ink); border-radius: var(--radii-academy-m); display: block; }
.bar { display: flex; gap: 1.5rem; align-items: center; margin-top: 0.75rem; font-size: 0.875rem; }
.bar label { display: flex; gap: 0.5rem; align-items: center; }
.error { color: var(--colors-academy-status-rust); margin: 0.5rem 0 0; }
@media (max-width: 40rem) { .changes { padding: 1rem; } .change { grid-template-columns: auto minmax(0, 1fr); } .change .link { grid-column: 2; justify-self: start; } }
</style>
