import { afterEach, describe, expect, test, vi } from "vitest";
import { account, setAccount } from "./account.ts";
import { client, loadAccount, onUnauthorized, registry, signOut } from "./client.ts";
import { settings } from "./settings.ts";
import { sampleOwner } from "./sandbox.ts";

describe("client lifecycle", () => {
	afterEach(() => {
		vi.restoreAllMocks();
		onUnauthorized(() => {});
		settings.sandbox = false;
		registry.clear();
		account.status = "unknown";
		account.me = null;
		account.error = undefined;
	});

	test("deduplicates concurrent onUnauthorized calls from a burst of 401 responses", async () => {
		const handler = vi.fn();
		onUnauthorized(handler);
		vi.spyOn(globalThis, "fetch").mockImplementation(async () =>
			new Response(JSON.stringify({ error: "unauthorized" }), {
				status: 401,
				headers: { "content-type": "application/json" },
			})
		);

		await Promise.allSettled([
			client.listOrgs(),
			client.sessions(),
			client.tokens(),
		]);

		expect(handler).toHaveBeenCalledTimes(1);
		expect(account.me).toEqual({ anonymous: true, dev_identity: false });
	});

	test("aborts superseded loadAccount(true) requests so stale responses never win", async () => {
		const signals: (AbortSignal | undefined)[] = [];
		let resolveFirst!: (res: Response) => void;
		const owner = sampleOwner();

		vi.spyOn(globalThis, "fetch")
			.mockImplementationOnce((_input, init) => {
				signals.push(init?.signal ?? undefined);
				return new Promise<Response>((resolve, reject) => {
					resolveFirst = resolve;
					init?.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), {
						once: true,
					});
				});
			})
			.mockImplementationOnce(async (_input, init) => {
				signals.push(init?.signal ?? undefined);
				return Response.json(owner);
			});

		const first = loadAccount(true);
		const second = loadAccount(true);

		expect(signals[0]?.aborted).toBe(true);
		await second;
		// Even if first somehow resolved late, it must not overwrite the newer ready account.
		resolveFirst(Response.json({ anonymous: true, dev_identity: false }));
		await first;

		expect(account.status).toBe("ready");
		expect(account.me).toEqual(owner);
	});

	test("signOut clears cached Contributions in registry", async () => {
		setAccount(sampleOwner());
		vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
			if (String(input) === "/-/auth/logout") return new Response(null, { status: 204 });
			return Response.json({
				catalogue: "tartan-slots@1",
				rights: ["read", "write", "admin"],
				contributions: [],
				actions: [],
				commands: [],
			});
		});

		await registry.ensure("acme", "api");
		expect(registry.get("acme", "api")).toBeDefined();

		await signOut();

		expect(registry.get("acme", "api")).toBeUndefined();
		expect(account.me).toEqual({ anonymous: true, dev_identity: true });
	});
});
