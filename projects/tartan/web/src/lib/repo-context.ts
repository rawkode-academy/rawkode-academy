/** What a repository's pages share: its identity, installations and contributions, loaded once. */

import { inject, type InjectionKey, type ComputedRef } from "vue";
import type { Contributions } from "./contributions.ts";
import type { Resource } from "./resource.ts";
import type { Installation, ProjectInfo, RepoView } from "./types.ts";

export interface RepoContext {
	org: ComputedRef<string>;
	repo: ComputedRef<string>;
	info: Resource<RepoView>;
	/** Its cuenv projects (none for a repository that is not a monorepo). */
	projects: Resource<ProjectInfo[]>;
	/** The project the page is in (`/-/p/<name>`), or null for the repository's own pages. */
	project: ComputedRef<string | null>;
	/**
	 * Where the page's installations are: the repository's slug, or its project's scope (see
	 * `scopeOf`). Pass it instead of `repo` to reach extensions.
	 */
	scope: ComputedRef<string>;
	/** Repository installations for the overview and admin controls. Projects carry their own. */
	extensions: Resource<Installation[]>;
	/** The UI the installations of `scope` contribute, once listed. */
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
