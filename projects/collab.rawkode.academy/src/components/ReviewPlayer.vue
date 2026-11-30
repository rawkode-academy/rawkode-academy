<script setup lang="ts">
import { button } from "@rawkodeacademy/design-system";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { message, postAction, refreshDelay } from "../lib/client.ts";
import { formatTimestamp } from "../lib/format.ts";
import type { CutComment } from "../lib/queries.ts";

const props = defineProps<{
	reviewId: string;
	version: number;
	/** The cut's source: a short-lived signed URL for a stored cut, or a legacy URL. */
	source: { url: string; expiresAt: string | null } | null;
	comments: CutComment[];
	isCurrent: boolean;
	canComment: boolean;
	canTriage: boolean;
	readOnly: boolean;
}>();

const video = ref<HTMLVideoElement | null>(null);
const now = ref(0);
const body = ref("");
const pin = ref(true);
const error = ref("");
const playback = ref("");
const busy = ref(false);
let hls: { destroy(): void } | undefined;
let timer: ReturnType<typeof setTimeout> | undefined;
let fresh: string | undefined;
let failures = 0;

const TRIAGE = [
	["new", "New"],
	["actionable", "Actionable"],
	["not_actionable", "Not actionable"],
	["fixed", "Fixed"],
] as const;

const open = computed(() => props.comments.filter((c) => c.open).length);
const signed = computed(() => props.source?.expiresAt !== null && props.source?.expiresAt !== undefined);

// Swap in a new signed URL without losing the viewer's place.
const swap = (url: string) => {
	const el = video.value;
	if (!el) return;
	const at = el.currentTime;
	const playing = !el.paused;
	el.addEventListener(
		"loadedmetadata",
		() => {
			el.currentTime = at;
			if (playing) void el.play();
		},
		{ once: true },
	);
	el.src = url;
	fresh = undefined;
};

const refresh = async () => {
	const response = await fetch(`/api/cuts/play?review=${encodeURIComponent(props.reviewId)}&cut=${props.version}`);
	const result = (await response.json().catch(() => ({}))) as { url?: string; expiresAt?: string; error?: string };
	if (!response.ok || !result.url || !result.expiresAt) throw new Error(result.error ?? "Couldn't renew the video link");
	timer = setTimeout(() => void renew(), refreshDelay(result.expiresAt));
	return result.url;
};

// Ahead of expiry: swap now if paused, otherwise on the next pause or error.
const renew = async () => {
	try {
		const url = await refresh();
		if (video.value?.paused) swap(url);
		else fresh = url;
	} catch (cause) {
		playback.value = message(cause);
	}
};

const onError = async () => {
	if (!signed.value) return;
	if (fresh) return swap(fresh);
	if (++failures > 3) {
		playback.value = "The video stopped loading. Reload the page to try again.";
		return;
	}
	clearTimeout(timer);
	try {
		swap(await refresh());
	} catch (cause) {
		playback.value = message(cause);
	}
};

onMounted(async () => {
	const el = video.value;
	if (!el || !props.source) return;
	el.addEventListener("timeupdate", () => (now.value = el.currentTime * 1000));
	el.addEventListener("playing", () => (failures = 0));
	el.addEventListener("pause", () => fresh && swap(fresh));
	el.addEventListener("error", () => void onError());
	const { url, expiresAt } = props.source;
	if (expiresAt) {
		timer = setTimeout(() => void renew(), refreshDelay(expiresAt));
		el.src = url;
	} else if (url.endsWith(".m3u8") && !el.canPlayType("application/vnd.apple.mpegurl")) {
		// A legacy cut opened by URL as HLS.
		const { default: Hls } = await import("hls.js");
		if (Hls.isSupported()) {
			const player = new Hls();
			player.loadSource(url);
			player.attachMedia(el);
			hls = player;
		}
	} else {
		el.src = url;
	}
});
onBeforeUnmount(() => {
	clearTimeout(timer);
	hls?.destroy();
});

const seek = (ms: number) => {
	if (!video.value) return;
	video.value.currentTime = ms / 1000;
	void video.value.play();
};

const send = async (payload: Record<string, unknown>) => {
	busy.value = true;
	error.value = "";
	try {
		await postAction(payload);
		location.reload();
	} catch (cause) {
		error.value = message(cause);
		busy.value = false;
	}
};

const submit = () =>
	send({
		action: "comment",
		reviewId: props.reviewId,
		body: body.value,
		timestampMs: pin.value && video.value ? Math.round(video.value.currentTime * 1000) : null,
	});
</script>

<template>
	<div class="review">
		<div class="stage">
			<video v-if="source" ref="video" controls preload="metadata" playsinline></video>
			<div v-else class="missing">This cut can't be played here.</div>
			<p v-if="playback" class="error" role="alert">{{ playback }}</p>
		</div>
		<section class="comments" aria-labelledby="comments-title">
			<h2 id="comments-title">Comments on cut {{ version }} <span class="count">{{ open }} open</span></h2>
			<p v-if="comments.length === 0" class="muted">No comments on this cut. Anything that looks wrong is worth saying: a mistake, a rendering glitch, a cut that feels off.</p>
			<ol class="list">
				<li v-for="c in comments" :key="c.comment.id" :class="['comment', c.comment.authorSide, { resolved: !c.open }]">
					<div class="head">
						<button v-if="c.comment.timestampMs !== null" class="stamp" @click="seek(c.comment.timestampMs)">{{ formatTimestamp(c.comment.timestampMs) }}</button>
						<span v-else class="stamp general">General</span>
						<span class="author">{{ c.comment.authorLogin }}<template v-if="c.comment.authorSide === 'staff'"> · Rawkode</template></span>
						<span class="cut">
							<template v-if="c.carried">From cut {{ c.comment.draftVersion }}</template>
							<template v-if="c.carried && !c.open"> · </template>
							<template v-if="!c.open">Resolved in cut {{ c.comment.resolvedInVersion }}</template>
						</span>
					</div>
					<p class="text">{{ c.comment.body }}</p>
					<div class="foot">
						<template v-if="canTriage">
							<select :value="c.comment.triage" :aria-label="`Triage comment by ${c.comment.authorLogin}`" :disabled="busy" @change="send({ action: 'triage', id: c.comment.id, triage: ($event.target as HTMLSelectElement).value })">
								<option v-for="[value, label] in TRIAGE" :key="value" :value="value">{{ label }}</option>
							</select>
							<button v-if="c.open" class="link" :disabled="busy" @click="send({ action: 'resolve', id: c.comment.id, resolved: true })">Resolve</button>
							<button v-else class="link" :disabled="busy" @click="send({ action: 'resolve', id: c.comment.id, resolved: false })">Reopen</button>
						</template>
						<template v-else>
							<span class="triage">{{ c.open ? "Open" : "Resolved" }}</span>
							<button v-if="!readOnly && c.comment.mayWithdraw" class="link" :disabled="busy" @click="send({ action: 'triage', id: c.comment.id, triage: 'withdrawn' })">Withdraw</button>
						</template>
					</div>
				</li>
			</ol>
			<p v-if="error" class="error" role="alert">{{ error }}</p>
			<form v-if="canComment && isCurrent" class="new" @submit.prevent="submit">
				<label for="body">Add a comment</label>
				<textarea id="body" v-model="body" rows="3" maxlength="2000" required placeholder="What did you notice?"></textarea>
				<label class="pin"><input v-model="pin" type="checkbox" /> Pin to <strong>{{ formatTimestamp(now) }}</strong></label>
				<button :class="button({ variant: 'solid' })" :disabled="busy">Post comment</button>
			</form>
			<p v-else-if="readOnly" class="muted">Read-only while viewing as.</p>
			<p v-else-if="!isCurrent" class="muted">This is an earlier cut. Comment on the current cut.</p>
			<p v-else class="muted">Comments are closed for this review.</p>
		</section>
	</div>
</template>

<style scoped>
.review { display: grid; gap: 2rem; grid-template-columns: minmax(0, 1fr); font-family: var(--fonts-academy-text); color: var(--colors-academy-text); }
@media (min-width: 64rem) { .review { grid-template-columns: minmax(0, 1.6fr) minmax(20rem, 1fr); align-items: start; } }
video, .missing { width: 100%; aspect-ratio: 16 / 9; background: var(--colors-academy-ink); border-radius: var(--radii-academy-m); display: block; }
.missing { display: grid; place-items: center; color: var(--colors-academy-text-muted); }
.comments { border: 1px solid var(--colors-academy-border); border-radius: var(--radii-academy-m); background: var(--colors-academy-panel); padding: 1.25rem; min-width: 0; }
@media (max-width: 40rem) { .comments { padding: 1rem; } .new button { width: 100%; min-height: 3rem; } textarea { width: 100%; } .head .cut { margin-left: 0; } }
h2 { font-family: var(--fonts-academy-display); font-size: 1.125rem; margin: 0 0 1rem; display: flex; gap: 0.5rem; align-items: baseline; flex-wrap: wrap; }
.count { font-family: var(--fonts-academy-mono); font-size: 0.75rem; font-weight: 600; color: var(--colors-academy-text-muted); }
.muted { color: var(--colors-academy-text-muted); font-size: 0.9375rem; }
.list { list-style: none; margin: 0 0 1.25rem; padding: 0; display: grid; gap: 1rem; }
.comment { padding-bottom: 1rem; border-bottom: 1px solid var(--colors-academy-border); }
.comment.staff { border-left: 3px solid var(--colors-academy-accent); padding-left: 0.75rem; }
.comment.resolved .text { color: var(--colors-academy-text-muted); }
.head { display: flex; gap: 0.625rem; align-items: baseline; flex-wrap: wrap; }
.stamp { font-family: var(--fonts-academy-mono); font-size: 0.8125rem; font-weight: 600; color: var(--colors-academy-accent); background: transparent; border: 0; padding: 0; cursor: pointer; text-decoration: underline; }
.stamp.general { color: var(--colors-academy-text-muted); text-decoration: none; cursor: default; }
.author { font-weight: 700; font-size: 0.875rem; }
.cut { margin-left: auto; font-family: var(--fonts-academy-mono); font-size: 0.75rem; color: var(--colors-academy-text-muted); }
.text { margin: 0.375rem 0 0.5rem; white-space: pre-wrap; overflow-wrap: anywhere; line-height: 1.5; }
.foot { display: flex; gap: 0.75rem; align-items: center; font-size: 0.8125rem; }
.triage { font-family: var(--fonts-academy-mono); color: var(--colors-academy-text-muted); }
.link { background: none; border: 0; padding: 0; color: var(--colors-academy-accent); cursor: pointer; font: inherit; text-decoration: underline; }
select, textarea { font: inherit; background: var(--colors-academy-input); color: var(--colors-academy-text); border: 1px solid var(--colors-academy-input-border); border-radius: var(--radii-academy-s); padding: 0.375rem 0.5rem; }
.new { display: grid; gap: 0.625rem; }
.new label { font-weight: 600; font-size: 0.875rem; }
.pin { font-weight: 400 !important; display: flex; gap: 0.5rem; align-items: center; }
.error { color: var(--colors-academy-status-rust); margin: 0.5rem 0 0; }
</style>
