<script setup lang="ts">
import RealtimeKitClient from "@cloudflare/realtimekit";
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import { createProgrammeAudioMixer } from "../audio/programmeAudioMixer";
import { selectProgrammeAudioStreams } from "../audio/programmeAudioSources";
import { renderProgramCanvas } from "../canvas/programRenderer";
import { useCanvasRenderLoop } from "../canvas/useCanvasRenderLoop";
import { mapRealtimeKitParticipantSources, type RealtimeKitParticipant } from "../realtimekit/participantSources";
import { filterProgrammeScreenLayers, selectRoomProgrammeStreams } from "../studio/programmeMediaGate";
import { useStudioMachine } from "../studio/useStudioMachine";

const props = defineProps<{
  renderToken: string;
  sessionId: string;
}>();

const canvasElement = ref<HTMLCanvasElement | null>(null);
const audioMixer = createProgrammeAudioMixer();
const roomStreams = shallowRef(new Map<string, MediaStream>());
const roomSources = shallowRef(new Map<string, import("../types").StudioSource>());
const mediaVideoElements = new Map<string, HTMLVideoElement>();
const statusMessage = ref("Initializing");
let meeting: Awaited<ReturnType<typeof RealtimeKitClient.init>> | null = null;
let resnapshotTimer: number | undefined;
let audioElement: HTMLAudioElement | undefined;
let disposed = false;

const { state, programLayers } = useStudioMachine(undefined, {
  readOnly: true,
  renderToken: props.renderToken,
  sessionId: props.sessionId,
  synchronize: true,
});

const safeProgramLayers = computed(() =>
  filterProgrammeScreenLayers(programLayers.value, state.value.sources),
);

const programmeScreenSourceId = computed(() =>
  safeProgramLayers.value.find((layer) => layer.type === "screen")?.sourceId ?? "",
);

const filteredStreams = computed(() =>
  selectRoomProgrammeStreams(roomStreams.value, roomSources.value),
);

const programmeAudioStreams = computed(() =>
  selectProgrammeAudioStreams(
    filteredStreams.value,
    state.value.sources,
    programmeScreenSourceId.value,
    state.value.onStageSourceIds,
  ),
);

const activeBanner = computed(() => {
  const id = state.value.activeBannerId;
  if (!id) return null;
  return state.value.banners?.find((banner) => banner.id === id) ?? null;
});

function syncVideoElements(streams: Map<string, MediaStream>): void {
  for (const [sourceId, stream] of streams) {
    const existing = mediaVideoElements.get(sourceId);
    if (existing?.srcObject === stream) continue;
    if (existing) {
      existing.pause();
      existing.srcObject = null;
    }
    const video = document.createElement("video");
    video.autoplay = true;
    video.muted = true;
    video.playsInline = true;
    video.srcObject = stream;
    video.play().catch(() => undefined);
    mediaVideoElements.set(sourceId, video);
  }
  for (const [sourceId, video] of mediaVideoElements) {
    if (streams.has(sourceId)) continue;
    video.pause();
    video.srcObject = null;
    mediaVideoElements.delete(sourceId);
  }
}

watch(filteredStreams, (streams) => {
  syncVideoElements(streams);
  renderLoop.queuePaint();
}, { immediate: true });

watch(programmeAudioStreams, (streams) => {
  audioMixer.reconcile(streams);
}, { immediate: true });

watch(() => state.value.audioMix, (mix) => {
  audioMixer.reconcileControls(mix ?? {});
}, { deep: true, immediate: true });

let markedReady = false;

async function paint(timestamp = performance.now()): Promise<void> {
  const canvas = canvasElement.value;
  if (!canvas) return;
  const { width, height } = state.value.resolution;
  if (canvas.width !== width || canvas.height !== height) {
    canvas.width = width;
    canvas.height = height;
  }
  const context = canvas.getContext("2d");
  if (!context) return;
  await renderProgramCanvas(context, {
    activeBanner: activeBanner.value,
    activeOverlays: state.value.activeOverlays,
    activeStinger: state.value.activeStinger,
    brand: state.value.brand,
    isRecording: false,
    layers: safeProgramLayers.value,
    mediaVideoElements,
    resolution: state.value.resolution,
    timestamp,
  });
  if (!markedReady) {
    markedReady = true;
    (window as unknown as { __STUDIO_PROGRAM_READY__?: boolean }).__STUDIO_PROGRAM_READY__ = true;
  }
}

const renderLoop = useCanvasRenderLoop(paint, () => true);

function syncRoomMedia(): void {
  if (!meeting) return;
  const joined = [...meeting.participants.joined.values()] as unknown as RealtimeKitParticipant[];
  const active = [...meeting.participants.active.values()] as unknown as RealtimeKitParticipant[];
  const mapping = mapRealtimeKitParticipantSources([...joined, ...active], props.sessionId, joined);
  const nextStreams = new Map<string, MediaStream>();
  for (const entry of mapping.streams) {
    nextStreams.set(entry.sourceId, new MediaStream(entry.tracks));
  }
  roomSources.value = new Map(mapping.sources.map((source) => [source.id, source]));
  roomStreams.value = nextStreams;
}

onMounted(async () => {
  renderLoop.queuePaint();
  try {
    await audioMixer.resume();
    const mixedTrack = audioMixer.getOutputTrack();
    if (mixedTrack) {
      audioElement = document.createElement("audio");
      audioElement.autoplay = true;
      audioElement.srcObject = new MediaStream([mixedTrack]);
      audioElement.play().catch(() => undefined);
    }
  } catch {
    // Headless container unlocks audio automatically; continue rendering.
  }

  const params = new URLSearchParams(window.location.search);
  const authToken = params.get("authToken")?.trim() ?? "";
  if (!authToken) {
    statusMessage.value = "Waiting for RealtimeKit authToken";
    return;
  }

  try {
    statusMessage.value = "Joining room";
    const client = await RealtimeKitClient.init({
      authToken,
      defaults: { audio: false, video: false },
    });
    if (disposed) {
      await client.leave().catch(() => undefined);
      return;
    }
    meeting = client;
    if (!client.self.roomJoined) {
      await client.joinRoom();
    }
    syncRoomMedia();
    resnapshotTimer = window.setInterval(syncRoomMedia, 500);
    statusMessage.value = "On air";
  } catch (error) {
    statusMessage.value = error instanceof Error ? error.message : "Failed to join room";
  }
});

onBeforeUnmount(() => {
  disposed = true;
  renderLoop.stop();
  if (resnapshotTimer !== undefined) window.clearInterval(resnapshotTimer);
  if (audioElement) {
    audioElement.pause();
    audioElement.srcObject = null;
  }
  for (const video of mediaVideoElements.values()) {
    video.pause();
    video.srcObject = null;
  }
  mediaVideoElements.clear();
  void audioMixer.close();
  void meeting?.leave().catch(() => undefined);
});
</script>

<template>
  <main class="program-renderer" :data-status="statusMessage">
    <canvas ref="canvasElement" class="program-canvas" />
  </main>
</template>

<style>
html, body {
  margin: 0;
  padding: 0;
  width: 100vw;
  height: 100vh;
  overflow: hidden;
  background: #000;
}
.program-renderer {
  width: 100vw;
  height: 100vh;
  display: grid;
  place-items: center;
  background: #000;
  overflow: hidden;
}
.program-canvas {
  width: 100vw;
  height: 100vh;
  object-fit: contain;
  display: block;
}
</style>
