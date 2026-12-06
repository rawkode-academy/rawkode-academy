<script setup lang="ts">
/** An issue's state: a round, neutral outline with a dot in the state's colour. */
import { css } from "styled-system/css";
import type { IssueState } from "../../lib/types.ts";

const props = defineProps<{ state: IssueState }>();

const styles = {
	root: css({
		display: "inline-flex",
		alignItems: "center",
		gap: "1.5",
		h: "6",
		pl: "2",
		pr: "2.5",
		borderRadius: "full",
		borderWidth: "1px",
		borderColor: "border.strong",
		bg: "bg.surface",
		color: "fg.default",
		fontSize: "sm",
		fontWeight: "medium",
	}),
	dot: css({
		w: "2",
		h: "2",
		borderRadius: "full",
		"&[data-state=open]": { bg: "success.solid" },
		"&[data-state=closed]": { bg: "closed" },
	}),
};
</script>

<template>
	<span :class="styles.root" :data-state="props.state">
		<span :class="styles.dot" :data-state="props.state" aria-hidden="true" />
		{{ props.state === "open" ? "Open" : "Closed" }}
	</span>
</template>
