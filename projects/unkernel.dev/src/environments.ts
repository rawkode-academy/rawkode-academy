export interface Step {
	label: string;
	command: string;
	note?: string;
}

export interface Environment {
	title: string;
	/** Which VM image boots. Only one ships in the POC. */
	image: "buildroot";
	steps: Step[];
}

const basics: Step[] = [
	{ label: "Which kernel is this?", command: "uname -a" },
	{
		label: "Look around the filesystem",
		command: "ls /",
		note: "A minimal Buildroot userland: busybox plus a kernel.",
	},
	{ label: "What is running?", command: "ps" },
	{ label: "What CPU does the guest see?", command: "head -n 8 /proc/cpuinfo" },
	{ label: "How much memory?", command: "free" },
	{
		label: "Write and read a file",
		command: 'echo "hello from the video" > /tmp/hello && cat /tmp/hello',
	},
];

/**
 * Per-video environments, keyed by the video slug on rawkode.academy
 * (https://rawkode.academy/watch/<slug>). A POC registry: the real thing would
 * come from the videos service so authors can attach an environment and steps
 * to a video without a deploy.
 */
export const environments: Record<string, Environment> = {
	"linux-basics": {
		title: "Linux basics",
		image: "buildroot",
		steps: basics,
	},
	"linux-processes": {
		title: "Processes and /proc",
		image: "buildroot",
		steps: [
			{ label: "List processes", command: "ps" },
			{ label: "PID 1 is init", command: "cat /proc/1/cmdline | tr '\\0' ' '; echo" },
			{ label: "Start a background sleeper", command: "sleep 300 &" },
			{ label: "List your jobs", command: "jobs" },
			{ label: "Kill it", command: "kill %1" },
			{ label: "Kernel's view of load", command: "cat /proc/loadavg" },
		],
	},
};

export const fallback: Environment = {
	title: "Sandbox",
	image: "buildroot",
	steps: basics,
};

export function resolve(slug: string | null): { env: Environment; known: boolean } {
	if (slug && slug in environments) return { env: environments[slug]!, known: true };
	return { env: fallback, known: false };
}
