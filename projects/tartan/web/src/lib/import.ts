/**
 * Reading what a person pastes to import from GitHub, the way the forge reads it
 * (`crates/tartan/src/import`): a repository as `owner/name` or a URL, and the slug its name
 * becomes.
 */

const OWNER = /^[A-Za-z0-9-]{1,39}$/;
const NAME = /^[A-Za-z0-9._-]{1,100}$/;

/** `owner/name` from `owner/name`, `github.com/owner/name`, a URL or an SSH remote; `null` otherwise. */
export const githubRepository = (input: string): string | null => {
	let rest = input.trim().replace(/\/+$/, "");
	rest = rest.replace(/^https?:\/\//, "");
	rest = rest.replace(/^(www\.)?github\.com\//, "").replace(/^git@github\.com:/, "");
	rest = rest.replace(/\.git$/, "");
	const [owner, name] = rest.split("/");
	if (!owner || !name || !OWNER.test(owner) || !NAME.test(name) || name === "." || name === "..") return null;
	return `${owner}/${name}`;
};

/** One batch of issue numbers. Never treat an empty or invalid selection as "all". */
export function githubIssueNumbers(input: string): number[] | null {
	const parts = input.trim().split(/(?:\s*,\s*|\s+)/);
	if (parts.length > 25 || !parts.every((part) => /^#?[1-9][0-9]{0,9}$/.test(part))) return null;
	const numbers = parts.map((part) => Number(part.replace(/^#/, "")));
	if (numbers.some((n) => n > 0xffffffff) || new Set(numbers).size !== numbers.length) return null;
	return numbers;
}

/** The slug a repository's name becomes: lowercase, any run of other characters written `-`. */
export const slugFromName = (name: string): string =>
	name
		.toLowerCase()
		.replace(/[^a-z0-9]+/g, "-")
		.replace(/^-+|-+$/g, "")
		.slice(0, 64)
		.replace(/-+$/, "");
