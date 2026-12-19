import { beforeEach, describe, expect, it, vi } from "vitest";
import type { StudioEnv, StudioUser } from "../env";

const studioMocks = vi.hoisted(() => ({
	getStudioSession: vi.fn(),
	getStudioUserId: vi.fn(() => "operator"),
	userCanManageStudioSession: vi.fn(() => Promise.resolve(true)),
	userIsConfiguredStudioOperator: vi.fn(() => true),
}));

vi.mock("./studio", () => studioMocks);

import {
	createStudioDestination,
	listStudioDestinations,
	StudioDestinationError,
} from "./destinations";

const user: StudioUser = {
	id: "operator",
	email: "op@rawkode.academy",
	name: "Operator",
	image: null,
	username: "operator",
};

function memoryDestinationsDb() {
	const rows: Array<Record<string, unknown>> = [];
	const db = {
		prepare(sql: string) {
			return {
				bind(...values: unknown[]) {
					return {
						async run() {
							if (sql.includes("INSERT INTO studio_destinations")) {
								rows.push({
									id: values[0],
									name: values[1],
									platform: values[2],
									rtmp_url: values[3],
									stream_key_encrypted: values[4],
									stream_key_iv: values[5],
									default_enabled: values[6],
									created_by_id: values[7],
									created_at: values[8],
									updated_at: values[9],
								});
								return { meta: { changes: 1 } };
							}
							return { meta: { changes: 0 } };
						},
						async all() {
							return { results: rows };
						},
						async first() {
							return rows[0] ?? null;
						},
					};
				},
				async all() {
					return { results: rows };
				},
			};
		},
	} as unknown as D1Database;
	return { db, rows };
}

beforeEach(() => {
	studioMocks.userIsConfiguredStudioOperator.mockReturnValue(true);
});

describe("Saved broadcast destinations", () => {
	it("encrypts stream keys on save and never exposes them in list responses", async () => {
		const store = memoryDestinationsDb();
		const env = {
			STUDIO_DB: store.db,
			STUDIO_SECRETS_ENCRYPTION_KEY: "test-encryption-key-material",
		} as StudioEnv;

		const created = await createStudioDestination(env, user, {
			name: "Rawkode YouTube",
			platform: "youtube",
			rtmpUrl: "rtmps://a.rtmp.youtube.com/live2",
			streamKey: "yt-super-secret-key",
			defaultEnabled: true,
		});

		expect(created.name).toBe("Rawkode YouTube");
		expect(created.platform).toBe("youtube");
		expect(created.defaultEnabled).toBe(true);
		expect(JSON.stringify(created)).not.toContain("yt-super-secret-key");
		expect(String(store.rows[0].stream_key_encrypted)).not.toContain("yt-super-secret-key");

		const listed = await listStudioDestinations(env, user);
		expect(listed).toHaveLength(1);
		expect(JSON.stringify(listed)).not.toContain("yt-super-secret-key");
	});

	it("rejects private/invalid RTMP URLs and unauthorized callers", async () => {
		const store = memoryDestinationsDb();
		const env = {
			STUDIO_DB: store.db,
			STUDIO_SECRETS_ENCRYPTION_KEY: "test-encryption-key-material",
		} as StudioEnv;

		await expect(createStudioDestination(env, user, {
			name: "Local",
			platform: "custom",
			rtmpUrl: "rtmp://127.0.0.1/live",
			streamKey: "k",
		})).rejects.toBeInstanceOf(StudioDestinationError);

		studioMocks.userIsConfiguredStudioOperator.mockReturnValue(false);
		await expect(listStudioDestinations(env, user)).rejects.toMatchObject({
			code: "unauthorized",
			status: 403,
		});
	});
});
