/**
 * The branches (Jujutsu bookmarks) and tags of a repository by the commit each points at, for
 * labelling changes. The first page of each is enough to label recent history; a failure
 * leaves changes unlabelled rather than failing the page.
 */
import { computed, type Ref } from "vue";
import { client } from "./client.ts";
import { labelsBySha, type RefLabel } from "./code.ts";
import { useResource } from "./resource.ts";

/** Branches and tags read per kind. */
const LABEL_REFS = 100;

export const useRefLabels = (org: Ref<string>, repo: Ref<string>) => {
	const refs = useResource(async (signal) => {
		const read = async (kind: "branches" | "tags") => {
			try {
				return (await client.code.listRefs(org.value, repo.value, kind, { n: LABEL_REFS }, signal)).refs;
			} catch (error) {
				if (signal.aborted) throw error;
				return [];
			}
		};
		const [branches, tags] = await Promise.all([read("branches"), read("tags")]);
		return labelsBySha(branches, tags);
	}, [org, repo]);
	return computed(() => (sha: string): RefLabel[] => refs.data.value?.get(sha) ?? []);
};
