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
