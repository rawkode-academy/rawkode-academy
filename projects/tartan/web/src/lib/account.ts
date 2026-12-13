/**
 * Who is using the page: `GET /-/api/me`, read once per page load and kept in one store
 * (design D15). Views read rights from here to hide what the caller may not do; the API
 * client reads them to explain a refused write.
 */

import { computed, reactive } from "vue";
import type { Me, Right, SignedInMe } from "./types.ts";

export interface AccountState {
	/** `unknown` until the first load starts. */
	status: "unknown" | "loading" | "ready" | "error";
	me: Me | null;
	error: unknown;
}

export const account = reactive<AccountState>({ status: "unknown", me: null, error: undefined });

/** The signed-in caller, or null for an anonymous one or before `/-/api/me` answered. */
export const signedIn = computed(() => {
	const me = account.me;
	return me && !me.anonymous ? me : null;
});

/** How the signed-in person reads: `@handle` of their linked ATProto account, else their name, else the account id. */
export const describeMe = (me: SignedInMe): string =>
	me.handle ? `@${me.handle}` : me.name?.trim() || me.did || me.account;

/** Public browsing is also available to sessions without forge-wide rights. */
export const rights = computed<readonly Right[]>(() =>
	signedIn.value?.rights.length ? signedIn.value.rights : account.me ? ["read"] : [],
);

export const hasRight = (right: Right): boolean => rights.value.includes(right);

/** A session limited to public browsing. */
export const isPrivate = computed(() => signedIn.value !== null && signedIn.value.rights.length === 0);

/** Can read but not write: the page hides write controls and says why. */
export const isReadOnly = computed(() => hasRight("read") && !hasRight("write"));

/** A participant: reads, opens issues and comments, and makes no other change. */
export const isParticipant = computed(() => hasRight("participate") && !hasRight("write"));

/** Whether the forge runs its development identity network. */
export const devIdentity = computed(() => account.me?.dev_identity ?? false);

/** Replaces what the store knows, as a load, a sign-out or a test does. */
export const setAccount = (me: Me | null, status: AccountState["status"] = "ready"): void => {
	account.me = me;
	account.status = status;
	account.error = undefined;
};
