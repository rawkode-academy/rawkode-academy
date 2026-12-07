<script setup lang="ts">
/**
 * A short hint for the control in the default slot, on hover after a moment and at once on
 * keyboard focus. Never the only place information lives: touch screens do not show it.
 */
import { TooltipContent, TooltipPortal, TooltipProvider, TooltipRoot, TooltipTrigger } from "reka-ui";
import { tooltip } from "styled-system/recipes";
import Kbd from "./Kbd.vue";

const props = withDefaults(
	defineProps<{
		content?: string;
		side?: "top" | "bottom" | "left" | "right";
		shortcut?: string[];
		disabled?: boolean;
		delay?: number;
	}>(),
	{ side: "top", delay: 400 },
);
</script>

<template>
	<slot v-if="props.disabled || (!props.content && !$slots.content)" />
	<TooltipProvider v-else :delay-duration="props.delay" :skip-delay-duration="300">
	<TooltipRoot>
		<TooltipTrigger as-child><slot /></TooltipTrigger>
		<TooltipPortal>
			<TooltipContent :side="props.side" :side-offset="6" :class="tooltip()" :collision-padding="8">
				<slot name="content">{{ props.content }}</slot>
				<Kbd v-if="props.shortcut" :keys="props.shortcut" tone="inverse" />
			</TooltipContent>
		</TooltipPortal>
	</TooltipRoot>
	</TooltipProvider>
</template>
