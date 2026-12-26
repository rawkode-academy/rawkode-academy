import { computed, onBeforeUnmount, onMounted, ref, shallowRef } from "vue";
import type { StudioGuestControlState, StudioGuestSummary } from "../server/guest-control";

const refreshIntervalMs = 15_000;

export type GuestControl = ReturnType<typeof useGuestControl>;

export function useGuestControl(sessionId: string) {
  const state = shallowRef<StudioGuestControlState>({ guests: [], invites: [], removals: [] });
  const loaded = ref(false);
  const busy = ref(false);
  const error = ref("");
  /** The guest whose removal is waiting for a confirmation. */
  const confirming = shallowRef<StudioGuestSummary | null>(null);
  /** Off air from the click, before Studio has answered. */
  const removing = shallowRef<ReadonlySet<string>>(new Set());
  const removedUserIds = computed<ReadonlySet<string>>(() => new Set([
    ...state.value.removals.map((removal) => removal.userId),
    ...removing.value,
  ]));
  let latestRequest = 0;
  let timer: ReturnType<typeof setInterval> | undefined;

  async function request<T>(init?: Record<string, unknown>): Promise<T> {
    const response = await fetch(
      init ? "/api/studio/guests" : `/api/studio/guests?sessionId=${encodeURIComponent(sessionId)}`,
      init
        ? {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({ ...init, sessionId }),
          }
        : undefined,
    );
    const body = (await response.json().catch(() => null)) as (T & { error?: string }) | null;
    if (!response.ok || !body) {
      throw new Error(body?.error ?? `Studio answered ${response.status}`);
    }
    return body;
  }

  async function refresh(): Promise<void> {
    latestRequest += 1;
    const currentRequest = latestRequest;
    try {
      const next = await request<StudioGuestControlState>();
      // A slower, older answer must not undo what a newer one showed.
      if (currentRequest !== latestRequest) return;
      state.value = next;
      loaded.value = true;
    } catch (cause) {
      if (currentRequest === latestRequest && !loaded.value) {
        error.value = getMessage(cause, "Guests and invites could not be loaded.");
      }
    }
  }

  async function run(action: () => Promise<void>, fallback: string): Promise<void> {
    if (busy.value) return;
    busy.value = true;
    error.value = "";
    try {
      await action();
    } catch (cause) {
      error.value = getMessage(cause, fallback);
    } finally {
      await refresh();
      busy.value = false;
    }
  }

  async function remove(
    guest: { name: string; userId: string },
    cancelInvites: boolean,
  ): Promise<void> {
    if (busy.value) return;
    removing.value = new Set([...removing.value, guest.userId]);
    confirming.value = null;
    await run(async () => {
      try {
        await request({ action: "remove", cancelInvites, userId: guest.userId });
      } catch (cause) {
        throw new Error(
          `${guest.name} was taken off air, but the removal failed: ${getMessage(cause, "Studio didn't answer.")}`,
        );
      }
    }, "");
    removing.value = new Set([...removing.value].filter((userId) => userId !== guest.userId));
  }

  const readmit = (userId: string) => run(
    async () => { await request({ action: "readmit", userId }); },
    "The guest could not be let back in.",
  );
  const cancelInvite = (inviteId: string) => run(
    async () => { await request({ action: "cancel-invite", inviteId }); },
    "The invite could not be cancelled.",
  );

  /** Invites the guest used that would still admit someone. */
  function getOpenInvites(userId: string) {
    return state.value.invites.filter((invite) =>
      invite.state === "open" && invite.usedBy.some((use) => use.userId === userId)
    );
  }

  onMounted(() => {
    void refresh();
    timer = setInterval(() => void refresh(), refreshIntervalMs);
  });
  onBeforeUnmount(() => clearInterval(timer));

  return {
    busy,
    cancelInvite,
    confirming,
    error,
    getOpenInvites,
    loaded,
    readmit,
    refresh,
    remove,
    removedUserIds,
    state,
  };
}

function getMessage(cause: unknown, fallback: string): string {
  return cause instanceof Error && cause.message ? cause.message : fallback;
}
