/** The line that names a person in the `access.users` of a repository's `tartan.cue`. */

import type { AccountIdentity, SignedInMe } from "./types.ts";

/** A name that `access.users` takes, from what is known of the person. */
const nameFor = (me: SignedInMe, identity: Extract<AccountIdentity, { kind: "oidc" }>): string => {
	const known = me.name?.trim() || me.handle?.split(".")[0] || identity.email?.split("@")[0] || "";
	const name = known
		.normalize("NFKD")
		.replace(/[\u0300-\u036f]/g, "")
		.toLowerCase()
		.replace(/[^a-z0-9]+/g, "-")
		.slice(0, 63)
		.replace(/^-+|-+$/g, "");
	return name || "me";
};

/** `alice: identity: "provider:sub:…"`, which an owner pastes below `access: users:`. */
export const accessLine = (me: SignedInMe, identity: Extract<AccountIdentity, { kind: "oidc" }>): string =>
	`${JSON.stringify(nameFor(me, identity))}: identity: ${JSON.stringify(`${identity.provider}:sub:${identity.subject}`)}`
		// Only a name that is no plain CUE identifier needs its quotes.
		.replace(/^"([a-z][a-z0-9]*)"/, "$1");
