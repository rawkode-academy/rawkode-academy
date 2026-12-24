import { expect, test } from "bun:test";
import { exportJWK, generateKeyPair, SignJWT } from "jose";
import { audience, authenticate, type Issuer } from "../src/auth";
import { metricRows } from "../src/otlp";

const config = Bun.JSONC.parse(
	await Bun.file(new URL("../wrangler.jsonc", import.meta.url)).text(),
) as { vars: { OTLP_ISSUERS: Issuer[] } };
const cluster = config.vars.OTLP_ISSUERS.filter((i) => i.issuer === "https://kubernetes.rawkode.cloud:6443");

test("every entry for the cluster has the cluster's keys", () => {
	expect(cluster.length).toBeGreaterThan(1);
	for (const entry of cluster) expect(entry.keys).toEqual(cluster[0]!.keys);
});

test("the nodes write as rawkode-cloud and Tartan as tartan", async () => {
	const { privateKey, publicKey } = await generateKeyPair("RS256");
	const keys = { keys: [{ ...(await exportJWK(publicKey)), kid: "k", alg: "RS256" }] };
	const as = async (account: string) => {
		const token = await new SignJWT({})
			.setProtectedHeader({ alg: "RS256", kid: "k" })
			.setIssuer("https://kubernetes.rawkode.cloud:6443")
			.setSubject(`system:serviceaccount:${account}`)
			.setAudience(audience)
			.setIssuedAt()
			.setExpirationTime("1h")
			.sign(privateKey);
		const request = new Request("https://telemetry.rawkode.tools/v1/metrics", {
			headers: { authorization: `Bearer ${token}` },
		});
		return authenticate(request, cluster.map((entry) => ({ ...entry, keys })));
	};
	expect(await as("node-metrics:node-metrics")).toBe("rawkode-cloud");
	expect(await as("tartan:tartan-collector")).toBe("tartan");
	expect(await as("node-metrics:default")).toBeUndefined();
});

test("each node keeps its own rows", async () => {
	const now = Date.now();
	const node = (name: string) => ({
		resource: {
			attributes: [
				{ key: "service.name", value: { stringValue: "rawkode-cloud-node" } },
				{ key: "service.instance.id", value: { stringValue: name } },
			],
		},
		scopeMetrics: [
			{
				metrics: [
					{
						name: "k8s.node.network.io",
						unit: "By",
						sum: {
							aggregationTemporality: 1,
							dataPoints: [
								{
									timeUnixNano: `${now}000000`,
									asInt: "42",
									attributes: [
										{ key: "interface", value: { stringValue: "enp5s0" } },
										{ key: "direction", value: { stringValue: "receive" } },
									],
								},
							],
						},
					},
				],
			},
		],
	});
	const { rows } = await metricRows(
		{ resourceMetrics: [node("rawkode-cloud-control-plane-01"), node("rawkode-cloud-control-plane-02")] },
		"rawkode-cloud",
		now,
	);
	expect(rows.map((row) => row.instance)).toEqual(["rawkode-cloud-control-plane-01", "rawkode-cloud-control-plane-02"]);
	expect(rows[0]!.attributes).toBe('{"direction":"receive","interface":"enp5s0"}');
	expect(new Set(rows.map((row) => row.point_id)).size).toBe(2);
});
