<script setup lang="ts">
/** Where `notify()` shows. Mount it once, in the app's shell. */
import { computed, useId } from "vue";
import * as machine from "@zag-js/toast";
import { normalizeProps, useMachine } from "@zag-js/vue";
import { toast } from "@tartan/design-system/recipes";
import Toast from "./internal/Toast.vue";
import { toasts } from "./toaster.ts";

const id = useId();
const service = useMachine(machine.group.machine, { id: `toasts-${id}`, store: toasts });
const api = computed(() => machine.group.connect(service, normalizeProps));
</script>

<template>
	<div v-bind="api.getGroupProps({ label: 'Notifications' })" :class="toast().viewport">
		<Toast v-for="(t, i) in api.getToasts()" :key="t.id" :toast="t" :index="i" :parent="service" />
	</div>
</template>
