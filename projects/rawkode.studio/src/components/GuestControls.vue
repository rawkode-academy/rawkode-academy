<script setup lang="ts">
import type { GuestControl } from "../guests/useGuestControl";
import type { StudioInviteState, StudioInviteSummary } from "../server/guest-access";

const props = defineProps<{ control: GuestControl }>();
const { busy, error, loaded, state } = props.control;

const stateLabels: Record<StudioInviteState, string> = {
  cancelled: "Cancelled",
  expired: "Expired",
  open: "Open",
  "used-up": "Used up",
};

function getUsesLabel(invite: StudioInviteSummary): string {
  if (invite.usesLeft === null) return "No limit on uses";
  return `${invite.usesLeft} of ${invite.maxUses} ${invite.maxUses === 1 ? "use" : "uses"} left`;
}

function getUsedByLabel(invite: StudioInviteSummary): string {
  if (invite.usedBy.length === 0) return "Nobody has used it";
  return `Used by ${invite.usedBy
    .map((use) => use.name ?? use.githubHandle ?? use.userId)
    .join(", ")}`;
}

function formatTime(seconds: number): string {
  return new Date(seconds * 1000).toLocaleString();
}
</script>

<template>
  <div class="guest-controls" :aria-busy="busy">
    <section v-if="state.removals.length" class="guest-control-panel" aria-label="Removed guests">
      <h3>Removed</h3>
      <article v-for="removal in state.removals" :key="removal.userId" class="guest-control-row">
        <span>
          <strong>{{ removal.name }}</strong>
          <small>{{ formatTime(removal.removedAt) }}</small>
        </span>
        <button
          class="ghost-button mini"
          type="button"
          :aria-label="`Let ${removal.name} back in`"
          :disabled="busy"
          @click="control.readmit(removal.userId)"
        >
          Let back in
        </button>
      </article>
    </section>

    <section class="guest-control-panel" aria-label="Guest invites">
      <h3>Invites</h3>
      <p v-if="!loaded && !error">Loading invites…</p>
      <p v-else-if="loaded && !state.invites.length">No invites for this session yet.</p>
      <article v-for="invite in state.invites" :key="invite.id" class="guest-control-row">
        <span>
          <strong>{{ stateLabels[invite.state] }}</strong>
          <small>{{ getUsesLabel(invite) }}. {{ getUsedByLabel(invite) }}.</small>
          <small>Made by {{ invite.createdBy }}, expires {{ formatTime(invite.expiresAt) }}</small>
        </span>
        <button
          v-if="invite.state === 'open'"
          class="ghost-button mini"
          type="button"
          :aria-label="`Cancel invite made by ${invite.createdBy} that expires ${formatTime(invite.expiresAt)}`"
          :disabled="busy"
          @click="control.cancelInvite(invite.id)"
        >
          Cancel
        </button>
      </article>
    </section>
  </div>
</template>
