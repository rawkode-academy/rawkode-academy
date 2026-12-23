<script setup lang="ts">
/**
 * A repository's settings, for forge owners: what its extensions show in `settings.repo`.
 * Everything is configured in the repository's `tartan.cue`.
 */
import { computed } from "vue";
import { css } from "styled-system/css";
import { Alert, Button, EmptyState, Skeleton } from "../components/ds/index.ts";
import ExtSlot from "../components/ext/ExtSlot.vue";
import SettingsSection from "../components/settings/SettingsSection.vue";
import { account, hasRight } from "../lib/account.ts";
import { inSlot } from "../lib/contributions.ts";
import { repoLocation } from "../lib/paths.ts";
import { useRepo } from "../lib/repo-context.ts";

const { org, repo, contributions } = useRepo();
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
			What extensions show here, such as deploy keys, is restricted to forge owners.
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
			<EmptyState
				v-else
				icon="settings"
				title="Nothing to set here"
				description="A repository is configured in its tartan.cue. Extensions that need something from its owners, such as Mirrors, show it here."
			/>
		</template>
	</div>
</template>
