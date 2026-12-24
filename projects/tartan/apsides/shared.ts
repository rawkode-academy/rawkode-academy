import { namespace } from "./config.ts";

export const named = (name: string, app = name) => ({
	name,
	namespace,
	labels: { "app.kubernetes.io/name": app },
});

export const selects = (app: string) => ({ matchLabels: { "app.kubernetes.io/name": app } });

/** Every pod runs as this user, which owns the files the images write. */
export const unprivileged = {
	runAsUser: 10001,
	runAsGroup: 10001,
	fsGroup: 10001,
	runAsNonRoot: true,
	seccompProfile: { type: "RuntimeDefault" },
};

export const locked = { allowPrivilegeEscalation: false, capabilities: { drop: ["ALL"] } };

export const fromSecret = (name: string, key = name) => ({
	name,
	valueFrom: { secretKeyRef: { name: "tartan", key } },
});

export const bucketKeys = [fromSecret("TARTAN_S3_ACCESS_KEY"), fromSecret("TARTAN_S3_SECRET_KEY")];

/** Changes when `value` does (FNV-1a, 64 bits). It only tells versions apart; it proves nothing. */
export const fingerprint = (value: unknown): string => {
	let hash = 0xcbf29ce484222325n;
	for (const character of JSON.stringify(value)) {
		hash = BigInt.asUintN(64, (hash ^ BigInt(character.codePointAt(0)!)) * 0x100000001b3n);
	}
	return hash.toString(16).padStart(16, "0");
};
