<script setup lang="ts">
/**
 * The repository's Commands button: opens the command palette in command mode, where the
 * repository's commands (`command` contributions) come first. Ctrl/Cmd-Shift-K does the same
 * from anywhere.
 */
import { computed } from "vue";
import { css } from "styled-system/css";
import { button } from "styled-system/recipes";
import { registry } from "../../lib/client.ts";
import { openPalette } from "../../lib/command-palette.ts";
import { commands } from "../../lib/contributions.ts";
import Kbd from "../ds/Kbd.vue";
import Icon from "../ui/Icon.vue";

const props = defineProps<{ org: string; repo: string }>();

const list = computed(() => commands(registry.get(props.org, props.repo)));

const styles = {
	label: css({ display: { base: "none", md: "inline" } }),
	hint: css({ display: { base: "none", md: "inline-flex" } }),
};
</script>

<template>
	<button
		v-if="list.length > 0"
		type="button"
		:class="button({ size: 'sm', variant: 'ghost' })"
		aria-haspopup="dialog"
		aria-label="Commands"
		aria-keyshortcuts="Control+Shift+K Meta+Shift+K"
		data-testid="repo-commands"
		@click="openPalette('commands')"
	>
		<Icon name="terminal" :size="14" /> <span :class="styles.label">Commands</span>
		<span :class="styles.hint" aria-hidden="true"><Kbd :keys="['Mod', 'Shift', 'K']" /></span>
	</button>
</template>
