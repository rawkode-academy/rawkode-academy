import { DraftsNotConfigured } from "./drafts.ts";
import { GatewayError } from "./gateway.ts";

/** A JSON error the page can show: the API's own message, or a generic one. */
export const failure = (error: unknown) => {
	if (error instanceof DraftsNotConfigured) return Response.json({ error: error.message }, { status: 503 });
	if (error instanceof GatewayError) return Response.json({ error: error.message }, { status: 400 });
	console.error(JSON.stringify({ operation: "api", error: error instanceof Error ? error.name : "unknown" }));
	return Response.json({ error: "Something went wrong" }, { status: 500 });
};

export const forbidden = (message = "Forbidden") => Response.json({ error: message }, { status: 403 });
export const badRequest = (message: string) => Response.json({ error: message }, { status: 400 });
