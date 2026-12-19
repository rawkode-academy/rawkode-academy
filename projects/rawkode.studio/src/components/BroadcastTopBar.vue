<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import type { StudioBroadcastSummary, StudioMode } from "../types";

type Platform = "youtube" | "twitch" | "linkedin" | "x" | "custom";

interface SessionDestinationItem {
  cloudflareOutputUid: string | null;
  destinationId: string;
  enabled: boolean;
  lastError: string | null;
  name: string;
  platform: Platform;
  rtmpUrl: string;
  status: string;
}

const props = defineProps<{
  broadcastState: StudioBroadcastSummary | null;
  mode: StudioMode;
  sessionId?: string;
  sessionTitle?: string;
  streamEnvironment?: "prod" | "test";
  syncStatus: string;
  wsConnected: boolean;
}>();

const emit = defineEmits<{
  "broadcast-change": [summary: StudioBroadcastSummary];
  "update:mode": [mode: StudioMode];
}>();

const destinationsOpen = ref(false);
const destinations = ref<SessionDestinationItem[]>([]);
const platforms = ref<Record<Platform, { label: string; rtmpUrl: string }>>({
  youtube: { label: "YouTube", rtmpUrl: "rtmps://a.rtmp.youtube.com/live2" },
  twitch: { label: "Twitch", rtmpUrl: "rtmps://ingest.global-contribute.live-video.net/app" },
  linkedin: { label: "LinkedIn Live", rtmpUrl: "" },
  x: { label: "X / Twitter", rtmpUrl: "" },
  custom: { label: "Custom RTMP", rtmpUrl: "" },
});
const destError = ref("");
const destBusy = ref(false);
const newDestName = ref("");
const newDestPlatform = ref<Platform>("youtube");
const newDestUrl = ref("rtmps://a.rtmp.youtube.com/live2");
const newDestKey = ref("");

const broadcastBusy = ref(false);
const broadcastError = ref("");
const inviteCopied = ref(false);
const inviteBusy = ref(false);
const nowMs = ref(Date.now());
let timerInterval: number | undefined;
let pollInterval: number | undefined;

const effectiveState = computed(() => props.broadcastState?.state ?? "idle");
const isLive = computed(() => effectiveState.value === "live");
const isStarting = computed(
  () => effectiveState.value === "starting" || effectiveState.value === "connecting",
);
const enabledDestinationsCount = computed(
  () => destinations.value.filter((dest) => dest.enabled).length,
);

const elapsedLabel = computed(() => {
  const startedAt = props.broadcastState?.startedAt;
  if (!startedAt || (!isLive.value && !isStarting.value)) return "00:00:00";
  const elapsed = Math.max(0, Math.floor(nowMs.value / 1000) - startedAt);
  const hours = String(Math.floor(elapsed / 3600)).padStart(2, "0");
  const minutes = String(Math.floor((elapsed % 3600) / 60)).padStart(2, "0");
  const seconds = String(elapsed % 60).padStart(2, "0");
  return `${hours}:${minutes}:${seconds}`;
});

const statusBadgeLabel = computed(() => {
  if (effectiveState.value === "live") return "LIVE";
  if (effectiveState.value === "connecting") return "CONNECTING";
  if (effectiveState.value === "starting") return "STARTING";
  if (effectiveState.value === "stopping") return "STOPPING";
  if (effectiveState.value === "failed") return "ERROR";
  return "OFFLINE";
});

watch(newDestPlatform, (platform) => {
  const preset = platforms.value[platform];
  if (preset?.rtmpUrl) newDestUrl.value = preset.rtmpUrl;
});

async function loadDestinations(): Promise<void> {
  if (!props.sessionId) return;
  try {
    const response = await fetch(`/api/studio/destinations?sessionId=${encodeURIComponent(props.sessionId)}`);
    const data = await response.json().catch(() => ({}));
    if (response.ok) {
      destinations.value = data.destinations ?? [];
      if (data.platforms) platforms.value = data.platforms;
    }
  } catch {
    // Non-fatal while offline.
  }
}

async function toggleDestination(item: SessionDestinationItem): Promise<void> {
  if (!props.sessionId) return;
  destBusy.value = true;
  destError.value = "";
  try {
    const response = await fetch("/api/studio/destinations", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        action: "toggle-session",
        destinationId: item.destinationId,
        enabled: !item.enabled,
        sessionId: props.sessionId,
      }),
    });
    const data = await response.json().catch(() => ({}));
    if (!response.ok) throw new Error(data.error ?? "Failed to update destination.");
    destinations.value = data.destinations ?? [];
  } catch (error) {
    destError.value = error instanceof Error ? error.message : "Failed to update destination.";
  } finally {
    destBusy.value = false;
  }
}

async function createDestination(): Promise<void> {
  if (!props.sessionId) return;
  destBusy.value = true;
  destError.value = "";
  try {
    const createResponse = await fetch("/api/studio/destinations", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        action: "create",
        defaultEnabled: true,
        name: newDestName.value,
        platform: newDestPlatform.value,
        rtmpUrl: newDestUrl.value,
        streamKey: newDestKey.value,
      }),
    });
    const created = await createResponse.json().catch(() => ({}));
    if (!createResponse.ok) throw new Error(created.error ?? "Failed to save destination.");
    newDestName.value = "";
    newDestKey.value = "";
    await loadDestinations();
  } catch (error) {
    destError.value = error instanceof Error ? error.message : "Failed to save destination.";
  } finally {
    destBusy.value = false;
  }
}

async function pollBroadcastStatus(): Promise<void> {
  if (!props.sessionId) return;
  try {
    const response = await fetch(`/api/studio/broadcast?sessionId=${encodeURIComponent(props.sessionId)}`, {
      cache: "no-store",
    });
    if (!response.ok) return;
    const summary = (await response.json()) as StudioBroadcastSummary;
    emit("broadcast-change", summary);
  } catch {
    // Retry on next tick.
  }
}

async function toggleBroadcast(): Promise<void> {
  if (!props.sessionId || broadcastBusy.value) return;
  broadcastError.value = "";

  if (isLive.value || isStarting.value) {
    if (!window.confirm("End this live broadcast for all destinations?")) return;
    broadcastBusy.value = true;
    try {
      const response = await fetch("/api/studio/broadcast", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ action: "stop", sessionId: props.sessionId }),
      });
      const data = await response.json().catch(() => ({}));
      if (!response.ok) throw new Error(data.error ?? "Failed to stop broadcast.");
      emit("broadcast-change", data as StudioBroadcastSummary);
    } catch (error) {
      broadcastError.value = error instanceof Error ? error.message : "Failed to stop broadcast.";
    } finally {
      broadcastBusy.value = false;
    }
    return;
  }

  if (props.streamEnvironment === "prod") {
    const destLabel = enabledDestinationsCount.value > 0
      ? `Rawkode + ${enabledDestinationsCount.value} destination(s)`
      : "Rawkode";
    if (!window.confirm(`Go LIVE in PRODUCTION to ${destLabel}?`)) return;
  }

  broadcastBusy.value = true;
  try {
    const response = await fetch("/api/studio/broadcast", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        action: "start",
        destinationIds: destinations.value.filter((d) => d.enabled).map((d) => d.destinationId),
        sessionId: props.sessionId,
      }),
    });
    const data = await response.json().catch(() => ({}));
    if (!response.ok) throw new Error(data.error ?? "Failed to start broadcast.");
    emit("broadcast-change", data as StudioBroadcastSummary);
  } catch (error) {
    broadcastError.value = error instanceof Error ? error.message : "Failed to start broadcast.";
  } finally {
    broadcastBusy.value = false;
  }
}

async function copyInviteLink(): Promise<void> {
  if (!props.sessionId || inviteBusy.value) return;
  inviteBusy.value = true;
  try {
    const response = await fetch("/api/studio/invite", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ sessionId: props.sessionId }),
    });
    const data = await response.json().catch(() => ({}));
    if (!response.ok || !data.inviteUrl) throw new Error(data.error ?? "Invite failed.");
    await navigator.clipboard.writeText(data.inviteUrl);
    inviteCopied.value = true;
    window.setTimeout(() => {
      inviteCopied.value = false;
    }, 2400);
  } catch (error) {
    broadcastError.value = error instanceof Error ? error.message : "Could not copy invite link.";
  } finally {
    inviteBusy.value = false;
  }
}

onMounted(() => {
  void loadDestinations();
  void pollBroadcastStatus();
  timerInterval = window.setInterval(() => {
    nowMs.value = Date.now();
  }, 1000);
  pollInterval = window.setInterval(() => {
    if (isLive.value || isStarting.value) {
      void pollBroadcastStatus();
    }
  }, 3000);
});

onBeforeUnmount(() => {
  if (timerInterval !== undefined) window.clearInterval(timerInterval);
  if (pollInterval !== undefined) window.clearInterval(pollInterval);
});
</script>

<template>
  <header class="sy-top-bar">
    <div class="sy-top-left">
      <span class="brand-mark" aria-hidden="true">RS</span>
      <div class="sy-title-group">
        <h1>{{ sessionTitle ?? "Rawkode Studio" }}</h1>
        <div class="sy-meta-row">
          <span class="sy-status-pill" :data-state="effectiveState">{{ statusBadgeLabel }}</span>
          <span v-if="isLive || isStarting" class="sy-timer">{{ elapsedLabel }}</span>
          <span class="sy-env-tag">{{ streamEnvironment === "prod" ? "PROD" : "TEST" }}</span>
          <span class="sy-sync-dot" :class="{ connected: wsConnected }" :title="wsConnected ? 'Realtime sync active' : `Sync: ${syncStatus}`">
            {{ wsConnected ? "Live sync" : syncStatus }}
          </span>
        </div>
      </div>
    </div>

    <div class="sy-top-right">
      <span v-if="broadcastError" class="sy-inline-error" role="alert">{{ broadcastError }}</span>

      <div class="sy-mode-toggle" role="group" aria-label="Studio mode">
        <button
          type="button"
          :class="{ active: mode === 'stage' }"
          @click="emit('update:mode', 'stage')"
        >
          Stage
        </button>
        <button
          type="button"
          :class="{ active: mode === 'director' }"
          @click="emit('update:mode', 'director')"
        >
          Director
        </button>
      </div>

      <button
        class="sy-btn sy-btn-ghost"
        type="button"
        :disabled="inviteBusy"
        @click="copyInviteLink"
      >
        {{ inviteCopied ? "Invite copied" : "Invite" }}
      </button>

      <div class="sy-dest-anchor">
        <button
          class="sy-btn sy-btn-ghost"
          type="button"
          :aria-expanded="destinationsOpen"
          @click="destinationsOpen = !destinationsOpen"
        >
          Destinations
          <span class="sy-badge">{{ enabledDestinationsCount + 1 }}</span>
        </button>

        <div v-if="destinationsOpen" class="sy-dest-popover" role="dialog" aria-label="Broadcast destinations">
          <div class="sy-dest-head">
            <strong>Broadcast destinations</strong>
            <button type="button" class="sy-icon-btn" aria-label="Close" @click="destinationsOpen = false">×</button>
          </div>
          <p v-if="destError" class="sy-inline-error">{{ destError }}</p>

          <ul class="sy-dest-list">
            <li class="sy-dest-item sy-dest-always">
              <div>
                <strong>Rawkode Academy</strong>
                <small>HLS / LL-HLS (~3–5s) · always included</small>
              </div>
              <span class="sy-dest-status">ON</span>
            </li>
            <li v-for="item in destinations" :key="item.destinationId" class="sy-dest-item">
              <div>
                <strong>{{ item.name }}</strong>
                <small>{{ platforms[item.platform]?.label ?? item.platform }} · {{ item.status }}</small>
                <small v-if="item.lastError" class="sy-inline-error">{{ item.lastError }}</small>
              </div>
              <label class="sy-switch">
                <input
                  type="checkbox"
                  :checked="item.enabled"
                  :disabled="destBusy"
                  @change="toggleDestination(item)"
                />
                <span>{{ item.enabled ? "On" : "Off" }}</span>
              </label>
            </li>
          </ul>

          <form class="sy-dest-form" @submit.prevent="createDestination">
            <strong>Add destination</strong>
            <div class="sy-dest-row">
              <select v-model="newDestPlatform" aria-label="Platform">
                <option value="youtube">YouTube</option>
                <option value="twitch">Twitch</option>
                <option value="linkedin">LinkedIn</option>
                <option value="x">X / Twitter</option>
                <option value="custom">Custom RTMP</option>
              </select>
              <input v-model="newDestName" required placeholder="Channel name" />
            </div>
            <input v-model="newDestUrl" required type="url" placeholder="rtmps://..." />
            <input v-model="newDestKey" required type="password" autocomplete="off" placeholder="Stream key (encrypted at rest)" />
            <button class="sy-btn sy-btn-primary" type="submit" :disabled="destBusy">Save destination</button>
          </form>
        </div>
      </div>

      <button
        class="sy-btn sy-btn-golive"
        :class="{ 'is-live': isLive || isStarting }"
        type="button"
        :disabled="broadcastBusy"
        @click="toggleBroadcast"
      >
        {{
          broadcastBusy
            ? "Working…"
            : isLive
              ? "End Broadcast"
              : isStarting
                ? "Cancel Live"
                : "Go Live"
        }}
      </button>
    </div>
  </header>
</template>

<style scoped>
.sy-top-bar {
  grid-column: 1 / -1;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  padding: 0 16px;
  min-height: 58px;
  border-bottom: 1px solid rgba(255, 255, 255, 0.1);
  background: rgba(7, 9, 13, 0.96);
  position: relative;
  z-index: 30;
}
.sy-top-left, .sy-top-right, .sy-meta-row {
  display: flex;
  align-items: center;
  gap: 10px;
  min-width: 0;
}
.sy-title-group { min-width: 0; }
.sy-title-group h1 {
  margin: 0;
  font-size: 15px;
  color: #fff;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.sy-status-pill {
  padding: 2px 8px;
  border-radius: 999px;
  font-size: 10px;
  font-weight: 800;
  letter-spacing: 0.04em;
  background: rgba(255, 255, 255, 0.1);
  color: #b8c7cf;
}
.sy-status-pill[data-state="live"] {
  background: #e11d48;
  color: #fff;
}
.sy-status-pill[data-state="starting"],
.sy-status-pill[data-state="connecting"] {
  background: #d97706;
  color: #fff;
}
.sy-status-pill[data-state="failed"] {
  background: #991b1b;
  color: #fecaca;
}
.sy-timer {
  font-variant-numeric: tabular-nums;
  font-size: 12px;
  font-weight: 700;
  color: #f8fafc;
}
.sy-env-tag {
  font-size: 10px;
  font-weight: 800;
  color: #83eee4;
}
.sy-sync-dot {
  font-size: 11px;
  color: #94a3b8;
}
.sy-sync-dot.connected { color: #39d5c5; }
.sy-mode-toggle {
  display: inline-flex;
  padding: 2px;
  border-radius: 7px;
  background: rgba(255, 255, 255, 0.07);
}
.sy-mode-toggle button {
  padding: 5px 10px;
  border: 0;
  border-radius: 5px;
  background: transparent;
  color: #b8c7cf;
  font-size: 12px;
  font-weight: 700;
}
.sy-mode-toggle button.active {
  background: #1e293b;
  color: #fff;
}
.sy-btn {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-height: 34px;
  padding: 0 12px;
  border-radius: 7px;
  border: 1px solid rgba(255, 255, 255, 0.14);
  font-size: 12px;
  font-weight: 800;
  white-space: nowrap;
}
.sy-btn-ghost { background: rgba(255, 255, 255, 0.06); color: #edf4f8; }
.sy-btn-primary { background: #39d5c5; color: #041014; border-color: transparent; }
.sy-btn-golive { background: #e11d48; color: #fff; border-color: transparent; padding: 0 16px; }
.sy-btn-golive.is-live { background: #b91c1c; }
.sy-badge {
  display: inline-grid;
  place-items: center;
  min-width: 18px;
  height: 18px;
  padding: 0 5px;
  border-radius: 999px;
  background: #39d5c5;
  color: #041014;
  font-size: 10px;
  font-weight: 900;
}
.sy-dest-anchor { position: relative; }
.sy-dest-popover {
  position: absolute;
  right: 0;
  top: 42px;
  width: 340px;
  padding: 14px;
  border-radius: 10px;
  border: 1px solid rgba(255, 255, 255, 0.14);
  background: #0d1118;
  box-shadow: 0 24px 64px rgba(0, 0, 0, 0.65);
  display: grid;
  gap: 12px;
}
.sy-dest-head { display: flex; justify-content: space-between; align-items: center; color: #fff; }
.sy-icon-btn { border: 0; background: transparent; color: #94a3b8; font-size: 18px; }
.sy-dest-list { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
.sy-dest-item {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 10px;
  padding: 9px 10px;
  border-radius: 7px;
  background: rgba(255, 255, 255, 0.05);
}
.sy-dest-item strong { display: block; font-size: 13px; color: #fff; }
.sy-dest-item small { display: block; font-size: 11px; color: #94a3b8; }
.sy-dest-status { font-size: 10px; font-weight: 800; color: #39d5c5; }
.sy-switch { display: inline-flex; align-items: center; gap: 5px; font-size: 12px; color: #dce8ec; }
.sy-dest-form { display: grid; gap: 8px; padding-top: 8px; border-top: 1px solid rgba(255, 255, 255, 0.1); }
.sy-dest-form strong { font-size: 12px; color: #e2e8f0; }
.sy-dest-row { display: grid; grid-template-columns: 110px minmax(0, 1fr); gap: 6px; }
.sy-dest-form input, .sy-dest-form select {
  min-height: 32px;
  padding: 0 8px;
  border-radius: 6px;
  border: 1px solid rgba(255, 255, 255, 0.14);
  background: #070a0f;
  color: #fff;
  font-size: 12px;
}
.sy-inline-error { color: #ffb4a4 !important; font-size: 11px; max-width: 240px; }
</style>
