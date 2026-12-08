<script setup lang="ts">
import { button } from "@rawkodeacademy/design-system";
import { ref } from "vue";
import { message, postJson } from "../lib/client.ts";
import { encodeFingerprint } from "../lib/fingerprint.ts";
import { fingerprintFile } from "../lib/fingerprint-browser.ts";

// Staff deliver a cut: the browser asks for a URL signed to write exactly
// reviews/<review>/v<N>.mp4 in the private drafts bucket, uploads the file
// straight there, then the portal checks it arrived and records the cut.
const props = defineProps<{
	/** An existing review's next cut, or (without it) a new review's first. */
	reviewId?: string;
	nextVersion?: number;
	collaboratorId?: string;
	organizationId?: string;
	videos?: { id: string; title: string }[];
}>();

/** How long after the upload finishes the browser keeps fingerprinting before delivering without it. */
const SCAN_GRACE_MS = 3 * 60_000;

const file = ref<File | null>(null);
const notes = ref("");
const videoId = ref("");
const title = ref("");
const youtubeTitle = ref("");
const youtubeDescription = ref("");
const youtubePlaylistId = ref("");
const progress = ref<number | null>(null);
const scanning = ref<number | null>(null);
const busy = ref(false);
const error = ref("");

const pick = (event: Event) => {
	file.value = (event.target as HTMLInputElement).files?.[0] ?? null;
};

// The browser reads the duration from the file itself; nothing is uploaded for it.
const duration = (picked: File) =>
	new Promise<number | null>((resolve) => {
		const probe = document.createElement("video");
		const url = URL.createObjectURL(picked);
		const done = (value: number | null) => {
			URL.revokeObjectURL(url);
			resolve(value);
		};
		probe.preload = "metadata";
		probe.onloadedmetadata = () => done(Number.isFinite(probe.duration) ? Math.round(probe.duration * 1000) : null);
		probe.onerror = () => done(null);
		probe.src = url;
	});

const put = (url: string, headers: Record<string, string>, body: Blob, track = true) =>
	new Promise<void>((resolve, reject) => {
		const request = new XMLHttpRequest();
		request.open("PUT", url);
		for (const [name, value] of Object.entries(headers)) request.setRequestHeader(name, value);
		request.upload.onprogress = (event) => {
			if (track && event.lengthComputable) progress.value = Math.round((event.loaded / event.total) * 100);
		};
		request.onload = () => (request.status >= 200 && request.status < 300 ? resolve() : reject(new Error(`The upload failed (HTTP ${request.status})`)));
		request.onerror = () => reject(new Error("The upload failed: check the connection and try again"));
		request.send(body);
	});

const deliver = async () => {
	if (!file.value) return;
	if (file.value.type && file.value.type !== "video/mp4") {
		error.value = "A cut must be an MP4";
		return;
	}
	busy.value = true;
	error.value = "";
	progress.value = 0;
	try {
		const target = await postJson<{ reviewId: string; version: number; url: string; headers: Record<string, string>; fingerprint: { url: string; headers: Record<string, string> } }>(
			"/api/cuts/upload",
			props.reviewId ? { reviewId: props.reviewId } : { videoId: videoId.value.trim() },
		);
		const durationMs = await duration(file.value);
		// While the cut uploads, the browser fingerprints the same file so the portal can show what
		// changed from the last cut. If it can't decode the file the cut is delivered without a diff.
		const picked = file.value;
		const abort = new AbortController();
		const scan = fingerprintFile(picked, (done, total) => (scanning.value = Math.round((done / total) * 100)), undefined, abort.signal).then(async (fp) => {
			if (fp) await put(target.fingerprint.url, target.fingerprint.headers, new Blob([encodeFingerprint(fp) as BlobPart]), false);
		});
		await put(target.url, target.headers, picked);
		// Once the file is up, give the comparison a few minutes more, then deliver without it.
		const patience = setTimeout(() => abort.abort(), SCAN_GRACE_MS);
		await scan.catch(() => undefined);
		clearTimeout(patience);
		scanning.value = null;
		const delivered = await postJson<{ url: string }>("/api/cuts/deliver", {
			reviewId: target.reviewId,
			version: target.version,
			notes: notes.value,
			durationMs,
			newReview: props.reviewId
				? null
				: {
						collaboratorId: props.collaboratorId,
						organizationId: props.organizationId,
						videoId: videoId.value.trim(),
						title: title.value,
						youtubeTitle: youtubeTitle.value,
						youtubeDescription: youtubeDescription.value,
						youtubePlaylistId: youtubePlaylistId.value,
					},
		});
		location.assign(delivered.url);
	} catch (cause) {
		error.value = message(cause);
		busy.value = false;
		progress.value = null;
	}
};
</script>

<template>
	<form class="form" @submit.prevent="deliver">
		<template v-if="!reviewId">
			<label>Video id<input v-model="videoId" required maxlength="64" pattern="[A-Za-z0-9][A-Za-z0-9-]*" :list="`v-${collaboratorId}`" /></label>
			<datalist :id="`v-${collaboratorId}`"><option v-for="v in videos ?? []" :key="v.id" :value="v.id">{{ v.title }}</option></datalist>
			<label>Review title<input v-model="title" required maxlength="200" /></label>
			<label>YouTube title (optional now)<input v-model="youtubeTitle" maxlength="100" /></label>
			<label>YouTube description<textarea v-model="youtubeDescription" rows="6"></textarea></label>
			<label>YouTube playlist id (optional)<input v-model="youtubePlaylistId" maxlength="64" placeholder="PL…" /></label>
		</template>
		<label>
			{{ reviewId ? `Cut ${nextVersion} (MP4)` : "Cut 1 (MP4)" }}
			<input type="file" accept="video/mp4" required @change="pick" />
		</label>
		<label>Notes for the reviewers (optional)<textarea v-model="notes" rows="2" maxlength="2000" placeholder="What changed in this cut"></textarea></label>
		<p v-if="progress !== null" class="meta" role="status">Uploading… {{ progress }}%<template v-if="scanning !== null"> · comparing with the last cut… {{ scanning }}%</template></p>
		<p v-if="error" class="error" role="alert">{{ error }}</p>
		<button :class="button({ variant: 'solid', size: 'sm' })" :disabled="busy || !file">{{ reviewId ? `Deliver cut ${nextVersion}` : "Open review with cut 1" }}</button>
		<p class="meta">Delivering a cut clears both sides' approvals and reopens the review. Nobody is notified.</p>
	</form>
</template>

<style scoped>
.form { display: grid; gap: 0.75rem; max-width: 36rem; margin-top: 1rem; font-family: var(--fonts-academy-text); color: var(--colors-academy-text); }
.form label { display: grid; gap: 0.25rem; font-size: 0.875rem; font-weight: 600; }
input, textarea { font: inherit; padding: 0.5rem 0.625rem; background: var(--colors-academy-input); color: var(--colors-academy-text); border: 1px solid var(--colors-academy-input-border); border-radius: var(--radii-academy-s); }
.meta { margin: 0; font-family: var(--fonts-academy-mono); font-size: 0.8125rem; color: var(--colors-academy-text-muted); }
.error { color: var(--colors-academy-status-rust); margin: 0; }
@media (max-width: 40rem) { input, textarea { width: 100%; } }
</style>
