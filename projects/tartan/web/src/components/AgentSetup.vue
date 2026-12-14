<script setup lang="ts">
/** A copyable, credential-free MCP setup for the repository or the selected project. */
import { computed, ref } from "vue";
import { css } from "styled-system/css";
import { Badge, Button, Dialog } from "./ds/index.ts";
import CodeBlock from "./ui/CodeBlock.vue";
import ProblemAlert from "./ui/ProblemAlert.vue";
import { client } from "../lib/client.ts";
import { joinPath, scopeOf } from "../lib/paths.ts";
import { useResource } from "../lib/resource.ts";

const props = defineProps<{ org: string; repo: string; project: string | null }>();
const open = ref(false);
const authenticated = ref(false);
const name = computed(() => joinPath(props.org, props.repo));
// The site serving this dialog is the origin of the tool catalogue. A user override
// of the CUE registry must never redirect an agent's repository credential.
const argumentsForClient = computed(() => {
	const args = ["mcp", name.value, "--forge", globalThis.location.origin];
	if (props.project) args.push("--project", props.project);
	if (authenticated.value) args.push("--token-env", "TARTAN_TOKEN");
	return args;
});
const config = computed(() => JSON.stringify({
	mcpServers: { tartan: { command: "tt", args: argumentsForClient.value } },
}, null, 2));
const tools = useResource(async (signal) => {
	if (!open.value) return [];
	return client.listTools(props.org, scopeOf(props.repo, props.project), signal);
}, [open, name, () => props.project]);
const reads = computed(() => (tools.data.value ?? []).filter((t) => t.access === "read"));

const styles = {
	body: css({ display: "grid", gap: "4", color: "fg.muted", fontSize: "sm", lineHeight: "relaxed", minW: 0 }),
	label: css({ display: "flex", flexWrap: "wrap", gap: "2", color: "fg.default", alignItems: "center", fontWeight: "medium" }),
	list: css({ display: "grid", gap: "3", borderTopWidth: "1px", borderColor: "border.subtle", pt: "3", overflowWrap: "anywhere" }),
	code: css({ fontFamily: "mono", color: "fg.default" }),
};
</script>

<template>
	<Dialog v-model:open="open" title="Connect an agent" :description="project ? `${name} / ${project}` : name" size="lg">
		<template #trigger><Button size="sm" icon="terminal">Connect agent</Button></template>
		<div :class="styles.body">
			<p>Install <code>tt</code> on the machine running your agent. Add this server to your MCP client to read projects, inspect commit impact and follow events.</p>
			<label :class="styles.label">
				<input v-model="authenticated" type="checkbox" /> Use a repository access token
				<Badge tone="success">Read only</Badge>
			</label>
			<p v-if="authenticated">Give the client a <code>TARTAN_TOKEN</code> environment variable with read access to this repository. Keep the token out of the configuration file.</p>
			<p v-else>Public access only. The server won’t use your personal sign-in.</p>
			<CodeBlock :code="config" filename="MCP configuration" language="json" />
			<ProblemAlert v-if="tools.error.value" :error="tools.error.value" title="Couldn’t list tools" compact @retry="tools.reload()" />
			<p v-else-if="tools.loading.value" role="status">Looking up tools…</p>
			<details v-else-if="reads.length">
				<summary :class="styles.label">{{ reads.length }} extension read {{ reads.length === 1 ? "tool" : "tools" }}</summary>
				<p>Shown for your current session. The agent only receives tools its own credentials allow.</p>
				<ul :class="styles.list">
					<li v-for="tool in reads" :key="`${tool.extension}/${tool.name}`">
						<code :class="styles.code">{{ tool.extension }}/{{ tool.name }}</code>
						<p>{{ tool.description }}</p>
					</li>
				</ul>
			</details>
		</div>
	</Dialog>
</template>
