<script setup lang="ts">
/** What is in a folder: each file, the change that last touched it, and when. */
import { computed, nextTick, ref, useTemplateRef } from "vue";
import { fileList } from "@tartan/design-system/recipes";
import Icon from "./Icon.vue";
import { Press } from "./internal/Press.ts";
import type { To } from "./types.ts";

export interface FileEntry {
	name: string;
	kind: "file" | "folder";
	to?: To;
	href?: string;
	/** The last change's first line. */
	change?: string;
	changeTo?: To;
	changeHref?: string;
	when?: string;
	/** Kept back until asked for: dotfiles and lockfiles. */
	minor?: boolean;
}

const props = withDefaults(defineProps<{ files: FileEntry[]; label?: string }>(), { label: "Files" });
const all = ref(false);
const kept = computed(() => props.files.filter((f) => f.minor));
const main = computed(() => props.files.filter((f) => !f.minor));
const shown = computed(() => (all.value ? [...main.value, ...kept.value] : main.value));
const table = useTemplateRef<HTMLTableElement>("table");
const showAll = async () => {
	const first = main.value.length;
	all.value = true;
	await nextTick();
	table.value?.rows[first]?.querySelector<HTMLElement>("a, button")?.focus();
};
const styles = fileList();
</script>

<template>
	<table ref="table" :class="styles.root" :aria-label="props.label">
		<tbody>
			<tr v-for="file in shown" :key="file.name" :class="styles.row">
				<td :class="styles.name">
					<Press as="span" :to="file.to" :href="file.href" :class="styles.link"><Icon :name="file.kind" :class="styles.icon" :data-kind="file.kind" /><span>{{ file.name }}</span></Press>
				</td>
				<td :class="styles.change"><Press as="span" :to="file.changeTo" :href="file.changeHref">{{ file.change }}</Press></td>
				<td :class="styles.when">{{ file.when }}</td>
			</tr>
		</tbody>
	</table>
	<button v-if="kept.length && !all" type="button" :class="styles.more" @click="showAll">Show {{ kept.length }} more</button>
</template>
