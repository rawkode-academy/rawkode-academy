<script setup lang="ts">
/** Copies a value, and says so for a moment. */
import { computed, useId } from "vue";
import * as machine from "@zag-js/clipboard";
import { normalizeProps, useMachine } from "@zag-js/vue";
import type { ButtonVariantProps } from "@tartan/design-system/recipes";
import Button from "./Button.vue";
import IconButton from "./IconButton.vue";

const props = withDefaults(
	defineProps<{ value: string; label?: string; iconOnly?: boolean; variant?: NonNullable<ButtonVariantProps["variant"]>; size?: NonNullable<ButtonVariantProps["size"]> }>(),
	{ label: "Copy", variant: "outline", size: "md" },
);
const id = useId();
const service = useMachine(
	machine.machine,
	computed(() => ({ id: `copy-${id}`, value: props.value, timeout: 2000 })),
);
const api = computed(() => machine.connect(service, normalizeProps));
const word = computed(() => (api.value.copied ? "Copied" : props.label));
</script>

<template>
	<IconButton v-if="props.iconOnly" :icon="api.copied ? 'check' : 'copy'" :label="word" variant="ghost" :size="props.size" @click="api.copy()" />
	<Button v-else :variant="props.variant" :size="props.size" @click="api.copy()"><span aria-live="polite">{{ word }}</span></Button>
</template>
