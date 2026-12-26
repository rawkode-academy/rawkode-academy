import { describe, expect, it, vi } from "vitest";
import {
  getMessageRecipients,
  sendPrivateMessage,
  watchPrivateMessages,
  type MessagingMeeting,
  type PrivateMessage,
} from "./privateMessages";

const peers = [
  { customParticipantId: "studio:guest:v1:alice", id: "alice-1", name: "Alice", userId: "a" },
  { customParticipantId: "studio:guest:v1:alice", id: "alice-2", name: "Alice", userId: "a" },
  { customParticipantId: "studio:guest:v1:bob", id: "bob-1", name: "Bob", userId: "b" },
  { customParticipantId: "studio:host:v1:carol", id: "carol-1", name: "Carol", userId: "c" },
];

function room(participants = peers, roomJoined = true) {
  const joined = new Map(participants.map((peer) => [peer.id, peer]));
  const listeners = new Set<(...args: any[]) => void>();
  const sendTextMessage = vi.fn(async () => {});
  const meeting: MessagingMeeting = {
    chat: {
      off: (_event, listener) => listeners.delete(listener),
      on: (_event, listener) => listeners.add(listener),
      sendTextMessage,
    },
    participants: { joined: { off: () => {}, on: () => {}, values: () => joined.values() } },
    self: { roomJoined, userId: "producer" },
  };
  const receive = (message: object, action = "add") => {
    for (const listener of listeners) listener({ action, message });
  };
  return { joined, meeting, receive, sendTextMessage };
}

describe("private messages", () => {
  it("lists each guest once and leaves out hosts and producers", () => {
    expect(getMessageRecipients(peers)).toEqual([
      { id: "studio:guest:v1:alice", name: "Alice", peerIds: ["alice-1", "alice-2"] },
      { id: "studio:guest:v1:bob", name: "Bob", peerIds: ["bob-1"] },
    ]);
  });

  it("reaches every tab of one guest and nobody else", async () => {
    const { meeting, sendTextMessage } = room();
    await expect(sendPrivateMessage(meeting, "studio:guest:v1:alice", "Two minutes"))
      .resolves.toBe("Alice");
    expect(sendTextMessage).toHaveBeenCalledExactlyOnceWith("Two minutes", ["alice-1", "alice-2"]);
  });

  it("names every guest when messaging all, never the public chat", async () => {
    const { meeting, sendTextMessage } = room();
    await sendPrivateMessage(meeting, "", "Two minutes");
    expect(sendTextMessage).toHaveBeenCalledExactlyOnceWith(
      "Two minutes",
      ["alice-1", "alice-2", "bob-1"],
    );
  });

  it("fails visibly for a guest who has just left", async () => {
    const { joined, meeting, sendTextMessage } = room();
    joined.delete("bob-1");
    await expect(sendPrivateMessage(meeting, "studio:guest:v1:bob", "Hello"))
      .rejects.toThrow("no longer in the room");
    expect(sendTextMessage).not.toHaveBeenCalled();
  });

  it("fails without guests or before joining", async () => {
    await expect(sendPrivateMessage(room([]).meeting, "", "Hello")).rejects.toThrow("no guests");
    await expect(sendPrivateMessage(room(peers, false).meeting, "", "Hello"))
      .rejects.toThrow("Join the room first");
  });

  it("shows received text with its sender, and stops when asked", () => {
    const { meeting, receive } = room();
    const received: PrivateMessage[] = [];
    const stop = watchPrivateMessages(meeting, (message) => received.push(message));
    const message = { displayName: "Carol", id: "1", message: "Hi", type: "text", userId: "c" };
    receive(message);
    receive({ ...message, id: "2", userId: "producer" });
    receive({ ...message, id: "3", type: "file" });
    receive({ ...message, id: "4" }, "edit");
    stop();
    receive({ ...message, id: "5" });
    expect(received).toMatchObject([{ id: "1", recipients: null, sender: "Carol", text: "Hi" }]);
  });
});
