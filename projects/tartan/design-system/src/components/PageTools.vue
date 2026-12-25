<script setup lang="ts">
/** The top of the work side: find anything, start something, what waits for you, and you. */
import { tools } from "@tartan/design-system/recipes";
import Avatar from "./Avatar.vue";
import Button from "./Button.vue";
import Icon from "./Icon.vue";
import Input from "./Input.vue";
import { Press } from "./internal/Press.ts";
import Menu from "./Menu.vue";
import type { MenuEntry, To } from "./types.ts";

const search = defineModel<string>("search", { default: "" });
const props = withDefaults(
	defineProps<{
		person?: { name: string; src?: string };
		/** How many things wait for you: a dot when there are any, and said aloud. */
		waiting?: number;
		inbox?: { to?: To; href?: string };
		create?: MenuEntry[];
		you?: MenuEntry[];
		placeholder?: string;
	}>(),
	{ waiting: 0, placeholder: "Find code, people, pull requests" },
);
const emit = defineEmits<{ search: [text: string] }>();
const styles = tools();
</script>

<template>
	<div :class="styles.root">
		<form role="search" :class="styles.search" @submit.prevent="emit('search', search)">
			<Input v-model="search" type="search" icon="search" :placeholder="props.placeholder" label="Find anything" />
		</form>
		<Menu v-if="props.create?.length" :items="props.create" align="end" label="New"><template #trigger><Button>New</Button></template></Menu>
		<Press v-if="props.inbox" :to="props.inbox.to" :href="props.inbox.href" :class="styles.inbox" :aria-label="props.waiting ? `Inbox, ${props.waiting} waiting` : 'Inbox'">
			<Icon name="bell" :size="20" />
			<span v-if="props.waiting" :class="styles.dot" />
		</Press>
		<Menu v-if="props.person && props.you?.length" :items="props.you" align="end" label="You">
			<template #trigger><button type="button" :class="styles.you"><Avatar :name="props.person.name" :src="props.person.src" plain /><span class="sr-only">{{ props.person.name }}</span></button></template>
		</Menu>
		<Avatar v-else-if="props.person" :name="props.person.name" :src="props.person.src" plain label />
	</div>
</template>
