/**
 * The forge's `file.renderer` glob rule (`tartan_extensions::contributions::glob_matches`):
 * `*` and `?` stay within a directory, `**` crosses them, `[…]` is a character class, and a
 * pattern without `/` matches the file name in any directory.
 */

const toRegExp = (pattern: string): RegExp | null => {
	let source = "";
	for (let i = 0; i < pattern.length; i++) {
		const char = pattern[i]!;
		if (char === "*") {
			if (pattern[i + 1] === "*") {
				i++;
				if (pattern[i + 1] === "/") {
					i++;
					source += "(?:.*/)?";
				} else {
					source += ".*";
				}
			} else {
				source += "[^/]*";
			}
		} else if (char === "?") {
			source += "[^/]";
		} else if (char === "[") {
			const end = pattern.indexOf("]", i + 2);
			if (end < 0) return null;
			let body = pattern.slice(i + 1, end);
			if (body.startsWith("!")) body = `^${body.slice(1)}`;
			source += `[${body.replace(/\\/g, "\\\\")}]`;
			i = end;
		} else {
			source += char.replace(/[.+^${}()|\\]/g, "\\$&");
		}
	}
	try {
		return new RegExp(`^${source}$`);
	} catch {
		return null;
	}
};

/** Whether `path` matches the glob `pattern`. */
export const globMatches = (pattern: string, path: string): boolean => {
	const compiled = toRegExp(pattern);
	if (!compiled) return false;
	const subject = pattern.includes("/") ? path : path.slice(path.lastIndexOf("/") + 1);
	return compiled.test(subject);
};
