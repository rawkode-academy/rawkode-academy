import {
	withTelemetry,
	type TelemetryEnv,
} from "@rawkodeacademy/worker-telemetry";

interface AnalyticsService {
	trackMetric(
		name: string,
		value: number,
		attributes: Record<string, string>,
	): Promise<{ success: boolean; error?: string }>;
}

interface Env extends TelemetryEnv {
	ANALYTICS: AnalyticsService;
	ENVIRONMENT?: string;
	// Optional. Unauthenticated GitHub requests share a 60-per-hour limit per
	// egress IP, and Workers share egress IPs, so they intermittently get 403.
	GITHUB_TOKEN?: string;
}

const REPOSITORIES = [
	"alteran-social/alteran",
	"cuenv/cuenv",
	"rawkode-academy/rawkode-academy",
];

export default withTelemetry<Env, ExportedHandler<Env>>({
	async scheduled(
		controller: ScheduledController,
		env: Env,
		ctx: ExecutionContext,
	): Promise<void> {
		if (env.ENVIRONMENT === "staging") {
			console.error(
				"staging probe jane.doe@example.com 203.0.113.77 password=hunter2hunter2",
			);
			throw new Error(
				"staging probe jane.doe@example.com https://probe.invalid/p?cookie=s3cr3t-session-cookie&token=s3cr3tval",
			);
		}
		for (const repo of REPOSITORIES) {
			const stars = await fetchStarCount(repo, env.GITHUB_TOKEN);
			if (stars !== null) {
				ctx.waitUntil(
					env.ANALYTICS.trackMetric("github.stars", stars, { repository: repo }),
				);
			} else {
				console.error(`Failed to fetch stars for ${repo}`);
			}
		}
	},
});

async function fetchStarCount(
	repo: string,
	token: string | undefined,
): Promise<number | null> {
	const headers: Record<string, string> = {
		"User-Agent": "star-catcher",
		Accept: "application/vnd.github+json",
	};
	if (token) headers.Authorization = `Bearer ${token}`;

	const response = await fetch(`https://api.github.com/repos/${repo}`, {
		headers,
	});
	if (!response.ok) {
		const remaining = response.headers.get("x-ratelimit-remaining");
		console.error(
			`GitHub API error for ${repo}: ${response.status} (authenticated: ${Boolean(token)}, rate limit remaining: ${remaining ?? "unknown"})`,
		);
		return null;
	}
	const data = (await response.json()) as { stargazers_count: number };
	return data.stargazers_count;
}
