import type { StudioGuestSummary } from "../server/guest-control";
import type { StudioSource } from "../types";

/** The guest behind a room source, matched by the identities Studio issued. */
export function findGuestForSource(
  source: StudioSource,
  guests: readonly StudioGuestSummary[],
): StudioGuestSummary | undefined {
  const ids = source.settings?.realtimeKitPersonIds;
  if (source.settings?.realtimeKitRole !== "guest" || !Array.isArray(ids)) return undefined;
  return guests.find((guest) => guest.roomIds.some((id) => ids.includes(id)));
}

/** Every camera and screen of the people who must stay off air. */
export function getRemovedSourceIds(
  sources: readonly StudioSource[],
  guests: readonly StudioGuestSummary[],
  removedUserIds: ReadonlySet<string>,
): Set<string> {
  return new Set(
    sources
      .filter((source) => {
        const guest = findGuestForSource(source, guests);
        return guest !== undefined && removedUserIds.has(guest.userId);
      })
      .map((source) => source.id),
  );
}
