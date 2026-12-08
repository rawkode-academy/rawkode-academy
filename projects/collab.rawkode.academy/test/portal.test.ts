import assert from "node:assert/strict";
import { test } from "node:test";
import { principalFromClaims } from "../src/lib/auth.ts";
import { formatTimestamp } from "../src/lib/format.ts";
import { videoLinks } from "../src/lib/lessons.ts";
import { scopeFor, sees } from "../src/lib/scope.ts";
import type { Session } from "../src/lib/types.ts";

const claims = {
	sub: "u1",
	username: "octocat",
	name: "Mona",
	email: "never-read@example.com",
	"https://rawkode.academy/roles": ["collab_admin"],
	"https://rawkode.academy/orgs": [
		{ id: "collab-acme", role: "owner" },
		{ id: "bad", role: "emperor" },
		{ role: "owner" },
	],
};

test("principalFromClaims reads login, admin role and valid organisations; never email", () => {
	const principal = principalFromClaims(claims)!;
	assert.equal(principal.login, "octocat");
	assert.equal(principal.admin, true);
	assert.deepEqual(principal.orgs, [{ orgId: "collab-acme", role: "owner" }]);
	assert.equal("email" in principal, false);
	assert.equal(principalFromClaims({ sub: "u1" }), null);
	assert.equal(principalFromClaims({ ...claims, "https://rawkode.academy/roles": [] })!.admin, false);
});

const session = (admin: boolean, viewAs?: string): Session => ({
	principal: { userId: "u", login: "l", name: "n", admin, orgs: [{ orgId: "collab-acme", role: "member" }] },
	accessToken: "t",
	expiresAt: Date.now() + 1000,
	viewAs: viewAs ? { orgId: viewAs, kind: "partner" } : undefined,
});

test("a partner sees only their organisations and cannot triage", () => {
	const scope = scopeFor(session(false));
	assert.equal(sees(scope, "collab-acme"), true);
	assert.equal(sees(scope, "collab-other"), false);
	assert.equal(sees(scope, null), false);
	assert.equal(scope.canTriage, false);
});

test("staff see everything and act; view-as narrows to one organisation, read-only", () => {
	const staff = scopeFor(session(true));
	assert.equal(sees(staff, "collab-other"), true);
	assert.equal(staff.canTriage, true);
	const viewing = scopeFor(session(true, "collab-globex"));
	assert.equal(sees(viewing, "collab-globex"), true);
	assert.equal(sees(viewing, "collab-acme"), false);
	assert.equal(viewing.readOnly, true);
	assert.equal(viewing.canTriage, false);
});

test("formatTimestamp", () => {
	assert.equal(formatTimestamp(0), "0:00");
	assert.equal(formatTimestamp(91500), "1:31");
	assert.equal(formatTimestamp(3_725_000), "1:02:05");
});

test("a course-only video links to its lesson and any other video to its watch page", () => {
	const link = videoLinks([{ id: "edge", modules: [{ slug: "meet", video: { id: "v1" } }, { slug: "none", video: null }] }]);
	assert.equal(link({ id: "v1", slug: "know-kubectl" }), "https://rawkode.academy/courses/edge/meet");
	assert.equal(link({ id: "v2", slug: "relaunching" }), "https://rawkode.academy/watch/relaunching");
	assert.equal(videoLinks(undefined)({ id: "v1", slug: "s" }), "https://rawkode.academy/watch/s");
});

test("a review page shows the cut asked for, else the current one", async () => {
	const { cutLabel, selectCut } = await import("../src/lib/cuts.ts");
	const cuts = [
		{ version: 1, current: false, approved: false, openComments: 2 },
		{ version: 2, current: true, approved: true, openComments: 0 },
	];
	assert.equal(selectCut(cuts, "1")?.version, 1);
	assert.equal(selectCut(cuts, null)?.version, 2);
	assert.equal(selectCut(cuts, "9")?.version, 2);
	assert.equal(selectCut(cuts, "x")?.version, 2);
	assert.equal(selectCut([], null), undefined);
	assert.equal(cutLabel(cuts[0]), "Cut 1 · 2 open");
	assert.equal(cutLabel(cuts[1]), "Cut 2 · current · approved · 0 open");
});

test("the player renews a signed URL a minute before it lapses, never in a tight loop", async () => {
	const { refreshDelay } = await import("../src/lib/client.ts");
	const now = Date.parse("2026-11-30T12:00:00Z");
	assert.equal(refreshDelay("2026-11-30T12:05:00Z", now), 240_000);
	assert.equal(refreshDelay("2026-11-30T12:00:30Z", now), 5_000);
});

import { changesIn } from "../src/lib/cuts.ts";
import { durationDelta } from "../src/lib/format.ts";
import type { Cut } from "../src/lib/queries.ts";

const cutOf = (version: number, over: Partial<Cut> = {}): Cut => ({
	version,
	current: false,
	storageKey: `reviews/r/v${version}.mp4`,
	videoUrl: null,
	sizeBytes: null,
	durationMs: 600_000,
	notes: null,
	deliveredAt: "2026-12-01T00:00:00Z",
	deliveredBy: "rawkode",
	approved: false,
	openComments: 0,
	approvals: [],
	comments: [],
	...over,
});
const commentOn = (id: string, timestampMs: number | null, resolvedInVersion: number | null, open = resolvedInVersion === null) => ({
	open,
	carried: false,
	comment: { id, draftVersion: 1, authorLogin: "p", authorSide: "partner" as const, timestampMs, body: id, triage: "new" as const, resolvedInVersion, resolvedBy: null, createdAt: "2026-12-01T00:00:00Z", mayWithdraw: false },
});

test("changesIn lists what a cut fixed, in video order, with the length change", () => {
	const cuts = [
		cutOf(1),
		cutOf(2, {
			durationMs: 588_000,
			comments: [commentOn("late", 300_000, 2), commentOn("general", null, 2), commentOn("early", 5_000, 2), commentOn("old", 1_000, 1), commentOn("open", 9_000, null)],
		}),
	];
	const changes = changesIn(cuts, 2)!;
	assert.deepEqual(changes.fixed.map((c) => c.comment.id), ["early", "late", "general"]);
	assert.equal(changes.stillOpen, 1);
	assert.equal(changes.before.version, 1);
	assert.equal(changes.durationDeltaMs, -12_000);
	assert.equal(changes.comparable, true);
});

test("changesIn has nothing for a first cut and isn't comparable for legacy cuts", () => {
	assert.equal(changesIn([cutOf(1)], 1), undefined);
	assert.equal(changesIn([cutOf(1, { storageKey: null, videoUrl: "https://x/y.m3u8" }), cutOf(2)], 2)!.comparable, false);
	assert.equal(changesIn([cutOf(1, { durationMs: null }), cutOf(3)], 3)!.durationDeltaMs, null);
});

test("durationDelta", () => {
	assert.equal(durationDelta(-12_000), "0:12 shorter");
	assert.equal(durationDelta(65_000), "1:05 longer");
	assert.equal(durationDelta(400), "same length");
});
