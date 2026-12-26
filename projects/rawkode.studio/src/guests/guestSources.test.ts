import { describe, expect, it } from "vitest";
import { mapRealtimeKitParticipantSources } from "../realtimekit/participantSources";
import { findGuestForSource, getRemovedSourceIds } from "./guestSources";

function guest(userId: string, roomIds: string[]) {
  return { canRemove: true, githubHandle: userId, name: userId, roomIds, userId };
}

const { sources } = mapRealtimeKitParticipantSources([
  { customParticipantId: "studio:guest:v1:alice", id: "alice-tab-1", name: "Alice", userId: "rtk-alice" },
  { customParticipantId: "studio:guest:v1:alice", id: "alice-tab-2", name: "Alice", userId: "rtk-alice" },
  { customParticipantId: "studio:guest:v1:bob", id: "bob-tab", name: "Alice", userId: "rtk-bob" },
  { customParticipantId: "studio:host:v1:alice", id: "host-tab", name: "Alice", userId: "rtk-host" },
], "session");
const guests = [
  guest("alice", ["studio:guest:v1:alice"]),
  guest("bob", ["rtk-bob"]),
];

describe("guest sources", () => {
  it("finds every tab of a removed guest and nobody else's", () => {
    const removed = getRemovedSourceIds(sources, guests, new Set(["alice"]));
    const peers = sources
      .filter((source) => removed.has(source.id))
      .map((source) => source.settings?.realtimeKitParticipantId);
    expect(peers.sort()).toEqual(["alice-tab-1", "alice-tab-2"]);
  });

  it("matches by identity, not by name or for other roles", () => {
    const find = (peer: string) => findGuestForSource(
      sources.find((source) => source.settings?.realtimeKitParticipantId === peer)!,
      guests,
    )?.userId;
    expect(find("bob-tab")).toBe("bob");
    expect(find("host-tab")).toBeUndefined();
  });
});
