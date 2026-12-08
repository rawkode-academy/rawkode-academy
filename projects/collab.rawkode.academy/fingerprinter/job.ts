import { encodeAudioFingerprint } from "../src/lib/audio-fingerprint.ts";
import { encodeFingerprint } from "../src/lib/fingerprint.ts";
import { extractAudioFingerprint } from "./extract-audio.ts";
import { extractFingerprint } from "./extract.ts";

// The container entry point: fingerprint one cut and store the results. The
// dispatcher (dispatch.ts) hands it, in its environment, short-lived signed
// URLs: one to read the cut and one to write each fingerprint it still needs,
// so the job holds no bucket credentials.
//
//   FINGERPRINT_SOURCE_URL        signed GET of reviews/<review>/v<N>.mp4
//   FINGERPRINT_TARGET_URL        signed PUT of reviews/<review>/v<N>.fp (picture), when it is missing
//   FINGERPRINT_AUDIO_TARGET_URL  signed PUT of reviews/<review>/v<N>.afp (sound), when it is missing
//
// Each PUT is made with Content-Type: application/octet-stream.

const url = (name: string, required: boolean) => {
	const value = process.env[name];
	if (!value) {
		if (required) throw new Error(`${name} must be an http(s) URL`);
		return null;
	}
	if (!/^https?:\/\//.test(value)) throw new Error(`${name} must be an http(s) URL`);
	return value;
};

const store = async (target: string, bytes: Uint8Array, what: string) => {
	const stored = await fetch(target, { method: "PUT", headers: { "Content-Type": "application/octet-stream" }, body: bytes as BodyInit });
	if (!stored.ok) throw new Error(`Storing the ${what} fingerprint failed: HTTP ${stored.status} ${(await stored.text()).slice(0, 200)}`);
	console.log(`Stored the ${what} fingerprint`);
};

const started = Date.now();
const seconds = () => Math.round((Date.now() - started) / 1000);
const source = url("FINGERPRINT_SOURCE_URL", true)!;
const target = url("FINGERPRINT_TARGET_URL", false);
const audioTarget = url("FINGERPRINT_AUDIO_TARGET_URL", false);
if (!target && !audioTarget) throw new Error("Nothing to do: set FINGERPRINT_TARGET_URL or FINGERPRINT_AUDIO_TARGET_URL");

if (target) {
	const fingerprint = await extractFingerprint(source);
	console.log(`Fingerprinted ${fingerprint.count} seconds of picture in ${seconds()}s`);
	await store(target, encodeFingerprint(fingerprint), "picture");
}
if (audioTarget) {
	const fingerprint = await extractAudioFingerprint(source);
	console.log(`Fingerprinted ${fingerprint.count} seconds of sound in ${seconds()}s`);
	await store(audioTarget, encodeAudioFingerprint(fingerprint), "sound");
}
