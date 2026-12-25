<script setup lang="ts">
import { ref } from "vue";
import { RouterLink } from "vue-router";
import { type BuildStep, BuildSteps, Button, Dialog, Fact, Facts, Input, Item, notify, Page, PageTitle, PlaceBar, Section } from "@tartan/design-system";
import { css } from "@tartan/design-system/css";
import { places } from "../data/index.ts";
import Tools from "../Tools.vue";

const side = ref<"main" | "work">("main");
const stopping = ref(false);
const find = ref("");
const tests = [
	"branch_updates::tests::a_branch_ahead_of_the_target_lands_unchanged",
	"branch_updates::tests::a_rebase_replays_each_commit_once",
	"branch_updates::tests::a_squash_is_one_commit_with_the_given_message",
	"branch_updates::tests::what_was_tried_is_known_before_it_lands_and_found_afterwards",
	"branch_updates::tests::an_update_whose_target_is_gone_stands_nowhere",
	"branch_updates::tests::a_rule_sees_what_would_land_and_may_refuse_it",
	"branch_updates::tests::nothing_moves_when_a_branch_did",
	"branch_updates::tests::refusals_say_why",
	"branch_updates::tests::changes_the_target_has_are_empty",
	"push_gate::tests::commands_are_read_once_they_have_all_arrived",
	"push_gate::tests::people_push_what_their_permissions_allow",
	"push_gate::tests::the_forge_keeps_its_own_refs",
	"push_gate::tests::what_could_hide_a_ref_is_refused",
];
const steps: BuildStep[] = [
	{ id: "fmt", name: "cargo fmt --check", status: "passed", time: "4s" },
	{ id: "clippy", name: "cargo clippy --all-targets --locked -- -D warnings", status: "passed", time: "2m 41s", log: "    Checking tartan-forge\n    Checking tartan-extensions\n    Checking tartan\n    Finished `dev` profile" },
	{ id: "clippy-dev", name: "cargo clippy --all-targets --locked --features tartan/dev-identity,tt/dev-identity", status: "passed", time: "1m 58s", log: "    Checking tartan\n    Checking tt\n    Finished `dev` profile" },
	{ id: "test", name: "cargo test --locked --lib --bins", status: "running", time: "1m 12s", log: ["     Running unittests src/lib.rs (tartan)", ...tests.map((t) => `test ${t} ... ok`)].join("\n") },
];
const styles = {
	steps: css({ mt: "6", mx: "calc(var(--page-gutter) * -1)" }),
	find: css({ w: "44" }),
	muted: css({ color: "fg.muted", mt: "-2", mb: "3.5" }),
	row: css({ display: "flex", gap: "2.5" }),
};
</script>

<template>
	<Page v-model:side="side" title="Rust" main-label="Log" work-label="Build">
		<template #place><PlaceBar :steps="places.build" :home="{ label: 'Tartan', to: '/' }" /></template>
		<PageTitle title="Rust" summary="Formatting, lints and unit tests for the workspace">
			<template #actions><div :class="styles.find"><Input v-model="find" type="search" label="Find in the log" placeholder="Find in the log" /></div><Button>Whole log</Button></template>
		</PageTitle>
		<div :class="styles.steps"><BuildSteps :steps="steps" /></div>

		<template #tools><Tools /></template>
		<template #work>
			<Section title="tartan / test is running" lead>
				<p :class="styles.muted">Three of its four parts have passed.</p>
				<div :class="styles.row">
					<Dialog v-model:open="stopping" alert size="sm" title="Stop this build?" description="What has passed so far is thrown away, and the pull request can’t land until it runs again.">
						<template #trigger><Button>Stop it</Button></template>
						<template #footer="{ close }">
							<Button @click="close">Keep it running</Button>
							<Button variant="dangerSolid" @click="close(); notify('Stopped tartan / test', 'danger')">Stop it</Button>
						</template>
					</Dialog>
					<Button @click="notify('Running it again', 'info')">Run it again</Button>
				</div>
			</Section>
			<Section title="Parts" count="4">
				<Item status="running" status-label="Running" title="Rust" meta="Formatting, lints and unit tests" to="/build" current><template #end>5m 55s</template></Item>
				<Item status="passed" status-label="Passed" title="Extensions" meta="Each first-party extension" to="/build" :current="false"><template #end>3m 20s</template></Item>
				<Item status="passed" status-label="Passed" title="Web" meta="Check, test and build" to="/build" :current="false"><template #end>2m 06s</template></Item>
				<Item status="passed" status-label="Passed" title="Docs" meta="Build and lint the site" to="/build" :current="false"><template #end>48s</template></Item>
			</Section>
			<Section title="About it">
				<Facts>
					<Fact name="For"><RouterLink to="/pull">Retry landings, name calling extensions, reserve refs</RouterLink></Fact>
					<Fact name="Commit"><code>51024a6</code> on <code>feat/retry-landings</code></Fact>
					<Fact name="Attempt" value="First" />
					<Fact name="Set in"><RouterLink to="/file"><code>projects/tartan/env.cue</code></RouterLink></Fact>
				</Facts>
			</Section>
		</template>
	</Page>
</template>
