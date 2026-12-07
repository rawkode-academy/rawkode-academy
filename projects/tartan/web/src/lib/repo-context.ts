/** What a repository's pages share: its identity, installations and contributions, loaded once. */

import { inject, type InjectionKey, type ComputedRef } from "vue";
import type { Contributions } from "./contributions.ts";
import type { Resource } from "./resource.ts";
import type { Installation, RepoView } from "./types.ts";

export interface RepoContext {
	org: ComputedRef<string>;
	repo: ComputedRef<string>;
	info: Resource<RepoView>;
	extensions: Resource<Installation[]>;
	/** The UI its extensions contribute, once listed. */
	contributions: ComputedRef<Contributions | undefined>;
	/** Lists the installations and contributions again, as after a push. */
	refreshExtensions: () => void;
}

export const repoContextKey: InjectionKey<RepoContext> = Symbol("repo");

export const useRepo = (): RepoContext => {
	const context = inject(repoContextKey);
	if (!context) throw new Error("useRepo() outside a repository page");
	return context;
};
