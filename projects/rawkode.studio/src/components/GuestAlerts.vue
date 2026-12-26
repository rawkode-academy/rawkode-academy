<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import type { GuestControl } from "../guests/useGuestControl";

const props = defineProps<{ control: GuestControl }>();
const { busy, confirming, error, state } = props.control;

const cancelLinks = ref(false);
const confirmPanel = ref<HTMLElement | null>(null);
const confirmInvites = computed(() =>
  confirming.value ? props.control.getOpenInvites(confirming.value.userId) : []
);
const unconfirmedRemovals = computed(() =>
  state.value.removals.filter((removal) => !removal.providerRemoved)
);

watch(confirming, async (guest) => {
  cancelLinks.value = false;
  if (!guest) return;
  await nextTick();
  confirmPanel.value?.focus();
});

function confirmRemoval(): void {
  if (!confirming.value) return;
  void props.control.remove(confirming.value, cancelLinks.value && confirmInvites.value.length > 0);
}
</script>

<template>
  <div v-if="error || confirming || unconfirmedRemovals.length" class="guest-controls">
    <p v-if="error" class="room-error" role="alert">{{ error }}</p>

    <section
      v-if="confirming"
      ref="confirmPanel"
      class="guest-control-panel is-warning"
      role="alertdialog"
      aria-labelledby="remove-guest-heading"
      aria-describedby="remove-guest-description"
      tabindex="-1"
      @keydown.esc="confirming = null"
    >
      <h3 id="remove-guest-heading">Remove {{ confirming.name }}?</h3>
      <p id="remove-guest-description">
        They go off air and leave the room. They can't come back to this session until you let them.
      </p>
      <label v-if="confirmInvites.length" class="guest-control-option">
        <input v-model="cancelLinks" type="checkbox" />
        <span>
          Also cancel the {{ confirmInvites.length === 1 ? "invite" : "invites" }} they used,
          which can still admit others
        </span>
      </label>
      <div class="guest-control-actions">
        <button class="ghost-button mini" type="button" :disabled="busy" @click="confirmRemoval">
          Remove from session
        </button>
        <button class="ghost-button mini" type="button" @click="confirming = null">Keep</button>
      </div>
    </section>

    <section
      v-for="removal in unconfirmedRemovals"
      :key="removal.userId"
      class="guest-control-panel is-warning"
      role="alert"
    >
      <p>
        <strong>{{ removal.name }} may still be in the room.</strong>
        They are off air and can't rejoin, but RealtimeKit didn't confirm that they left.
      </p>
      <div class="guest-control-actions">
        <button
          class="ghost-button mini"
          type="button"
          :disabled="busy"
          @click="control.remove(removal, false)"
        >
          Try again
        </button>
      </div>
    </section>
  </div>
</template>
