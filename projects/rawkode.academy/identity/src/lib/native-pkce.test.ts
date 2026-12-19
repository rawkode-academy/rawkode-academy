import { expect, test } from "bun:test";
import { validNativeAuthorization } from "./native-pkce";

const valid = {
	client_id: "rawkode-cloud-kubectl",
	redirect_uri: "http://127.0.0.1:18000/",
	response_type: "code",
	code_challenge: "a".repeat(43),
	code_challenge_method: "S256",
};

test("kubelogin uses one exact loopback redirect and S256", () => {
	expect(validNativeAuthorization(new URLSearchParams(valid))).toBe(true);
	for (const change of [
		{ redirect_uri: "http://localhost:18000/" },
		{ response_type: "token" },
		{ code_challenge_method: "plain" },
		{ code_challenge: "short" },
	]) {
		expect(validNativeAuthorization(new URLSearchParams({ ...valid, ...change }))).toBe(false);
	}
	for (const key of Object.keys(valid)) {
		const params = new URLSearchParams(valid);
		params.append(key, "another");
		expect(validNativeAuthorization(params)).toBe(false);
		params.delete(key);
		if (key !== "client_id") expect(validNativeAuthorization(params)).toBe(false);
	}
	const ambiguous = new URLSearchParams({ client_id: "another" });
	ambiguous.append("client_id", valid.client_id);
	expect(validNativeAuthorization(ambiguous)).toBe(false);
});

test("mobile retains its redirect and PKCE requirement, other clients pass through", () => {
	const mobile = new URLSearchParams({
		...valid, client_id: "rawkode-academy-mobile", redirect_uri: "academy.rawkode.app:/oauth2redirect",
	});
	expect(validNativeAuthorization(mobile)).toBe(true);
	mobile.delete("code_challenge");
	expect(validNativeAuthorization(mobile)).toBe(false);
	expect(validNativeAuthorization(new URLSearchParams("client_id=tartan"))).toBe(true);
});
