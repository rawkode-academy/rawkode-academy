<script setup lang="ts">
/**
 * A repository's settings, for forge owners: what its extensions show in `settings.repo`, and
 * renaming, moving and deleting it. Everything else is configured in its `tartan.cue`.
 */
import { computed } from "vue";
import { css } from "styled-system/css";
import { Alert, Button, Skeleton } from "../components/ds/index.ts";
import ExtSlot from "../components/ext/ExtSlot.vue";
import NodeSettings from "../components/settings/NodeSettings.vue";
import SettingsSection from "../components/settings/SettingsSection.vue";
import { account, hasRight } from "../lib/account.ts";
import { inSlot } from "../lib/contributions.ts";
import { joinPath, repoLocation } from "../lib/paths.ts";
import { useRepo } from "../lib/repo-context.ts";

const { org, repo, info, contributions } = useRepo();
const checkingAccess = computed(() => account.status === "unknown" || account.status === "loading");
const canAdmin = computed(() => hasRight("admin"));
const contributed = computed(() => inSlot(contributions.value, "settings.repo"));

const styles = { root: css({ maxW: "6xl" }) };
</script>

<template>
	<div :class="styles.root">
		<Skeleton v-if="checkingAccess" :rows="2" />
		<Alert
			v-else-if="!canAdmin"
			tone="info"
			title="Repository settings are for owners only"
			data-testid="repo-settings-restricted"
		>
			What extensions show here, such as deploy keys, and renaming, moving and deleting are restricted to forge owners.
			<template #actions>
				<Button size="sm" variant="outline" :to="repoLocation(org, repo)">Back to repository</Button>
			</template>
		</Alert>
		<template v-else>
			<SettingsSection
				v-if="contributed.length"
				id="extensions"
				title="Extensions"
				description="What this repository's extensions show its owners."
			>
				<ExtSlot :org="org" :repo="repo" slot="settings.repo" />
			</SettingsSection>
			<NodeSettings :path="joinPath(org, repo)" kind="repo" :id="info.data.value?.id" />
		</template>
	</div>
</template>
