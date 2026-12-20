<script setup lang="ts">
/**
 * The person's own sessions (design D6): browser sessions and `tt`'s CLI sessions with their
 * device names. Ending the current one signs this browser out.
 */
import { useRouter } from "vue-router";
import { css } from "styled-system/css";
import { Badge, Button } from "../ds";
import Icon from "../ui/Icon.vue";
import { panel } from "./panel.ts";
import SettingsSection from "./SettingsSection.vue";
import { setAccount } from "../../lib/account.ts";
import { client } from "../../lib/client.ts";
import { useResource } from "../../lib/resource.ts";
import { settings } from "../../lib/settings.ts";
import { absoluteTime, relativeTime } from "../../lib/time.ts";
import { notify } from "../../lib/toast.ts";
import type { SessionInfo } from "../../lib/types.ts";
import ProblemAlert from "../ui/ProblemAlert.vue";
import Skeleton from "../ui/Skeleton.vue";

const router = useRouter();
const sessions = useResource((signal) => client.sessions(signal), [() => settings.sandbox]);

const end = async (session: SessionInfo) => {
	try {
		await client.endSession(session.id);
		if (session.current) {
			setAccount({ anonymous: true, dev_identity: false });
			await router.push({ name: "sign-in" });
			return;
		}
		notify(
			session.kind === "cli"
				? `Ended tt's session on ${session.device ?? "a device"}`
				: session.kind === "mcp"
					? "Disconnected the MCP connector"
					: "Ended the session",
			"success",
		);
		await sessions.reload({ quiet: true });
	} catch (cause) {
		notify(cause instanceof Error ? cause.message : String(cause), "danger");
	}
};

const sessionIcon = { browser: "monitor", cli: "terminal", mcp: "link" } as const;
const sessionLabel = { browser: "Browser", cli: "tt (CLI)", mcp: "MCP connector" } as const;

const styles = {
	pad: css({ p: { base: "4", sm: "5" } }),
	device: css({ fontWeight: "semibold" }),
};
</script>

<template>
	<SettingsSection
		id="sessions-title"
		title="Sessions"
		description="Browsers, tt command lines and MCP connectors signed in as you. End any you don't recognise."
	>
		<div :class="panel.root">
			<div v-if="sessions.error.value" :class="styles.pad">
				<ProblemAlert :error="sessions.error.value" compact @retry="sessions.reload()" />
			</div>
			<div v-else-if="!sessions.data.value" :class="styles.pad"><Skeleton :rows="2" /></div>
			<p v-else-if="sessions.data.value.length === 0" :class="panel.empty">No sessions.</p>
			<ul v-else :class="panel.rows" role="list" data-session-list>
				<li v-for="session in sessions.data.value" :key="session.id" :class="panel.row">
					<span :class="panel.tile"><Icon :name="sessionIcon[session.kind]" :size="16" /></span>
					<div :class="panel.main">
						<span :class="panel.primary">
							<span :class="styles.device">{{ session.device ?? "Unknown device" }}</span>
							<Badge v-if="session.current" tone="success" dot>this browser</Badge>
						</span>
						<span :class="panel.meta">
							<span>{{ sessionLabel[session.kind] }}</span>
							<span :class="panel.wide" :title="absoluteTime(session.created_at)">signed in {{ relativeTime(session.created_at) }}</span>
							<span :title="absoluteTime(session.last_used_at)">used {{ relativeTime(session.last_used_at) }}</span>
						</span>
					</div>
					<Button size="sm" :variant="session.current ? 'outline' : 'danger'" :icon="session.current ? 'logout' : undefined" @click="end(session)">
						{{ session.current ? "Sign out" : "End" }}
					</Button>
				</li>
			</ul>
		</div>
	</SettingsSection>
</template>
