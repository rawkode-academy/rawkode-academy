<script setup lang="ts">
/**
 * A person as an avatar alone (a list row's assignee, a board card's), with who they are in its
 * tooltip and for screen readers. `role` says what they are to the thing: "Assignee".
 */
import { computed, watchEffect } from "vue";
import { css } from "styled-system/css";
import { avatarName, isPerson, personLabel, requestPeople } from "../../lib/people.ts";
import { Avatar } from "../ds";

const props = withDefaults(defineProps<{ id: string; role?: string; size?: "xs" | "sm" | "md" }>(), { size: "sm" });

const valid = computed(() => isPerson(props.id));
watchEffect(() => {
	if (valid.value) requestPeople([props.id]);
});
const label = computed(() => {
	const who = valid.value ? personLabel(props.id) : props.id;
	return props.role ? `${props.role}: ${who}` : who;
});
const wrap = css({ display: "inline-flex", flexShrink: 0, borderRadius: "full" });
</script>

<template>
	<span :title="label" role="img" :aria-label="label" data-person-avatar :class="wrap">
		<Avatar :name="valid ? avatarName(props.id) : props.id" :size="props.size" />
	</span>
</template>
