<script lang="ts" setup>
import "vidstack/player/styles/default/theme.css";
import "vidstack/player/styles/default/layouts/video.css";
import "vidstack/player";
import "vidstack/player/layouts/default";
import "vidstack/player/ui";
import { actions } from "astro:actions";
import { onMounted, onUnmounted, ref } from "vue";
import { academyWatch } from "@rawkodeacademy/design-system";
import { startTimeFromUrl } from "@/lib/video-deep-link";

const props = defineProps<{
	video: string;
	thumbnailUrl: string;
	autoPlay?: boolean;
	initialPosition?: number;
	isAuthenticated?: boolean;
}>();
const watch = academyWatch();

// Pages are prerendered and identical for everyone, so unless a caller passes
// them in, whether the visitor is signed in and where they left off is
// resolved in the browser.
const signedIn = ref(props.isAuthenticated ?? false);
const savedPosition = ref(props.initialPosition ?? 0);

async function resolveViewer(): Promise<void> {
	if (props.isAuthenticated !== undefined) return;
	try {
		const response = await fetch(
			`/api/watch-position?videoId=${encodeURIComponent(props.video)}`,
			{ credentials: "same-origin", cache: "no-store" },
		);
		if (!response.ok) return;
		const body = (await response.json()) as { positionSeconds?: number };
		signedIn.value = true;
		savedPosition.value = body.positionSeconds ?? 0;
	} catch {
		// Resume is a nicety; the video plays from the start without it.
	}
}

const progressMilestones = ref<Set<number>>(new Set());
let savePositionTimeout: ReturnType<typeof setTimeout> | null = null;
let lastSavedPosition = 0;
const SAVE_INTERVAL_MS = 10000; // Save every 10 seconds during playback
const MIN_POSITION_CHANGE = 5; // Only save if position changed by at least 5 seconds

type VideoAnalyticsEvent =
	| { action: "played"; video: string; seconds: number }
	| { action: "paused"; video: string; seconds: number }
	| { action: "seeked"; video: string; seconds: number }
	| { action: "completed"; video: string }
	| { action: "progressed"; video: string; percent: number };

async function trackVideoEvent(event: VideoAnalyticsEvent) {
	try {
		await actions.trackVideoEvent(event);
	} catch (error) {
		if (error instanceof Error) {
			console.error("Failed to track video event:", error.message);
		} else {
			console.error("Failed to track video event:", error);
		}
	}
}

async function saveWatchPosition(positionSeconds: number) {
	// Only save if authenticated and position changed significantly
	if (!signedIn.value) return;
	if (Math.abs(positionSeconds - lastSavedPosition) < MIN_POSITION_CHANGE)
		return;

	try {
		await actions.updateWatchPosition({
			videoId: props.video,
			positionSeconds: Math.floor(positionSeconds),
		});
		lastSavedPosition = positionSeconds;
	} catch (error) {
		// Silently fail - watch history is not critical
		console.debug("Failed to save watch position:", error);
	}
}

function scheduleSavePosition(positionSeconds: number) {
	if (savePositionTimeout) {
		clearTimeout(savePositionTimeout);
	}
	savePositionTimeout = setTimeout(() => {
		saveWatchPosition(positionSeconds);
	}, SAVE_INTERVAL_MS);
}

onMounted(() => {
	// Get the media player element
	const playerEl = document.querySelector("media-player");
	if (!playerEl) return;

	// Handle media events
	// Deep-link start time from #t=SECONDS or ?t=SECONDS wins over the saved position.
	const deepLink = startTimeFromUrl(new URL(window.location.href));
	const startAt = (seconds: number) => {
		if (Number.isNaN(seconds) || seconds <= 0) return;
		const mediaEl = playerEl.querySelector("video");
		if (!mediaEl) return;
		const setStart = () => {
			try {
				mediaEl.currentTime = seconds;
				lastSavedPosition = seconds;
			} catch {}
		};
		if (mediaEl.readyState >= 1) setStart();
		else mediaEl.addEventListener("loadedmetadata", setStart, { once: true });
	};
	if (deepLink != null) {
		startAt(deepLink);
		void resolveViewer();
	} else if (props.isAuthenticated !== undefined) {
		startAt(savedPosition.value);
	} else {
		void resolveViewer().then(() => {
			const mediaEl = playerEl.querySelector("video");
			// Do not yank the playhead if the visitor already started watching.
			if (!mediaEl || mediaEl.currentTime < 1) startAt(savedPosition.value);
		});
	}

	playerEl.addEventListener("play", () => {
		const mediaEl = playerEl.querySelector("video");
		if (!mediaEl) return;

		const event: VideoAnalyticsEvent = {
			action: "played",
			video: props.video,
			seconds: mediaEl.currentTime || 0,
		};
		trackVideoEvent(event);
	});

	playerEl.addEventListener("pause", () => {
		const mediaEl = playerEl.querySelector("video");
		if (!mediaEl) return;

		const currentTime = mediaEl.currentTime || 0;

		const event: VideoAnalyticsEvent = {
			action: "paused",
			video: props.video,
			seconds: currentTime,
		};
		trackVideoEvent(event);

		// Save watch position on pause
		saveWatchPosition(currentTime);
	});

	playerEl.addEventListener("seeked", () => {
		const mediaEl = playerEl.querySelector("video");
		if (!mediaEl) return;

		const currentTime = mediaEl.currentTime || 0;

		const event: VideoAnalyticsEvent = {
			action: "seeked",
			video: props.video,
			seconds: currentTime,
		};
		trackVideoEvent(event);

		// Save watch position after seeking
		saveWatchPosition(currentTime);
	});

	playerEl.addEventListener("ended", () => {
		const event: VideoAnalyticsEvent = {
			action: "completed",
			video: props.video,
		};
		trackVideoEvent(event);

		// Clear scheduled save and save final position (0 to indicate completed)
		if (savePositionTimeout) {
			clearTimeout(savePositionTimeout);
			savePositionTimeout = null;
		}
	});

	playerEl.addEventListener("timeupdate", () => {
		const mediaEl = playerEl.querySelector("video");
		if (!mediaEl || !mediaEl.duration) return;

		const currentTime = mediaEl.currentTime;
		const progress = Math.floor((currentTime / mediaEl.duration) * 100);

		const milestones = [5, 10, 25, 50, 75, 95];
		for (const milestone of milestones) {
			if (progress >= milestone && !progressMilestones.value.has(milestone)) {
				progressMilestones.value.add(milestone);
				const event: VideoAnalyticsEvent = {
					action: "progressed",
					video: props.video,
					percent: milestone,
				};
				trackVideoEvent(event);
			}
		}

		// Schedule periodic save of watch position during playback
		scheduleSavePosition(currentTime);
	});
});

onUnmounted(() => {
	// Clean up timeout
	if (savePositionTimeout) {
		clearTimeout(savePositionTimeout);
		savePositionTimeout = null;
	}

	// Try to save final position on unmount
	const playerEl = document.querySelector("media-player");
	const mediaEl = playerEl?.querySelector("video");
	if (mediaEl && signedIn.value) {
		const currentTime = mediaEl.currentTime || 0;
		if (currentTime > 0) {
			// Use sendBeacon for reliable save on page unload
			navigator.sendBeacon?.(
				"/api/watch-position",
				JSON.stringify({
					videoId: props.video,
					positionSeconds: Math.floor(currentTime),
				}),
			);
		}
	}
});
</script>

<template>
	<div :class="watch.player">
		<media-player
			:autoplay="!!autoPlay"
			:class="watch.playerSurface"
			playsinline
		>
			<media-provider>
				<source :src="`https://content.rawkode.academy/videos/${video}/stream.m3u8`" type="application/x-mpegurl" />
				<track :src="`https://content.rawkode.academy/videos/${video}/captions/en.vtt`" kind="subtitles" label="English" lang="en-US" default />
				<track kind="chapters" :src="`/api/chapters/${video}`" label="Chapters" default />
				<media-poster class="vds-poster" :src="thumbnailUrl" :alt="`Thumbnail for ${video}`"></media-poster>
			</media-provider>
			<media-video-layout></media-video-layout>
		</media-player>
	</div>
</template>
