<script setup lang="ts">
/**
 * Moves the issue on the page to another Issues installation of the repository: its own, or
 * one of its projects' (spec issues-extension, *Moving an issue to another installation*).
 * Shown to whoever may close it, when there is somewhere else running Issues; the forge closes this issue
 * with a link to the new one, and the page follows it there.
 */
import { compareProjects, projectOption } from "../../lib/projects.ts";
import { computed, ref } from "vue";
import { useRouter } from "vue-router";
import { notify, Picker } from "../ds/index.ts";
import type { Option } from "@tartan/design-system";
import { client } from "../../lib/client.ts";
import { scopeOf } from "../../lib/paths.ts";
import { useRepo } from "../../lib/repo-context.ts";
import { useResource } from "../../lib/resource.ts";
import { settings } from "../../lib/settings.ts";

const ISSUES = "issues.tartan.rawkode.academy";

const props = defineProps<{ number: number }>();
const { org, repo, project, projects, contributions } = useRepo();
const router = useRouter();

const allowed = computed(() =>
	contributions.value?.actions.some((action) => action.extension === ISSUES && action.id === "close") ?? false
);

/** Whether the repository itself runs Issues, as a move to it needs. */
const repositoryIssues = useResource(
	async (signal) => project.value !== null && allowed.value &&
		(await client.listExtensions(org.value, repo.value, signal)).some((i) => i.extension_id === ISSUES),
	[org, repo, () => project.value !== null, allowed, () => settings.sandbox],
);
const REPOSITORY = "\u0000repository";
const options = computed<Option[]>(() => {
	const list = projects.data.value ?? [];
	const grouped = list.some((p) => Boolean(p.group));
	return [
		...(repositoryIssues.data.value && project.value !== null
			? [{ value: REPOSITORY, label: "Repository", icon: "repo" as const, description: "Its own Issues" }]
			: []),
		...list
			.filter((p) => p.name !== project.value && p.installations.some((i) => i.extension_id === ISSUES))
			.sort(compareProjects)
			.map((p) => projectOption(p, grouped)),
	];
});

const moving = ref(false);
const chosen = computed({
	get: () => undefined as string | undefined,
	set: (value: string | string[] | undefined) => {
		if (typeof value === "string") void move(value === REPOSITORY ? "" : value);
	},
});

const move = async (to: string) => {
	moving.value = true;
	try {
		const moved = await client.moveIssue(org.value, scopeOf(repo.value, project.value), props.number, to);
		const where = to ? `project ${to}` : "the repository";
		notify(`Moved to ${where} as ${moved.to.key ?? `#${moved.to.number}`}`, "success");
		await router.push(moved.to.path);
	} catch (error) {
		notify(error instanceof Error ? error.message : String(error), "danger");
	} finally {
		moving.value = false;
	}
};
</script>

<template>
	<span v-if="allowed && options.length > 0" data-testid="move-issue">
		<Picker v-model="chosen" :options="options" label="Move to" placeholder="Move to…" width="20rem" :disabled="moving" />
	</span>
</template>
