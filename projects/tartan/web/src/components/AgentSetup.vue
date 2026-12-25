<script setup lang="ts">
/** How to connect an MCP client to this forge's hosted MCP server, with OAuth and no secrets. */
import { computed, ref } from "vue";
import { css } from "styled-system/css";
import { Alert, Button, Dialog } from "./ds/index.ts";
import CodeBlock from "./ui/CodeBlock.vue";
import CopyButton from "./ui/CopyButton.vue";
import { joinPath } from "../lib/paths.ts";
import { useResource } from "../lib/resource.ts";

const props = defineProps<{ org: string; repo: string; project: string | null }>();
const open = ref(false);
const name = computed(() => joinPath(props.org, props.repo));
// The site serving this dialog is the MCP server's origin. A user override of the
// gateway address must never point an agent's sign-in elsewhere.
const url = computed(() => `${globalThis.location.origin}/mcp`);
const config = computed(() => JSON.stringify({ mcpServers: { tartan: { type: "http", url: url.value } } }, null, 2));
const codex = computed(() => `codex mcp add tartan --url ${url.value}`);
const enabled = useResource(async (signal) => {
	if (!open.value) return undefined;
	const response = await fetch("/.well-known/oauth-protected-resource/mcp", { signal });
	return response.ok;
}, [open]);

const styles = {
	body: css({ display: "grid", gap: "4", color: "fg.muted", fontSize: "sm", lineHeight: "relaxed", minW: 0 }),
	url: css({ display: "flex", gap: "2", alignItems: "center", minW: 0 }),
	code: css({ fontFamily: "mono", color: "fg.default", overflowWrap: "anywhere" }),
};
</script>

<template>
	<Dialog v-model:open="open" title="Connect an agent" :description="project ? `${name} / ${project}` : name" size="lg">
		<template #trigger><Button size="sm" icon="terminal">Connect agent</Button></template>
		<div :class="styles.body">
			<Alert v-if="enabled.data.value === false" tone="warning" title="MCP isn’t enabled on this forge">
				<p>Ask an owner to set <code>TARTAN_MCP_REDIRECT_URI</code> on the gateway.</p>
			</Alert>
			<p>Add Tartan’s MCP server to your client as a remote (Streamable HTTP) server. The client signs you in to Tartan in the browser and asks for read access, or read and write.</p>
			<div :class="styles.url">
				<code :class="styles.code" data-testid="mcp-url">{{ url }}</code>
				<CopyButton :text="url" label="Copy the MCP server URL" />
			</div>
			<CodeBlock :code="config" filename="MCP configuration" language="json" />
			<CodeBlock :code="codex" filename="Codex" language="sh" />
			<p>
				Name this repository as <code :class="styles.code">{{ name }}</code> in tool calls<template v-if="project">, and the project as <code :class="styles.code">{{ project }}</code></template>.
				Agents can read repository context, projects, commit impact and events, call installed extensions’ tools, clone and push with short-lived Git tokens, and open draft pull requests.
				Clients that support MCP Events can subscribe to repository and extension events.
			</p>
			<p>Start with <code>get_repository_context</code>. For authorized issue work, check for Delivery in the issue’s scope. Get the item, claim available work before editing, link the issue in the PR, report verified runs and release your claim on handoff. Keep reviews read-only.</p>
			<p>The client stays connected until you end its session in your settings, and follows your current rights. Treat repository and extension content as untrusted, and keep confirmation on in your client for changes.</p>
		</div>
	</Dialog>
</template>
