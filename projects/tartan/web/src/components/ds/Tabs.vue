<script setup lang="ts">
/**
 * Tabs that switch panels within a page (for tabs that are links between pages, use the
 * `tabs` recipe on RouterLinks). Each tab's panel is the slot named after its value.
 */
import { TabsContent, TabsList, TabsRoot, TabsTrigger } from "reka-ui";
import { css } from "styled-system/css";
import { badge, tabs } from "styled-system/recipes";
import Icon from "../ui/Icon.vue";
import type { IconName } from "./types.ts";

const model = defineModel<string>();
const props = withDefaults(
	defineProps<{ items: { value: string; label: string; icon?: IconName; count?: number; disabled?: boolean }[]; size?: "sm" | "md"; label?: string }>(),
	{ size: "md" },
);
const styles = tabs({ size: props.size });
const panel = css({ outline: "none", pt: "4" });
</script>

<template>
	<TabsRoot v-model="model" :default-value="props.items[0]?.value" activation-mode="manual">
		<TabsList :class="styles.list" :aria-label="props.label">
			<TabsTrigger v-for="t in props.items" :key="t.value" :value="t.value" :disabled="t.disabled" :class="styles.tab">
				<Icon v-if="t.icon" :name="t.icon" :size="14" />
				{{ t.label }}
				<span v-if="t.count !== undefined" :class="badge({ tone: 'neutral' })">{{ t.count }}</span>
			</TabsTrigger>
			<slot name="end" />
		</TabsList>
		<TabsContent v-for="t in props.items" :key="t.value" :value="t.value" :class="panel">
			<slot :name="t.value" />
		</TabsContent>
	</TabsRoot>
</template>
