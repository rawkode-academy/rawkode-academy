<script setup lang="ts">
import { computed, shallowRef } from "vue";
import { canChangeScreenAdmission, isRealtimeKitScreenSource } from "../studio/programmeMediaGate";
import type { StudioAudioMixControl, StudioSource } from "../types";
import MediaStreamPreview from "./MediaStreamPreview.vue";

const props = defineProps<{
  audioControls?: Record<string, StudioAudioMixControl>;
  audioEnabled: boolean;
  canAdmit: boolean;
  mediaStreams: Map<string, MediaStream>;
  onStageSourceIds: string[];
  roomJoined: boolean;
  screenShareEnabled: boolean;
  sources: StudioSource[];
  videoEnabled: boolean;
}>();

const emit = defineEmits<{
  "audio-mute-change": [sourceId: string, muted: boolean];
  "join-room": [];
  "kick-source": [source: StudioSource];
  "leave-room": [];
  "solo-source": [sourceId: string];
  "source-admission-change": [sourceId: string, admitted: boolean, previewedStream?: MediaStream, previewedTrack?: MediaStreamTrack];
  "toggle-audio": [];
  "toggle-screen-share": [];
  "toggle-video": [];
}>();

const stageCards = computed(() =>
  props.sources.filter((source) => source.type === "camera" || source.type === "screen"),
);
const previews = shallowRef(new Map<string, { stream: MediaStream; track: MediaStreamTrack }>());
const previewKeys = new WeakMap<MediaStream, number>();
let nextPreviewKey = 0;

function isOnStage(sourceId: string): boolean {
  return props.onStageSourceIds.includes(sourceId);
}

function isMuted(sourceId: string): boolean {
  return props.audioControls?.[sourceId]?.muted === true;
}

function getPreviewKey(source: StudioSource): string {
  const stream = props.mediaStreams.get(source.id);
  if (!stream) return source.id;
  let key = previewKeys.get(stream);
  if (key === undefined) {
    key = ++nextPreviewKey;
    previewKeys.set(stream, key);
  }
  return `${source.id}:${key}`;
}

function setPreviewReadiness(
  sourceId: string,
  stream: MediaStream | undefined,
  track: MediaStreamTrack | undefined,
  ready: boolean,
): void {
  const next = new Map(previews.value);
  const tracks = stream?.getVideoTracks() ?? [];
  if (ready && stream && track && tracks.length === 1 && tracks[0] === track && props.mediaStreams.get(sourceId) === stream) {
    next.set(sourceId, { stream, track });
  } else if (!stream || next.get(sourceId)?.stream === stream) {
    next.delete(sourceId);
  }
  previews.value = next;
}

function canChangeAdmission(source: StudioSource): boolean {
  if (!isOnStage(source.id) && !props.canAdmit) return false;
  const preview = previews.value.get(source.id);
  return canChangeScreenAdmission(source, isOnStage(source.id), props.mediaStreams.get(source.id), preview?.stream, preview?.track);
}

function changeAdmission(source: StudioSource): void {
  if (!canChangeAdmission(source)) return;
  const preview = isRealtimeKitScreenSource(source) ? previews.value.get(source.id) : undefined;
  emit("source-admission-change", source.id, !isOnStage(source.id), preview?.stream, preview?.track);
}

function canKick(source: StudioSource): boolean {
  return (
    source.type === "camera" &&
    source.settings?.runtimeSource === "realtimekit" &&
    source.settings?.runtimeSelf !== true &&
    typeof source.settings?.realtimeKitParticipantId === "string"
  );
}
</script>

<template>
  <section class="sy-backstage" aria-label="Backstage and controls">
    <div class="sy-cards-row">
      <p v-if="stageCards.length === 0" class="sy-empty">
        Join the room or invite a guest to see live camera and screen cards here.
      </p>
      <article
        v-for="source in stageCards"
        :key="source.id"
        class="sy-card"
        :class="{ 'on-stage': isOnStage(source.id) }"
      >
        <div class="sy-card-preview">
          <MediaStreamPreview
            v-if="mediaStreams.get(source.id)"
            :key="getPreviewKey(source)"
            :stream="mediaStreams.get(source.id)"
            @readiness-change="(stream, track, ready) => setPreviewReadiness(source.id, stream, track, ready)"
          />
          <div v-else class="sy-card-placeholder">
            <span>{{ source.name.slice(0, 2).toUpperCase() }}</span>
          </div>
          <span class="sy-card-badge" :class="{ live: isOnStage(source.id) }">
            {{ isOnStage(source.id) ? "ON STAGE" : "BACKSTAGE" }}
          </span>
          <span class="sy-card-name">{{ source.name }}</span>
        </div>

        <div class="sy-card-actions">
          <button
            type="button"
            class="sy-card-btn primary"
            :disabled="!canChangeAdmission(source)"
            @click="changeAdmission(source)"
          >
            {{ isOnStage(source.id) ? "Remove" : "Add to stage" }}
          </button>
          <button
            v-if="source.type === 'camera'"
            type="button"
            class="sy-card-btn"
            @click="emit('solo-source', source.id)"
          >
            Solo
          </button>
          <button
            type="button"
            class="sy-card-btn"
            :aria-pressed="isMuted(source.id)"
            @click="emit('audio-mute-change', source.id, !isMuted(source.id))"
          >
            {{ isMuted(source.id) ? "Unmute" : "Mute" }}
          </button>
          <button
            v-if="canKick(source)"
            type="button"
            class="sy-card-btn danger"
            @click="emit('kick-source', source)"
          >
            Kick
          </button>
        </div>
      </article>
    </div>

    <div class="sy-media-bar" role="toolbar" aria-label="Media controls">
      <button v-if="!roomJoined" type="button" class="sy-ctrl-btn join" @click="emit('join-room')">
        Join Studio
      </button>
      <template v-else>
        <button type="button" class="sy-ctrl-btn" :class="{ muted: !audioEnabled }" @click="emit('toggle-audio')">
          {{ audioEnabled ? "Mute Mic" : "Unmute Mic" }}
        </button>
        <button type="button" class="sy-ctrl-btn" :class="{ muted: !videoEnabled }" @click="emit('toggle-video')">
          {{ videoEnabled ? "Stop Cam" : "Start Cam" }}
        </button>
        <button type="button" class="sy-ctrl-btn" :class="{ active: screenShareEnabled }" @click="emit('toggle-screen-share')">
          {{ screenShareEnabled ? "Stop Share" : "Share Screen" }}
        </button>
        <button type="button" class="sy-ctrl-btn danger" @click="emit('leave-room')">
          Leave
        </button>
      </template>
    </div>
  </section>
</template>

<style scoped>
.sy-backstage {
  display: grid;
  grid-template-rows: minmax(0, 1fr) auto;
  gap: 8px;
  padding: 10px 14px;
  border-top: 1px solid rgba(255, 255, 255, 0.1);
  background: rgba(8, 10, 15, 0.94);
  min-width: 0;
}
.sy-cards-row {
  display: flex;
  align-items: stretch;
  gap: 10px;
  overflow-x: auto;
  min-width: 0;
}
.sy-empty {
  margin: auto;
  color: #94a3b8;
  font-size: 13px;
}
.sy-card {
  flex: 0 0 196px;
  display: grid;
  grid-template-rows: minmax(0, 1fr) auto;
  border-radius: 8px;
  border: 2px solid rgba(255, 255, 255, 0.12);
  background: #0d121a;
  overflow: hidden;
}
.sy-card.on-stage {
  border-color: #39d5c5;
}
.sy-card-preview {
  position: relative;
  aspect-ratio: 16 / 9;
  background: #070a0f;
  overflow: hidden;
}
.sy-card-preview :deep(video) {
  width: 100%;
  height: 100%;
  object-fit: cover;
  display: block;
}
.sy-card-placeholder {
  width: 100%;
  height: 100%;
  display: grid;
  place-items: center;
  background: linear-gradient(135deg, #131c28, #0c1018);
  color: #94a3b8;
  font-weight: 800;
  font-size: 18px;
}
.sy-card-badge {
  position: absolute;
  top: 6px;
  left: 6px;
  padding: 2px 6px;
  border-radius: 4px;
  background: rgba(0, 0, 0, 0.72);
  color: #cbd5e1;
  font-size: 9px;
  font-weight: 800;
}
.sy-card-badge.live {
  background: #39d5c5;
  color: #041014;
}
.sy-card-name {
  position: absolute;
  left: 6px;
  right: 6px;
  bottom: 5px;
  font-size: 11px;
  font-weight: 700;
  color: #fff;
  text-shadow: 0 1px 4px rgba(0, 0, 0, 0.9);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.sy-card-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
  padding: 6px;
}
.sy-card-btn {
  flex: 1 1 auto;
  padding: 4px 6px;
  border-radius: 5px;
  border: 1px solid rgba(255, 255, 255, 0.1);
  background: rgba(255, 255, 255, 0.06);
  color: #e2e8f0;
  font-size: 10px;
  font-weight: 700;
}
.sy-card-btn.primary {
  background: rgba(57, 213, 197, 0.18);
  border-color: rgba(57, 213, 197, 0.4);
  color: #83eee4;
}
.sy-card-btn.danger { color: #fda4af; }
.sy-media-bar {
  display: flex;
  justify-content: center;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}
.sy-ctrl-btn {
  min-height: 36px;
  padding: 0 14px;
  border-radius: 8px;
  border: 1px solid rgba(255, 255, 255, 0.14);
  background: rgba(255, 255, 255, 0.07);
  color: #f1f5f9;
  font-size: 12px;
  font-weight: 800;
}
.sy-ctrl-btn.join {
  background: #39d5c5;
  color: #041014;
  border-color: transparent;
}
.sy-ctrl-btn.active {
  background: rgba(57, 213, 197, 0.22);
  border-color: #39d5c5;
  color: #83eee4;
}
.sy-ctrl-btn.muted {
  background: rgba(225, 29, 72, 0.2);
  border-color: rgba(225, 29, 72, 0.45);
  color: #fecdd3;
}
.sy-ctrl-btn.danger { color: #fda4af; }
</style>
