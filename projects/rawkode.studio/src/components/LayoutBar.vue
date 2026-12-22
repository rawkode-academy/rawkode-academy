<script setup lang="ts">
import type { SceneLayout } from "../types";

defineProps<{
  activeLayout?: SceneLayout;
  programSceneId: string;
}>();

const emit = defineEmits<{
  "apply-layout": [layout: SceneLayout];
  "cut-scene": [sceneId: string];
}>();

const layoutOptions: Array<{ id: SceneLayout; label: string; icon: string }> = [
  { id: "solo", label: "Solo", icon: "▭" },
  { id: "side-by-side", label: "Side by side", icon: "▯▯" },
  { id: "dynamic-grid", label: "Grid", icon: "⊞" },
  { id: "spotlight", label: "Spotlight", icon: "◧" },
  { id: "screenshare", label: "Screen + Cam", icon: "▣" },
  { id: "screen-only", label: "Screen Only", icon: "▢" },
];
</script>

<template>
  <nav class="sy-layout-bar" aria-label="Stage layouts">
    <div class="sy-layout-group">
      <button
        v-for="option in layoutOptions"
        :key="option.id"
        type="button"
        class="sy-layout-btn"
        :class="{ active: activeLayout === option.id }"
        :aria-pressed="activeLayout === option.id"
        @click="emit('apply-layout', option.id)"
      >
        <span class="sy-layout-icon" aria-hidden="true">{{ option.icon }}</span>
        <span>{{ option.label }}</span>
      </button>
    </div>

    <div class="sy-layout-divider" aria-hidden="true" />

    <div class="sy-layout-group">
      <button
        type="button"
        class="sy-layout-btn"
        :class="{ active: programSceneId === 'intro' }"
        @click="emit('cut-scene', 'intro')"
      >
        Intro
      </button>
      <button
        type="button"
        class="sy-layout-btn"
        :class="{ active: programSceneId === 'outro' }"
        @click="emit('cut-scene', 'outro')"
      >
        Outro
      </button>
    </div>
  </nav>
</template>

<style scoped>
.sy-layout-bar {
  display: flex;
  align-items: center;
  justify-content: center;
  flex-wrap: wrap;
  gap: 8px;
  padding: 8px 12px;
}
.sy-layout-group {
  display: flex;
  align-items: center;
  gap: 6px;
}
.sy-layout-divider {
  width: 1px;
  height: 22px;
  background: rgba(255, 255, 255, 0.14);
}
.sy-layout-btn {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 6px 10px;
  border-radius: 7px;
  border: 1px solid rgba(255, 255, 255, 0.12);
  background: rgba(255, 255, 255, 0.05);
  color: #cbd5e1;
  font-size: 12px;
  font-weight: 700;
}
.sy-layout-btn:hover {
  background: rgba(255, 255, 255, 0.1);
  color: #fff;
}
.sy-layout-btn.active {
  border-color: #39d5c5;
  background: rgba(57, 213, 197, 0.16);
  color: #83eee4;
}
.sy-layout-icon {
  font-size: 13px;
  line-height: 1;
}
</style>
