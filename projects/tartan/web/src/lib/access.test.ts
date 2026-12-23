import { expect, test } from "vitest";
import { accessLine } from "./access.ts";
import type { AccountIdentity, SignedInMe } from "./types.ts";

const identity: Extract<AccountIdentity, { kind: "oidc" }> = {
	kind: "oidc",
	provider: "example",
	subject: "10\"29",
	email: "ada.l@example.com",
	linked_at: 0,
};
const me = (name: string | null) => ({ name, handle: null }) as unknown as SignedInMe;

test("the access line names the person by what the forge compares", () => {
	expect(accessLine(me("Ada"), identity)).toBe('ada: identity: "example:sub:10\\"29"');
	expect(accessLine(me("Zoë O'Neil"), identity)).toBe('"zoe-o-neil": identity: "example:sub:10\\"29"');
	expect(accessLine(me(null), identity)).toMatch(/^"ada-l": /);
	expect(accessLine(me("名前"), { ...identity, email: null })).toMatch(/^me: /);
});
