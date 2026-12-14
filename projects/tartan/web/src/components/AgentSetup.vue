<script setup lang="ts">
/** A copyable, credential-free MCP setup for the repository or the selected project. */
import { computed, ref, watch } from "vue";
import { css } from "styled-system/css";
import { Alert, Badge, Button, Dialog, Select } from "./ds/index.ts";
import { hasRight } from "../lib/account.ts";
import { settings } from "../lib/settings.ts";
import type { InstalledTool, NewToken } from "../lib/types.ts";
import CopyButton from "./ui/CopyButton.vue";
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
	if (selected.value) args.push("--allow-write", keyOf(selected.value));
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

// A tool grant supplements read access. Never grant Git push or a general write scope.
const keyOf = (t: InstalledTool) => `${t.extension}/${t.name}`;
const canGrant = computed(() => authenticated.value && hasRight("write") && !settings.sandbox);
const writes = computed(() => (tools.data.value ?? []).filter((t) => t.access !== "read"));
const choices = computed(() => [
	{ value: "read", label: "Read only" },
	...writes.value.map((t) => ({ value: keyOf(t), label: keyOf(t) })),
]);
const permission = ref<string | undefined>("read");
const selected = computed(() => canGrant.value ? writes.value.find((tool) => keyOf(tool) === permission.value) : undefined);
const created = ref<NewToken>();
const creating = ref(false);
const error = ref<unknown>();
let revision = 0;
watch([open, name, () => props.project, canGrant], () => {
	permission.value = "read";
	created.value = undefined;
	error.value = undefined;
	revision++;
}, { flush: "sync" });
watch(permission, () => {
	error.value = undefined;
	created.value = undefined;
	revision++;
}, { flush: "sync" });

const createGrant = async () => {
	const tool = selected.value;
	if (!open.value || !tool || creating.value || created.value) return;
	const submitted = revision;
	creating.value = true;
	error.value = undefined;
	const grant = { project: props.project ?? "", extension: tool.extension, tool: tool.name, pin: tool.pin };
	try {
		const result = await client.createToken({
			name: `MCP ${props.project ?? props.repo} · ${tool.name}`.slice(0, 60),
			repos: [name.value], scopes: ["read"], tool_grant: grant, expires_in_days: 1,
		});
		if (submitted !== revision) return;
		const token = result.token;
		const issued = token.tool_grant;
		if (token.scopes.length !== 1 || token.scopes[0] !== "read" || token.repos?.length !== 1 ||
			token.repos[0] !== name.value || issued?.pin !== grant.pin || issued.extension !== grant.extension ||
			issued.tool !== grant.tool || issued.project !== grant.project) {
			throw new Error("The forge did not confirm the requested grant. Check your access tokens in Settings.");
		}
		created.value = result;
	} catch (cause) {
		if (submitted === revision) error.value = cause;
	} finally {
		creating.value = false;
	}
};

const styles = {
	body: css({ display: "grid", gap: "4", color: "fg.muted", fontSize: "sm", lineHeight: "relaxed", minW: 0 }),
	label: css({ display: "flex", flexWrap: "wrap", gap: "2", color: "fg.default", alignItems: "center", fontWeight: "medium" }),
	list: css({ display: "grid", gap: "3", borderTopWidth: "1px", borderColor: "border.subtle", pt: "3", overflowWrap: "anywhere" }),
	code: css({ fontFamily: "mono", color: "fg.default", overflowWrap: "anywhere" }),
	grant: css({ display: "grid", gap: "2", minW: 0, overflowWrap: "anywhere" }),
	secret: css({ display: "flex", gap: "2", alignItems: "center", mt: "2" }),
};
</script>

<template>
	<Dialog v-model:open="open" title="Connect an agent" :description="project ? `${name} / ${project}` : name" size="lg">
		<template #trigger><Button size="sm" icon="terminal">Connect agent</Button></template>
		<div :class="styles.body">
			<p>Install <code>tt</code> on the machine running your agent. Add this server to your MCP client to read projects, inspect commit impact and follow events.</p>
			<label :class="styles.label">
				<input v-model="authenticated" type="checkbox" /> Use a repository access token
				<Badge :tone="selected ? 'warning' : 'success'">{{ selected ? 'One write tool' : 'Read only' }}</Badge>
			</label>
			<p v-if="authenticated">Give the client a <code>TARTAN_TOKEN</code> environment variable with read access to this repository. Keep the token out of the configuration file.</p>
			<p v-else>Public access only. The server won’t use your personal sign-in.</p>
			<div v-if="canGrant && writes.length" :class="styles.grant">
				<Select v-model="permission" :options="choices" label="Agent permissions" :disabled="creating" />
				<template v-if="selected">
					<p><strong>{{ keyOf(selected) }}</strong> · v{{ selected.version }}</p>
					<p>{{ selected.description }}</p>
					<p>This token reads the whole repository. It can only make changes with this tool in {{ project ? `project ${project}` : "the repository installation" }}. It cannot push Git commits. A package change requires a new grant.</p>
					<Alert v-if="created" tone="success" title="Copy this token now">
						<p>It expires in one day. Manage it in Settings under Access tokens.</p>
						<div :class="styles.secret" data-token-secret>
							<code :class="styles.code">{{ created.secret }}</code>
							<CopyButton :text="created.secret" label="Copy the token" />
						</div>
					</Alert>
					<Button v-else size="sm" variant="solid" :loading="creating" data-testid="create-agent-grant" @click="createGrant">
						Create one-day token for {{ selected.name }}
					</Button>
					<ProblemAlert v-if="error" :error="error" compact no-retry />
				</template>
			</div>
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
