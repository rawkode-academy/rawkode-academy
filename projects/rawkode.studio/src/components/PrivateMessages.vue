<script setup lang="ts">
import { onBeforeUnmount, ref, watch } from "vue";
import {
  getMessageRecipients,
  maximumMessageLength,
  sendPrivateMessage,
  watchPrivateMessages,
  type MessageRecipient,
  type MessagingMeeting,
  type PrivateMessage,
} from "../guests/privateMessages";

const props = defineProps<{
  /** Managers write, guests only read. */
  canSend: boolean;
  meeting: MessagingMeeting | null;
}>();

const messages = ref<PrivateMessage[]>([]);
const recipients = ref<MessageRecipient[]>([]);
const recipientId = ref("");
const draft = ref("");
const error = ref("");
const isSending = ref(false);
let stopWatching: (() => void) | undefined;

watch(() => props.meeting, (meeting) => {
  stopWatching?.();
  stopWatching = undefined;
  recipients.value = [];
  error.value = "";
  if (!meeting) return;

  const stopMessages = watchPrivateMessages(meeting, (message) => {
    messages.value = [...messages.value, message];
  });
  const joined = meeting.participants.joined;
  const syncRecipients = () => {
    recipients.value = getMessageRecipients(joined.values());
  };
  const events = ["participantJoined", "participantLeft", "participantsCleared"];
  for (const event of events) joined.on(event, syncRecipients);
  syncRecipients();
  stopWatching = () => {
    stopMessages();
    for (const event of events) joined.off(event, syncRecipients);
  };
}, { immediate: true });
onBeforeUnmount(() => stopWatching?.());

async function send(): Promise<void> {
  const text = draft.value.trim();
  if (!text || isSending.value) return;
  if (!props.meeting) {
    error.value = "Not sent. Join the room first.";
    return;
  }
  isSending.value = true;
  error.value = "";
  try {
    const sentTo = await sendPrivateMessage(props.meeting, recipientId.value, text);
    messages.value = [...messages.value, {
      id: crypto.randomUUID(),
      recipients: sentTo,
      sender: "You",
      text,
      time: Date.now(),
    }];
    draft.value = "";
  } catch (cause) {
    error.value = cause instanceof Error ? cause.message : "Not sent.";
  } finally {
    isSending.value = false;
  }
}

function formatTime(time: number): string {
  return new Date(time).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}
</script>

<template>
  <section
    v-if="canSend || messages.length"
    class="guest-control-panel private-messages"
    aria-label="Private messages"
  >
    <h3>{{ canSend ? "Message guests" : "From the producer" }}</h3>
    <form v-if="canSend" class="private-message-form" @submit.prevent="send">
      <select v-model="recipientId" aria-label="Send to">
        <option value="">All guests</option>
        <option v-for="recipient in recipients" :key="recipient.id" :value="recipient.id">
          {{ recipient.name }}
        </option>
        <option
          v-if="recipientId && !recipients.some((recipient) => recipient.id === recipientId)"
          :value="recipientId"
        >
          Guest left the room
        </option>
      </select>
      <textarea
        v-model="draft"
        aria-label="Private message"
        :maxlength="maximumMessageLength"
        placeholder="Only they see it"
        rows="2"
        @keydown.enter.exact.prevent="send"
      />
      <button class="ghost-button mini" type="submit" :disabled="isSending || !draft.trim()">
        Send
      </button>
      <p v-if="error" class="private-message-error" role="alert">{{ error }}</p>
    </form>
    <ol class="private-message-list" aria-live="polite">
      <li v-for="message in [...messages].reverse()" :key="message.id">
        <small>
          {{ message.sender }}<template v-if="message.recipients"> to {{ message.recipients }}</template>,
          {{ formatTime(message.time) }}
        </small>
        <span>{{ message.text }}</span>
      </li>
    </ol>
  </section>
</template>
