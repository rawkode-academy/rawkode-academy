<script setup lang="ts">
import { ref } from "vue";
import type {
  StudioAudioMixControl,
  StudioBanner,
  StudioBrandConfig,
  StudioBrandTheme,
  StudioChatMessage,
  StudioSource,
} from "../types";

type SidebarTab = "banners" | "brand" | "chat" | "audio";

const props = defineProps<{
  activeBannerId?: string | null;
  audioControls: Record<string, StudioAudioMixControl>;
  banners: StudioBanner[];
  brand: StudioBrandConfig;
  chatMessages: StudioChatMessage[];
  lowerThirdComment: string;
  lowerThirdSpeaker: string;
  sources: StudioSource[];
}>();

const emit = defineEmits<{
  "add-banner": [text: string, subtext: string, ticker: boolean];
  "audio-gain-change": [sourceId: string, gain: number];
  "audio-mute-change": [sourceId: string, muted: boolean];
  "clear-banner": [];
  "clear-lower-third": [];
  "delete-banner": [bannerId: string];
  "send-chat": [text: string];
  "show-lower-third": [];
  "toggle-banner": [bannerId: string];
  "update-brand": [patch: Partial<StudioBrandConfig>];
  "update-lower-third-comment": [value: string];
  "update-lower-third-speaker": [value: string];
}>();

const activeTab = ref<SidebarTab>("banners");
const bannerText = ref("");
const bannerSubtext = ref("");
const bannerTicker = ref(false);
const chatDraft = ref("");
const accents = ["#39d5c5", "#7688ff", "#ff9167", "#f59e0b", "#ec4899"];

function submitBanner(): void {
  if (!bannerText.value.trim()) return;
  emit("add-banner", bannerText.value, bannerSubtext.value, bannerTicker.value);
  bannerText.value = "";
  bannerSubtext.value = "";
  bannerTicker.value = false;
}

function submitChat(): void {
  if (!chatDraft.value.trim()) return;
  emit("send-chat", chatDraft.value);
  chatDraft.value = "";
}

function setTheme(event: Event): void {
  emit("update-brand", { theme: (event.target as HTMLSelectElement).value as StudioBrandTheme });
}

function sourceName(sourceId: string): string {
  return props.sources.find((s) => s.id === sourceId)?.name ?? sourceId;
}
</script>

<template>
  <aside class="sy-sidebar" aria-label="Production tools">
    <nav class="sy-tabs" role="tablist">
      <button type="button" role="tab" :aria-selected="activeTab === 'banners'" :class="{ active: activeTab === 'banners' }" @click="activeTab = 'banners'">Banners</button>
      <button type="button" role="tab" :aria-selected="activeTab === 'brand'" :class="{ active: activeTab === 'brand' }" @click="activeTab = 'brand'">Brand</button>
      <button type="button" role="tab" :aria-selected="activeTab === 'chat'" :class="{ active: activeTab === 'chat' }" @click="activeTab = 'chat'">Chat</button>
      <button type="button" role="tab" :aria-selected="activeTab === 'audio'" :class="{ active: activeTab === 'audio' }" @click="activeTab = 'audio'">Audio</button>
    </nav>

    <div v-if="activeTab === 'banners'" class="sy-tab-body">
      <section class="sy-block">
        <h3>Lower third</h3>
        <input
          :value="lowerThirdSpeaker"
          placeholder="Speaker name"
          @input="emit('update-lower-third-speaker', ($event.target as HTMLInputElement).value)"
        />
        <input
          :value="lowerThirdComment"
          placeholder="Topic or comment"
          @input="emit('update-lower-third-comment', ($event.target as HTMLInputElement).value)"
        />
        <div class="sy-row">
          <button type="button" class="sy-btn-sm primary" @click="emit('show-lower-third')">Show</button>
          <button type="button" class="sy-btn-sm" @click="emit('clear-lower-third')">Hide</button>
        </div>
      </section>

      <section class="sy-block">
        <div class="sy-block-head">
          <h3>Saved banners</h3>
          <button v-if="activeBannerId" type="button" class="sy-btn-sm" @click="emit('clear-banner')">Hide active</button>
        </div>
        <form class="sy-stack" @submit.prevent="submitBanner">
          <input v-model="bannerText" placeholder="Banner headline" />
          <input v-model="bannerSubtext" placeholder="Optional subtext" />
          <label class="sy-check">
            <input v-model="bannerTicker" type="checkbox" />
            <span>Scroll as ticker bar</span>
          </label>
          <button type="submit" class="sy-btn-sm primary">Add banner</button>
        </form>

        <ul class="sy-banner-list">
          <li
            v-for="banner in banners"
            :key="banner.id"
            class="sy-banner-item"
            :class="{ active: activeBannerId === banner.id }"
          >
            <button type="button" class="sy-banner-toggle" @click="emit('toggle-banner', banner.id)">
              <strong>{{ banner.text }}</strong>
              <small v-if="banner.subtext">{{ banner.subtext }}</small>
              <small>{{ banner.ticker ? "Ticker" : "Banner" }} · {{ activeBannerId === banner.id ? "On screen" : "Click to show" }}</small>
            </button>
            <button type="button" class="sy-del-btn" aria-label="Delete banner" @click="emit('delete-banner', banner.id)">×</button>
          </li>
        </ul>
      </section>
    </div>

    <div v-else-if="activeTab === 'brand'" class="sy-tab-body">
      <section class="sy-block">
        <h3>Stage theme</h3>
        <select :value="brand.theme" @change="setTheme">
          <option value="rawkode">Rawkode Grid</option>
          <option value="dark">Studio Dark</option>
          <option value="minimal">Minimal</option>
        </select>
      </section>
      <section class="sy-block">
        <h3>Accent color</h3>
        <div class="sy-swatches">
          <button
            v-for="color in accents"
            :key="color"
            type="button"
            class="sy-swatch"
            :class="{ active: brand.accentColor === color }"
            :style="{ background: color }"
            :aria-label="`Set accent color ${color}`"
            @click="emit('update-brand', { accentColor: color })"
          />
        </div>
      </section>
      <section class="sy-block">
        <h3>Display options</h3>
        <label class="sy-check">
          <input
            type="checkbox"
            :checked="brand.showNameTags"
            @change="emit('update-brand', { showNameTags: ($event.target as HTMLInputElement).checked })"
          />
          <span>Show participant name tags</span>
        </label>
        <label class="sy-check">
          <input
            type="checkbox"
            :checked="brand.showLogo"
            @change="emit('update-brand', { showLogo: ($event.target as HTMLInputElement).checked })"
          />
          <span>Show corner RS logo</span>
        </label>
      </section>
    </div>

    <div v-else-if="activeTab === 'chat'" class="sy-tab-body sy-chat">
      <p class="sy-hint">Private backstage chat (hosts, guests, producers only).</p>
      <div class="sy-chat-log">
        <p v-if="chatMessages.length === 0" class="sy-hint">No messages yet.</p>
        <article v-for="msg in chatMessages" :key="msg.id" class="sy-chat-msg">
          <strong>{{ msg.senderName }}</strong>
          <span class="sy-chat-role">{{ msg.senderRole }}</span>
          <p>{{ msg.text }}</p>
        </article>
      </div>
      <form class="sy-row" @submit.prevent="submitChat">
        <input v-model="chatDraft" placeholder="Message backstage…" />
        <button type="submit" class="sy-btn-sm primary">Send</button>
      </form>
    </div>

    <div v-else class="sy-tab-body">
      <section class="sy-block">
        <h3>Programme audio mix</h3>
        <p v-if="Object.keys(audioControls).length === 0" class="sy-hint">No active audio sources.</p>
        <div v-for="(control, id) in audioControls" :key="id" class="sy-audio-row">
          <div class="sy-block-head">
            <strong>{{ sourceName(id) }}</strong>
            <button type="button" class="sy-btn-sm" @click="emit('audio-mute-change', id, !control.muted)">
              {{ control.muted ? "Unmute" : "Mute" }}
            </button>
          </div>
          <input
            type="range"
            min="0"
            max="2"
            step="0.05"
            :value="control.gain"
            @input="emit('audio-gain-change', id, Number(($event.target as HTMLInputElement).value))"
          />
        </div>
      </section>
    </div>
  </aside>
</template>

<style scoped>
.sy-sidebar {
  display: grid;
  grid-template-rows: auto minmax(0, 1fr);
  border-left: 1px solid rgba(255, 255, 255, 0.1);
  background: rgba(9, 12, 18, 0.96);
  min-height: 0;
  overflow: hidden;
}
.sy-tabs {
  display: grid;
  grid-template-columns: repeat(4, 1fr);
  border-bottom: 1px solid rgba(255, 255, 255, 0.1);
}
.sy-tabs button {
  padding: 10px 4px;
  border: 0;
  border-bottom: 2px solid transparent;
  background: transparent;
  color: #94a3b8;
  font-size: 11px;
  font-weight: 800;
}
.sy-tabs button.active {
  color: #83eee4;
  border-bottom-color: #39d5c5;
}
.sy-tab-body {
  padding: 12px;
  overflow-y: auto;
  display: grid;
  align-content: start;
  gap: 14px;
}
.sy-block, .sy-stack {
  display: grid;
  gap: 8px;
}
.sy-block h3 {
  margin: 0;
  font-size: 11px;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: #94a3b8;
}
.sy-block-head {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 8px;
}
.sy-row {
  display: flex;
  gap: 6px;
}
.sy-row input { flex: 1 1 auto; min-width: 0; }
.sy-tab-body input:not([type="checkbox"]):not([type="range"]),
.sy-tab-body select {
  width: 100%;
  min-height: 34px;
  padding: 0 9px;
  border-radius: 6px;
  border: 1px solid rgba(255, 255, 255, 0.14);
  background: #070a0f;
  color: #fff;
  font-size: 12px;
}
.sy-btn-sm {
  padding: 6px 10px;
  border-radius: 6px;
  border: 1px solid rgba(255, 255, 255, 0.14);
  background: rgba(255, 255, 255, 0.07);
  color: #e2e8f0;
  font-size: 11px;
  font-weight: 800;
  white-space: nowrap;
}
.sy-btn-sm.primary {
  background: #39d5c5;
  color: #041014;
  border-color: transparent;
}
.sy-check {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 12px;
  color: #dce8ec;
}
.sy-banner-list { list-style: none; margin: 0; padding: 0; display: grid; gap: 6px; }
.sy-banner-item {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  border-radius: 7px;
  border: 1px solid rgba(255, 255, 255, 0.1);
  background: rgba(255, 255, 255, 0.04);
  overflow: hidden;
}
.sy-banner-item.active {
  border-color: #39d5c5;
  background: rgba(57, 213, 197, 0.14);
}
.sy-banner-toggle {
  text-align: left;
  padding: 8px 10px;
  border: 0;
  background: transparent;
  color: #fff;
  display: grid;
  gap: 2px;
}
.sy-banner-toggle strong { font-size: 12px; }
.sy-banner-toggle small { font-size: 10px; color: #94a3b8; }
.sy-del-btn { border: 0; background: transparent; color: #94a3b8; padding: 0 10px; font-size: 16px; }
.sy-swatches { display: flex; gap: 8px; }
.sy-swatch { width: 28px; height: 28px; border-radius: 999px; border: 2px solid transparent; }
.sy-swatch.active { border-color: #fff; }
.sy-chat { grid-template-rows: auto minmax(0, 1fr) auto; height: 100%; }
.sy-chat-log { display: grid; align-content: start; gap: 8px; overflow-y: auto; }
.sy-chat-msg { padding: 8px; border-radius: 6px; background: rgba(255, 255, 255, 0.05); font-size: 12px; }
.sy-chat-msg strong { color: #fff; margin-right: 6px; }
.sy-chat-role { font-size: 10px; color: #83eee4; text-transform: uppercase; }
.sy-chat-msg p { margin: 4px 0 0; color: #dce8ec; }
.sy-hint { margin: 0; color: #94a3b8; font-size: 12px; }
.sy-audio-row { display: grid; gap: 6px; font-size: 12px; color: #fff; }
</style>
