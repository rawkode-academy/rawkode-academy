import { encodeFingerprint } from "../src/lib/fingerprint.ts";
import { extractFingerprint } from "./extract.ts";

// The container entry point: fingerprint one cut and store the result. The dispatcher
// (dispatch.ts) hands it, in its environment, two short-lived signed URLs, one to read the cut and
// one to write its fingerprint, so the job holds no bucket credentials.
//
//   FINGERPRINT_SOURCE_URL  signed GET of reviews/<review>/v<N>.mp4
//   FINGERPRINT_TARGET_URL  signed PUT of reviews/<review>/v<N>.fp (Content-Type: application/octet-stream)

const url = (name: string) => {
	const value = process.env[name];
	if (!value || !/^https?:\/\//.test(value)) throw new Error(`${name} must be an http(s) URL`);
	return value;
};

const started = Date.now();
const source = url("FINGERPRINT_SOURCE_URL");
const target = url("FINGERPRINT_TARGET_URL");
const fingerprint = await extractFingerprint(source);
console.log(`Fingerprinted ${fingerprint.count} seconds in ${Math.round((Date.now() - started) / 1000)}s`);

const stored = await fetch(target, { method: "PUT", headers: { "Content-Type": "application/octet-stream" }, body: encodeFingerprint(fingerprint) as BodyInit });
if (!stored.ok) throw new Error(`Storing the fingerprint failed: HTTP ${stored.status} ${(await stored.text()).slice(0, 200)}`);
console.log("Stored the fingerprint");
