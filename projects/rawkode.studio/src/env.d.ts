/// <reference types="astro/client" />

import type { SendSubjectInput } from "notifications/src/contracts.js";
import type { StudioRoomDO } from "./server/studio-room-do";

declare global {
	interface Env extends StudioEnv {}

	namespace App {
		interface Locals {
			user?: StudioUser;
		}
	}
}

export interface StudioUser {
	id: string;
	email: string;
	name: string;
	image: string | null;
	username: string | null;
}

export interface StudioEnv {
	SESSION?: KVNamespace;
	STUDIO_DB?: D1Database;
	STUDIO_ROOMS?: DurableObjectNamespace<StudioRoomDO>;
	RECORDINGS?: R2Bucket;
	RECORDINGS_BUCKET_NAME?: string;
	CLOUDFLARE_ACCOUNT_ID?: string;
	CLOUDFLARE_STREAM_API_TOKEN?: string | SecretsStoreSecret;
	CLOUDFLARE_STREAM_CUSTOMER_SUBDOMAIN?: string;
	REALTIMEKIT_API_TOKEN?: string | SecretsStoreSecret;
	REALTIMEKIT_APP_ID?: string | SecretsStoreSecret;
	REALTIMEKIT_GUEST_PRESET?: string;
	REALTIMEKIT_HOST_PRESET?: string;
	REALTIMEKIT_PRODUCER_PRESET?: string;
	REALTIMEKIT_PROGRAM_PRESET?: string;
	RAWKODE_GRAPHQL_URL?: string;
	STREAM_NOTIFICATIONS?: Queue<SendSubjectInput>;
	STUDIO_OPERATOR_GITHUB_HANDLES?: string;
	STUDIO_SECRETS_ENCRYPTION_KEY?: string | SecretsStoreSecret;
}

declare module "cloudflare:workers" {
	export const env: StudioEnv;
}
