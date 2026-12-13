/**
 * Who the people on a page are (design D14, `oidc-accounts` D6). Every person shown asks for
 * its account id or DID; the asks of one tick are batched into one `GET /-/api/people` (at most
 * 100 each), and answers are cached for the page's life. The forge answers from its cache and
 * never waits on the network, so a person it does not know yet shows as a shortened id.
 */

import { reactive } from "vue";
import { account, isPrivate } from "./account.ts";
import { isAccountId, shortAccount } from "./account-id.ts";
import { PEOPLE_BATCH } from "./api.ts";
import { client } from "./client.ts";
import { isDid, shortDid } from "./did.ts";
import type { PersonInfo } from "./types.ts";

/** What is known per account or DID: an answer (null when the forge knows nothing), or nothing yet. */
export const people = reactive(new Map<string, PersonInfo | null>());

const queued = new Set<string>();
const asked = new Set<string>();
let scheduled = false;

/** Whether `id` names a person: an account id or a DID. */
export const isPerson = (id: string): boolean => isAccountId(id) || isDid(id);

const flush = async (): Promise<void> => {
	scheduled = false;
	const ids = [...queued];
	queued.clear();
	for (let i = 0; i < ids.length; i += PEOPLE_BATCH) {
		const batch = ids.slice(i, i + PEOPLE_BATCH);
		try {
			const answer = await client.people(batch);
			for (const id of batch) people.set(id, answer[id] ?? null);
		} catch {
			// Shown as shortened ids; a later page may ask again.
			for (const id of batch) asked.delete(id);
		}
	}
};

/** Asks about the people `ids` names (each once per page load). */
export const requestPeople = (ids: Iterable<string>): void => {
	if (account.me?.anonymous || isPrivate.value) return;
	for (const id of ids) {
		if (!isPerson(id) || asked.has(id)) continue;
		asked.add(id);
		queued.add(id);
	}
	if (queued.size > 0 && !scheduled) {
		scheduled = true;
		queueMicrotask(() => void flush());
	}
};

/** The verified handle of an account's linked DID, or of a DID; null while unknown or invalid. */
export const handleOf = (id: string): string | null => {
	const handle = people.get(id)?.handle ?? null;
	return handle && handle !== "handle.invalid" ? handle : null;
};

/** The DID an account linked, or a DID itself; null while unknown. */
export const didOf = (id: string): string | null => (isDid(id) ? id : (people.get(id)?.did ?? null));

/** How a person reads in text: `@handle`, else their name, else the shortened id. */
export const personLabel = (id: string): string => {
	const handle = handleOf(id);
	if (handle) return `@${handle}`;
	const name = people.get(id)?.name?.trim();
	if (name) return name;
	return isAccountId(id) ? shortAccount(id) : shortDid(id);
};

/** The name an avatar shows initials of: their name, else their handle's first label. */
export const avatarName = (id: string): string => {
	const name = people.get(id)?.name?.trim();
	if (name) return name;
	const handle = handleOf(id);
	return handle ? handle.split(".")[0]! : "?";
};

/** Forgets every answer, as a test or a sign-out does. */
export const resetPeople = (): void => {
	people.clear();
	queued.clear();
	asked.clear();
	scheduled = false;
};
