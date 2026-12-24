import { expect, test } from "vitest";
import { explain, repoOf, reviewTarget, type Notification } from "./notifications.ts";

const notification = (reason: string, type: string, data: Record<string, unknown>, repo_path: string | null = "acme/api"): Notification => ({
	n: 1,
	type,
	reason,
	at_ms: 0,
	source: "repo:r",
	seq: 4,
	repo_path,
	read: false,
	data,
});

test("review assignments link only to local review pages in the correct scope", () => {
	const type = "x.reviews.tartan.rawkode.academy.review.created";
	const id = "01jdzx3v6q8k9m2n4p5r7s8t9w";
	const target = (path: string, project: string | null, event = type, key = id) =>
		reviewTarget(notification("named", event, { extension: "reviews.tartan.rawkode.academy", project, id: key }, path));
	expect(target("academy", null)).toBe(`/academy/-/x/reviews.tartan.rawkode.academy/${id}`);
	expect(target("acme/mono", "website")).toBe(`/acme/mono/-/p/website/x/reviews.tartan.rawkode.academy/${id}`);
	for (const path of ["/external", "acme/..", "acme?", "acme/%2e", "acme/-/settings"]) {
		expect(target(path, null)).toBeUndefined();
	}
	expect(target("a", "../escape")).toBeUndefined();
	expect(target("a", null, "x.other.review.created")).toBeUndefined();
	expect(target("a", null, type, "../escape")).toBeUndefined();
	// A review of a pull request, asked of everybody who may approve it.
	const wanted = notification("holder", type.replace("created", "wanted"), { extension: "reviews.tartan.rawkode.academy", project: null, id: "118" });
	expect(reviewTarget(wanted)).toBe("/acme/api/-/x/pulls.tartan.rawkode.academy/118");
	expect(target("a", "site", type, "118")).toBeUndefined();
});

test("each reason reads as a sentence to the recipient", () => {
	const failed = explain(
		notification("signature_failed", "ref.signatures.checked", {
			ref_name: "refs/heads/main",
			new: "a".repeat(40),
			compliant: false,
			problem: "1 commit is not signed",
		}),
	);
	expect(failed).toMatchObject({ tone: "danger", ref: "main", sha: "a".repeat(40), detail: "1 commit is not signed" });
	expect(failed.text).toBe("Your push failed the signature check on");

	const refused = explain(notification("config_refused", "config.refused", { sha: "b".repeat(40), problems: ["no such extension"] }));
	expect(refused).toMatchObject({ tone: "warning", sha: "b".repeat(40), detail: "no such extension" });

	const applied = explain(notification("config_applied", "config.applied", { sha: "c".repeat(40), changes: [{}] }));
	expect(applied.text).toBe("Configuration applied: 1 extension changed, from your push");

	const named = explain(notification("named", "extension.issues.assigned", { actor: "acct_x", title: "Assigned you issue #2" }));
	expect(named).toMatchObject({ text: "Assigned you issue #2", actor: "acct_x", icon: "inbox" });
});

test("only two-segment repository paths link into the web's repository pages", () => {
	expect(repoOf(notification("named", "x", {}))).toEqual({ org: "acme", repo: "api" });
	expect(repoOf(notification("named", "x", {}, "acme/platform/api"))).toEqual({ org: "acme/platform", repo: "api" });
	expect(repoOf(notification("named", "x", {}, "tools"))).toEqual({ org: "", repo: "tools" });
	expect(repoOf(notification("named", "x", {}, null))).toBeUndefined();
});
