<script setup lang="ts">
/** Where a draft pull request stands now: merged, open, updated since it was opened, or abandoned. */
import { Badge } from "../ds/index.ts";
import type { PullState } from "../../lib/pulls.ts";

const props = defineProps<{ state: PullState | null }>();

const LOOK = {
	merged: { tone: "accent", icon: "merged", label: "Merged" },
	open: { tone: "success", icon: "pull", label: "Draft" },
	updated: { tone: "warning", icon: "pull", label: "Draft · branch moved" },
	abandoned: { tone: "muted", icon: "x", label: "Branch deleted" },
} as const;
</script>

<template>
	<Badge v-if="props.state" :tone="LOOK[props.state].tone" :icon="LOOK[props.state].icon" data-testid="pull-state">
		{{ LOOK[props.state].label }}
	</Badge>
	<Badge v-else tone="muted" icon="pull">Draft</Badge>
</template>
