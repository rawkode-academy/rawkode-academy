## Open decisions

Each has a suggested answer, and the rest of this change is written as if it were accepted.

| Question | Suggested | Why |
| --- | --- | --- |
| 1. Who uses it? | David only | OpenClaw doesn't keep its users apart. Its own documentation asks for one per person, or per team that trusts each other with everything in it. |
| 2. Which account pays for the model? | David's ChatGPT subscription, with "Sign in with ChatGPT" (decided 27 December 2026) | No separate bill. OpenAI offers this sign-in for other apps. OpenClaw gets its own weekly limit in ChatGPT's settings and can be disconnected there without touching anything else. |
| 3. Can it run commands? | Not yet | Next to OpenClaw's own process, a command could read the ChatGPT sign-in and every conversation. They belong in a second pod that holds no secrets, which OpenClaw supports over SSH. That comes as its own change once this runs. |
| 4. Which chat app? | None at first, then Telegram | The website is enough to prove the rest. Telegram is next because it is part of OpenClaw's image and needs no address open to the internet. |
| 5. May it read any website? | Yes, over HTTPS | It is of little use otherwise. The price is that a page can try to trick it, and that it could send what it knows anywhere. So it is given nothing that must stay secret, except its ChatGPT sign-in. |
| 6. Which releases does it follow? | `extended-stable`, by hand | Stable releases come almost daily. `extended-stable` stays on an earlier month and still gets security fixes. |

## Today

Checked on 27 December 2026.

| What | State |
| --- | --- |
| Warpgate | Live at `rawkode.cloud` with Academy sign-in. Hubble is its only app |
| OpenClaw | 2026.12.22 is the newest stable release, 2026.11.35 the newest `extended-stable` |
| Its security record | [More than 700 published advisories](https://github.com/openclaw/openclaw/security/advisories). The newest is from 19 November, rated high: a restricted agent could skip an approval by delegating. Early in 2026 a crafted link could take over an installation, and hundreds of add-ons in its public catalogue were malicious |
| Storage | Volumes stay on one node and have no copies |

That record is why OpenClaw's own checks are never the only thing in the way here. Warpgate stands in front of it and the network policy around it, and neither depends on OpenClaw working correctly.

## Tried

On one machine with the Warpgate version the cluster runs (0.32.0) and OpenClaw 2026.11.35:

| Who | Page | Tools | Live connection |
| --- | --- | --- | --- |
| Not signed in | Refused by Warpgate | not tried | not tried |
| Warpgate role `openclaw`, on OpenClaw's list | Opens | Work | Works, as administrator |
| Warpgate role `openclaw`, not on the list | The empty page opens | Refused, also with a forged name header | Refused |
| Warpgate role `operator` only | Refused by Warpgate | Refused | Refused |

Warpgate used passwords in place of Academy, whose sign-in is live already. OpenClaw accepts the settings below, the ChatGPT ones included, and its own audit has two remarks about them: that it trusts a proxy, and that it approves new browsers by the name the proxy sends. Both are intended.

## Decisions

### D1 Warpgate signs people in, OpenClaw takes its word
OpenClaw's `trusted-proxy` mode reads the person's name from a header. Warpgate puts it in `x-warpgate-username` on every request and removes any such header a visitor sends. There is no new client in Academy: Warpgate's is enough.

oauth2-proxy with a client of its own was the alternative. It would be a second sign-in to run and update, and names under `rawkode.cloud` are only for apps behind Warpgate.

- OpenClaw has no password and no token, so there is no second way in.
- It accepts the header only from addresses of pods. The network policy makes Warpgate the only pod that can connect.
- Its list of people has one name, David's in Warpgate. Warpgate ties that name to his Academy ID, so a changed email address makes no difference.

### D2 A role of its own
A new role `openclaw` for Warpgate in Academy opens it. `operator` doesn't, and neither does `admin` by itself: people who may look at Hubble shouldn't end up in someone's assistant. A Warpgate administrator could still give themselves the role, which is why OpenClaw keeps its own list as well.

### D3 What it may do
Allowed: chat, search and read web pages, its memory and files in its own workspace, and schedules.

Turned off: commands, the browser, access outside its workspace, paired devices, and every tool with which it could change its own settings or install something. Only a few named add-ons from the image are allowed, and nothing from the public catalogue.

Model requests run in OpenClaw's own engine, which is set explicitly. With an OpenAI account OpenClaw may otherwise pick the Codex engine, which has tools of its own for running commands. The Codex add-on is not on the list.

The settings are a file in the platform bundle, copied into place at each start. A change made on the website lasts until the next start.

### D4 What it may reach

| Reach | Allowed |
| --- | --- |
| From Warpgate, to its port | Yes. Nothing else can connect |
| DNS | Yes |
| Public addresses, port 443 | Yes |
| Other pods and services, such as Tartan's engines | No |
| The Kubernetes API, the servers, their private network and NetBird | No |
| Scaleway's metadata address | No |
| `code.rawkode.dev` and `rawkode.cloud` | No. They answer on the servers' own addresses |

The pod gets no Kubernetes token, no extra privileges and a read-only system. It has a memory limit and a lower priority than everything else, so Tartan wins when memory runs short.

**What a tricked assistant could still do:** read its own conversations and memory, use up its weekly share of the subscription, and send what it knows to a website. A flaw in the Linux kernel could let it out of its container, onto a server that also runs Tartan. Only a machine of its own would rule that out, and that isn't worth it while it can't run commands.

### D5 Secrets
A folder `/projects/rawkode-cloud/openclaw` in Infisical, which the cluster reads with an identity that can read nothing else, as for Warpgate. The apply makes the bucket's credentials and the key that encrypts the copies. Nobody has to make a secret by hand.

OpenClaw's own process gets none of them. The bucket's credentials go to the container that makes the copies.

The ChatGPT sign-in is different: OpenAI renews it all the time, so OpenClaw keeps it in its own database, without further encryption. It is in the encrypted copies too. It allows model use and basic identity, not reading David's ChatGPT conversations.

### D6 Its data
OpenClaw keeps several SQLite databases and files in one folder, which goes on a `local-path` volume. Litestream alone, as for Warpgate, would miss the files.

A second container runs OpenClaw's own backup every hour. It takes a consistent copy while OpenClaw runs, encrypts it and sends it to a private R2 bucket. The newest copy of each of the last 14 days and 8 weeks is kept. The bucket is only for this.

- One copy of OpenClaw runs at a time, as a StatefulSet.
- After a restore David may have to connect ChatGPT again, because an older sign-in can have been replaced since.
- Memory is searched by words, not by meaning. That would need an API key, which the subscription doesn't include.
- `local-path` doesn't enforce the size of a volume, and its disk also holds Tartan's local data. Without commands OpenClaw can't fill it quickly. A command pod must not get such a volume.
- Plakar can take over the second copy, outside Cloudflare, once it runs.

### D7 Updates
The image is pinned by digest. The weekly review compares it with `extended-stable` and the advisories, and an update is a pull request and a bundle release. OpenClaw doesn't update itself or look for updates. A copy is made before each update, because an older version may not read newer data.

## Rollout

1. **Merge the bucket, secrets and DNS.** DNS applies itself. David applies the rest (step 1).
2. **Merge the Academy role.** It deploys itself. David gives it to himself (step 2).
3. **Try the whole thing on a local cluster with Cilium**, network policy and restore included.
4. **Merge and release the bundle** (step 3). David signs in and connects ChatGPT (steps 4 and 5).

### Steps only David can do

The exact commands come with each pull request.

| Step | What | Undo |
| --- | --- | --- |
| 1. Apply the infrastructure | `cuenv i apply` in `infrastructure/openclaw`. It shows its plan first and must only create things | Delete what it made. The bucket is kept |
| 2. Give himself the role | `openclaw` for Warpgate, on Academy's access page | Remove the role |
| 3. Release the bundle | `kubectl apply` of the new digest | Apply the digest before |
| 4. Sign in | At `https://openclaw.rawkode.cloud` | |
| 5. Connect ChatGPT | At his computer: one command in the pod and one that forwards its port, then approve in the browser. Set the weekly limit in [ChatGPT's settings](https://chatgpt.com/settings/usage) | Disconnect it in ChatGPT's settings |

## The way back

| Problem | Way back |
| --- | --- |
| It misbehaves | Set it to zero copies. Its data stays. Disconnect it in ChatGPT's settings to be sure |
| The release breaks something | Apply the previous digest. Because that also deletes OpenClaw's volume, make a copy first |
| An update damages the data | Restore the copy from before it, with the version from then |
| Its server is lost | Remove the old pod and volume, restore the newest copy on another server, start it |
| It may have been tricked | Zero copies, disconnect it in ChatGPT's settings, then read Hubble's and Warpgate's logs |

## Limits

- **The subscription is shared.** What OpenClaw uses comes out of the same allowance as David's own ChatGPT use, up to its weekly limit. OpenClaw doesn't show how much is left. ChatGPT's settings do.
- **OpenAI can change the terms** of this sign-in. An API key is the fallback, and needs only a change of settings.
- **Up to an hour of changes** is lost with a server. Restoring is by hand.
- **Removing the role** works at the next sign-in, at most 10 hours later. A Warpgate admin can end a session at once.
- **Warpgate and Academy must be up** to open it. Schedules keep running without them.
- **Not tried yet:** the network policy, the copy to R2 and its restore, OpenClaw on a read-only system in the cluster, the ChatGPT sign-in, and Warpgate's session menu on OpenClaw's page, which OpenClaw's own page rules may block.
