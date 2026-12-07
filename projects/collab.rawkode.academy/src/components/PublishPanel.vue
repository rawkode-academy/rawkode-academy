<script setup lang="ts">
import { button } from "@rawkodeacademy/design-system";
import { computed, ref } from "vue";
import { message, postAction } from "../lib/client.ts";
import type { Publication } from "../lib/queries.ts";

const props = defineProps<{
	reviewId: string;
	staff: boolean;
	canEdit: boolean;
	youtubeTitle: string | null;
	youtubeDescription: string | null;
	youtubePlaylistId: string | null;
	publication: Publication | null;
}>();

const title = ref(props.youtubeTitle ?? "");
const description = ref(props.youtubeDescription ?? "");
const playlist = ref(props.youtubePlaylistId ?? "");
const busy = ref(false);
const error = ref("");
const saved = ref(false);
const bytes = computed(() => new TextEncoder().encode(description.value).byteLength);

const STATUS: Record<Publication["status"], string> = {
	queued: "Queued to publish",
	running: "Publishing",
	published: "Published",
	failed: "Publishing failed",
};
const STEP: Record<string, string> = {
	pending: "Not started",
	copying: "Copying the approved cut",
	queued: "Queued for encoding",
	running: "Encoding",
	uploading: "Uploading",
	waiting: "Waiting for YouTube quota",
	complete: "Done",
	uploaded: "Done",
	failed: "Failed",
};

const run = async (payload: Record<string, unknown>, reload: boolean) => {
	busy.value = true;
	error.value = "";
	saved.value = false;
	try {
		await postAction(payload);
		if (reload) location.reload();
		saved.value = true;
	} catch (cause) {
		error.value = message(cause);
	} finally {
		busy.value = false;
	}
};
const save = () =>
	run({ action: "publishing", reviewId: props.reviewId, youtubeTitle: title.value, youtubeDescription: description.value, youtubePlaylistId: playlist.value }, false);
</script>

<template>
	<section class="publish" aria-labelledby="publish-title">
		<h2 id="publish-title">Publishing</h2>
		<template v-if="publication">
			<p class="status"><strong>{{ STATUS[publication.status] }}</strong> · cut {{ publication.version }}<template v-if="publication.attempt > 1"> · attempt {{ publication.attempt }}</template></p>
			<dl class="steps">
				<dt>Academy video (HLS)</dt>
				<dd>{{ STEP[publication.hlsStatus] ?? publication.hlsStatus }}</dd>
				<dt>YouTube (Unlisted)</dt>
				<dd>{{ STEP[publication.youtubeStatus] ?? publication.youtubeStatus }}</dd>
			</dl>
			<template v-if="staff">
				<p v-if="publication.youtubeId" class="meta">YouTube: <a :href="`https://www.youtube.com/watch?v=${publication.youtubeId}`" rel="noopener" target="_blank">{{ publication.youtubeId }}</a></p>
				<p v-if="publication.streamUrl" class="meta">Stream: <code>{{ publication.streamUrl }}</code></p>
				<p v-if="publication.error" class="error">{{ publication.error }}</p>
				<button v-if="publication.status === 'failed'" :class="button({ variant: 'outline', size: 'sm' })" :disabled="busy" @click="run({ action: 'retry-publication', reviewId }, true)">Retry publishing</button>
			</template>
		</template>
		<p v-else-if="!staff" class="meta">Once both sides approve a cut, we publish it.</p>
		<template v-if="staff">
			<form v-if="canEdit" class="form" @submit.prevent="save">
				<p class="meta">Uploaded to YouTube as Unlisted, not made for kids, when both sides approve a cut.</p>
				<label>YouTube title <span class="meta">{{ title.length }}/100</span><input v-model="title" required maxlength="100" /></label>
				<label>YouTube description <span class="meta">{{ bytes }}/5000 bytes</span><textarea v-model="description" rows="10"></textarea></label>
				<label>Playlist id (optional)<input v-model="playlist" maxlength="64" placeholder="PL…" /></label>
				<button :class="button({ variant: 'solid', size: 'sm' })" :disabled="busy">Save YouTube text</button>
				<p v-if="saved" class="meta" role="status">Saved.</p>
			</form>
			<details v-else-if="youtubeTitle" class="text">
				<summary>YouTube text</summary>
				<p><strong>{{ youtubeTitle }}</strong></p>
				<pre>{{ youtubeDescription }}</pre>
			</details>
		</template>
		<p v-if="error" class="error" role="alert">{{ error }}</p>
	</section>
</template>

<style scoped>
.publish { margin: 2rem 0; padding: 1rem 1.25rem; border: 1px solid var(--colors-academy-border); border-radius: var(--radii-academy-m); background: var(--colors-academy-panel); display: grid; gap: 0.75rem; font-family: var(--fonts-academy-text); color: var(--colors-academy-text); }
h2 { font-family: var(--fonts-academy-display); font-size: 1.0625rem; margin: 0; }
.status { margin: 0; }
.steps { display: grid; grid-template-columns: max-content 1fr; gap: 0.25rem 1rem; margin: 0; font-size: 0.875rem; }
dt { font-weight: 600; }
dd { margin: 0; font-family: var(--fonts-academy-mono); color: var(--colors-academy-text-muted); }
.meta { margin: 0; font-family: var(--fonts-academy-mono); font-size: 0.8125rem; color: var(--colors-academy-text-muted); }
.form { display: grid; gap: 0.75rem; max-width: 48rem; }
.form label { display: grid; gap: 0.25rem; font-size: 0.875rem; font-weight: 600; }
input, textarea { font: inherit; padding: 0.5rem 0.625rem; background: var(--colors-academy-input); color: var(--colors-academy-text); border: 1px solid var(--colors-academy-input-border); border-radius: var(--radii-academy-s); }
pre { white-space: pre-wrap; font-family: var(--fonts-academy-text); font-size: 0.875rem; }
.error { color: var(--colors-academy-status-rust); margin: 0; }
a { color: var(--colors-academy-accent); }
</style>
