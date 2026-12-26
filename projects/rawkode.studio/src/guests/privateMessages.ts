import {
  getRealtimeKitParticipantRole,
  type RealtimeKitParticipant,
} from "../realtimekit/participantSources";

export interface MessageRecipient {
  id: string;
  name: string;
  /** One for each tab the guest joined from. */
  peerIds: string[];
}

export interface PrivateMessage {
  id: string;
  /** Set on messages this person sent. */
  recipients: string | null;
  sender: string;
  text: string;
  time: number;
}

interface TextMessage {
  displayName: string;
  id: string;
  message?: unknown;
  time?: Date;
  type: string;
  userId: string;
}

type Listener = (...args: any[]) => void;

interface Events {
  off(event: string, listener: Listener): unknown;
  on(event: string, listener: Listener): unknown;
}

/** The parts of a RealtimeKit meeting that private messages use. */
export interface MessagingMeeting {
  chat: Events & {
    sendTextMessage(message: string, peerIds?: string[]): Promise<void>;
  };
  participants: {
    joined: Events & { values(): Iterable<RealtimeKitParticipant> };
  };
  self: { roomJoined?: boolean; userId: string };
}

export const maximumMessageLength = 500;

/** The guests in the room, one entry per person. */
export function getMessageRecipients(
  participants: Iterable<RealtimeKitParticipant>,
): MessageRecipient[] {
  const recipients = new Map<string, MessageRecipient>();
  for (const participant of participants) {
    if (!participant.id || getRealtimeKitParticipantRole(participant) !== "guest") continue;
    const id = participant.customParticipantId || participant.userId || participant.id;
    const recipient = recipients.get(id);
    if (recipient) recipient.peerIds.push(participant.id);
    else {
      recipients.set(id, {
        id,
        name: participant.name?.trim() || "Guest",
        peerIds: [participant.id],
      });
    }
  }
  return [...recipients.values()].sort((left, right) => left.name.localeCompare(right.name));
}

/**
 * Sends to one guest, or to every guest when `recipientId` is empty. Looks the
 * guest up again at this moment, because RealtimeKit accepts a message for
 * someone who has just left without saying that nobody got it.
 */
export async function sendPrivateMessage(
  meeting: MessagingMeeting,
  recipientId: string,
  text: string,
): Promise<string> {
  if (meeting.self.roomJoined !== true) {
    throw new Error("Not sent. Join the room first.");
  }
  const guests = getMessageRecipients(meeting.participants.joined.values());
  const targets = recipientId ? guests.filter((guest) => guest.id === recipientId) : guests;
  if (targets.length === 0) {
    throw new Error(
      recipientId
        ? "Not sent. This guest is no longer in the room."
        : "Not sent. There are no guests in the room.",
    );
  }
  // The SDK adds the sender to the list it is given.
  await meeting.chat.sendTextMessage(text, targets.flatMap((guest) => guest.peerIds));
  return recipientId ? targets[0].name : "all guests";
}

/** Calls back for each private text message someone else sent to this person. */
export function watchPrivateMessages(
  meeting: MessagingMeeting,
  onMessage: (message: PrivateMessage) => void,
): () => void {
  const handleUpdate = (update: { action: string; message?: TextMessage }) => {
    const message = update.message;
    if (
      update.action !== "add" ||
      message?.type !== "text" ||
      typeof message.message !== "string" ||
      message.userId === meeting.self.userId
    ) return;
    onMessage({
      id: message.id,
      recipients: null,
      sender: message.displayName,
      text: message.message,
      time: message.time?.getTime() ?? Date.now(),
    });
  };
  meeting.chat.on("chatUpdate", handleUpdate);
  return () => { meeting.chat.off("chatUpdate", handleUpdate); };
}
