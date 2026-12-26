<script setup lang="ts">
import { computed } from "vue";
import { useGuestControl } from "../guests/useGuestControl";
import GuestAlerts from "./GuestAlerts.vue";
import GuestControls from "./GuestControls.vue";

const props = defineProps<{
  backUrl: string;
  sessionId: string;
  sessionTitle: string;
}>();

const control = useGuestControl(props.sessionId);
const { busy, confirming, removedUserIds, state } = control;
const admittedGuests = computed(() =>
  state.value.guests.filter((guest) => !removedUserIds.value.has(guest.userId))
);
</script>

<template>
  <section class="role-panel session-guests">
    <p class="eyebrow">Guests and invites</p>
    <h1>{{ sessionTitle }}</h1>
    <GuestAlerts :control="control" />
    <section v-if="admittedGuests.length" class="guest-control-panel" aria-label="Guests">
      <h3>Guests</h3>
      <article v-for="guest in admittedGuests" :key="guest.userId" class="guest-control-row">
        <span>
          <strong>{{ guest.name }}</strong>
          <small v-if="guest.githubHandle">{{ guest.githubHandle }}</small>
        </span>
        <button
          v-if="guest.canRemove"
          class="ghost-button mini"
          type="button"
          :aria-label="`Remove ${guest.name} from this session`"
          :disabled="busy"
          @click="confirming = guest"
        >
          Remove
        </button>
      </article>
    </section>
    <GuestControls :control="control" />
    <a class="button" :href="backUrl">Back to Studio</a>
  </section>
</template>
