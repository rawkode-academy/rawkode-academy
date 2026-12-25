<script setup lang="ts">
/** The row over a folder's files: branch, find, add, clone. */
import { ref } from "vue";
import { Button, CopyButton, Input, JumpMenu, Popover } from "@tartan/design-system";
import { css } from "@tartan/design-system/css";

const props = defineProps<{ note: string; url: string }>();
const go = ref("");
const branches = ["main", "feat/retry-landings", "chore/remove-fly", "fix/pds-bsky-app"].map((label) => ({ value: label, label, to: "/repository" }));
const styles = {
	row: css({ display: "flex", alignItems: "center", flexWrap: "wrap", gap: "2.5", mt: "5.5", mb: "3" }),
	note: css({ color: "fg.muted", flex: "1 1 auto" }),
	find: css({ w: { base: "full", sm: "44" }, flex: { base: "1 1 8rem", sm: "0 0 auto" } }),
	clone: css({ display: "grid", gap: "2.5" }),
	url: css({ fontFamily: "mono", fontSize: "code", overflowWrap: "anywhere" }),
};
</script>

<template>
	<div :class="styles.row">
		<JumpMenu :items="branches" current="main" label="Find a branch"><template #trigger><Button icon="branch" icon-end="chevron-down">main</Button></template></JumpMenu>
		<span :class="styles.note">{{ props.note }}</span>
		<div :class="styles.find"><Input v-model="go" label="Go to a file" placeholder="Go to a file" /></div>
		<Button>Add file</Button>
		<Popover title="Clone" align="end" width="24rem">
			<template #trigger><Button variant="solid">Clone</Button></template>
			<div :class="styles.clone"><p :class="styles.url">{{ props.url }}</p><div><CopyButton :value="props.url" label="Copy address" /></div></div>
		</Popover>
	</div>
</template>
