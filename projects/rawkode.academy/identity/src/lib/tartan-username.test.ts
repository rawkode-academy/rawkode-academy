import { Database } from "bun:sqlite";
import { afterEach, expect, test } from "bun:test";
import { readdirSync } from "node:fs";
import { createAuth, type AuthEnv } from "./auth";

const migrations = new URL("../../migrations/", import.meta.url);

/** The parts of a D1 binding that Drizzle uses, over SQLite in memory. */
const d1 = (db: Database) => {
	const statement = (sql: string, params: unknown[] = []) => {
		const rows = () => db.query(sql).all(...(params as string[]));
		return {
			bind: (...bound: unknown[]) => statement(sql, bound),
			all: async () => ({ results: rows() }),
			run: async () => ({ results: rows() }),
			raw: async () => db.query(sql).values(...(params as string[])),
		};
	};
	return {
		prepare: (sql: string) => statement(sql),
		batch: (statements: { all: () => unknown }[]) =>
			Promise.all(statements.map((each) => each.all())),
	};
};

const setUp = async () => {
	const db = new Database(":memory:");
	for (const name of readdirSync(migrations).filter((file) => file.endsWith(".sql")).sort()) {
		db.exec(await Bun.file(new URL(name, migrations)).text());
	}
	db.exec(`INSERT INTO user (id, name, email, email_verified, username, created_at, updated_at)
		VALUES ('u1', 'Ada', 'ada@example.invalid', 1, 'old-name', 0, 0);
		INSERT INTO account (id, account_id, provider_id, user_id, access_token, created_at, updated_at)
		VALUES ('a1', '1', 'github', 'u1', 'token', 0, 0);`);
	const binding = { get: async () => crypto.randomUUID() };
	const auth = await createAuth({
		DB: d1(db),
		AUTH_SECRET: binding,
		GITHUB_OAUTH_CLIENT_ID: binding,
		GITHUB_OAUTH_CLIENT_SECRET: binding,
	} as unknown as AuthEnv);
	const provider = auth.options.plugins.find((plugin) => plugin.id === "oidc-provider") as any;
	return (): Promise<Record<string, unknown>> =>
		provider.options.getAdditionalUserInfoClaim(
			{ id: "u1", updatedAt: new Date(0) },
			["openid", "profile"],
			{ clientId: "tartan" },
		);
};

const realFetch = globalThis.fetch;
afterEach(() => {
	globalThis.fetch = realFetch;
});
const gitHub = (answer: () => Response) => {
	globalThis.fetch = (async () => answer()) as unknown as typeof fetch;
};

test("Tartan gets the login GitHub has now, not the stored one", async () => {
	const claims = await setUp();
	gitHub(() => Response.json({ login: "new-name" }));
	expect(await claims()).toMatchObject({ username: "new-name", preferred_username: "new-name" });
});

test("Tartan gets no username when GitHub can't confirm it", async () => {
	const claims = await setUp();
	gitHub(() => new Response("", { status: 503 }));
	const answer = await claims();
	expect(answer).not.toHaveProperty("username");
	expect(answer).not.toHaveProperty("preferred_username");
});
