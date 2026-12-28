## Open decisions

Two answers in David's review raised a question each. The rest of this change is written as if the suggestions were accepted.

| Question | Suggested | Why |
| --- | --- | --- |
| A. Where do commands run? | In a second pod on our cluster, over SSH. Not at Boat for now | OpenClaw supports a pod directly and it costs nothing more. OpenClaw's connection for Boat can't run the commands of a chat ([D8](#d8-where-commands-run)). |
| B. How long does a sign-in to Warpgate last? | 7 days instead of 10 hours | The Android app would otherwise ask for the whole sign-in, GitHub included, about once a day. The price: it counts for Hubble too, and taking a role away works only at the next sign-in, unless an admin also ends the session ([D9](#d9-the-android-app)). |

## Decided

By David on 27 December 2026.

| Question | Answer | Why |
| --- | --- | --- |
| 1. Who uses it? | David only | OpenClaw doesn't keep its users apart. Its own documentation asks for one per person, or per team that trusts each other with everything in it. |
| 2. Which account pays for the model? | David's ChatGPT subscription, with "Sign in with ChatGPT" | No separate bill. OpenAI offers this sign-in for other apps. OpenClaw gets its own weekly limit in ChatGPT's settings and can be disconnected there without touching anything else. |
| 3. Can it run commands? | Yes, in separate pods or at Boat | Needed. Next to OpenClaw's own process, a command could read the ChatGPT sign-in and every conversation, so they never run there. |
| 4. Which chat app? | None. Only the web through Warpgate, or OpenClaw's Android app | |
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

Commands were tried with the same version, a second container reached over SSH, and a stand-in for the model that asks for exactly the command it is told to:

| Tried | Result |
| --- | --- |
| A command from the assistant for commands | Runs in the second container. It sees neither OpenClaw's files nor its environment |
| The same, asking to run next to OpenClaw instead | Refused |
| Reading OpenClaw's settings with the file tools | Refused, for both assistants |
| A command from the main assistant | Not possible, it has no such tool. It can hand the task to the other one, which works |
| The second container switched off for a chat | Commands fail. They don't move to OpenClaw's own container |
| An administrator allows commands next to OpenClaw for a chat, with full permission | **They run there.** See [D8](#d8-where-commands-run) |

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
Allowed: chat, search and read web pages, its memory and files in its own workspace, schedules, and commands in the second pod.

Turned off: commands anywhere else, the browser, access outside its workspace, the phone's camera and other functions, and every tool with which it could change its own settings or install something. Only a few named add-ons from the image are allowed, and nothing from the public catalogue.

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

The pod for commands follows the same table, with one difference: only OpenClaw can connect to it, on its SSH port, and that is the only pod OpenClaw can connect to.

Both pods get no Kubernetes token, no extra privileges and a read-only system. They have a memory limit and a lower priority than everything else, so Tartan wins when memory runs short.

**What a tricked assistant could still do:** read its own conversations and memory, use up its weekly share of the subscription, send what it knows to a website, and run programs in the second pod, which could attack other websites or mine coins within the pod's limits.

**The biggest risk that commands add:** a flaw in the Linux kernel could let a program out of the pod, onto a server that also runs Tartan. Reading web pages alone made that unlikely. With commands, a tricked assistant can run whatever it is given. Only a machine elsewhere rules it out, such as Boat. Kernel updates come with Talos releases, so those shouldn't wait.

### D5 Secrets
A folder `/projects/rawkode-cloud/openclaw` in Infisical, which the cluster reads with an identity that can read nothing else, as for Warpgate. The apply makes the bucket's credentials and the key that encrypts the copies. Nobody has to make a secret by hand.

OpenClaw's own process gets none of these. The bucket's credentials go to the container that makes the copies.

A pair of SSH keys joins it to the pod for commands. OpenClaw has the private one, which opens only that pod. That pod has the public one and its own host key, and no other secret. External Secrets makes both pairs in the cluster, and they are kept nowhere else.

The ChatGPT sign-in is different: OpenAI renews it all the time, so OpenClaw keeps it in its own database, without further encryption. It is in the encrypted copies too. It allows model use and basic identity, not reading David's ChatGPT conversations.

### D6 Its data
OpenClaw keeps several SQLite databases and files in one folder, which goes on a `local-path` volume. Litestream alone, as for Warpgate, would miss the files.

OpenClaw's own backup runs every hour and makes a consistent copy while OpenClaw runs. It only works inside OpenClaw's container, so a second container with the bucket's credentials encrypts the copy and sends it to a private R2 bucket. The newest copy of each of the last 14 days and 8 weeks is kept. The bucket is only for this.

- One copy of OpenClaw runs at a time, as a StatefulSet.
- After a restore David may have to connect ChatGPT again, because an older sign-in can have been replaced since.
- Memory is searched by words, not by meaning. That would need an API key, which the subscription doesn't include.
- `local-path` doesn't enforce the size of a volume, and its disk also holds Tartan's local data. OpenClaw itself can't fill it quickly. The pod for commands doesn't get such a volume, but temporary space with a limit of 10 GB. Kubernetes stops the pod when it uses more.
- Plakar can take over the second copy, outside Cloudflare, once it runs.

### D7 Updates
The image is pinned by digest. The weekly review compares it with `extended-stable` and the advisories, and an update is a pull request and a bundle release. OpenClaw doesn't update itself or look for updates. A copy is made before each update, because an older version may not read newer data.

### D8 Where commands run

| | A pod on our cluster | A machine at Boat |
| --- | --- | --- |
| Works with a chat in OpenClaw | Yes, over SSH, tried | Only as an ordinary SSH machine that we keep alive ourselves. OpenClaw's own connection for Boat says it can't run a chat's commands. It is for separate coding tasks |
| If a program breaks out | It is on a server that runs Tartan | It is on a machine at Boat with nothing of ours |
| Cost | None | About $0.04 an hour while it runs, for 4 CPUs and 8 GB, within the plan's credit |
| Keeping it going | Kubernetes restarts it | The address and host key change after a pause, and Boat stops it after a time |
| For its separate coding tasks | | The machine must connect back to OpenClaw, so part of OpenClaw would have to be open to the internet without Warpgate |

**A pod, for now.** It is the only one of the two that OpenClaw supports for what is asked, and it keeps Warpgate as the only door. If OpenClaw learns to run a chat's commands at Boat, moving there changes one setting and removes the biggest risk above. Coding tasks in repositories are planned separately, [started by Tartan at Boat](https://code.rawkode.dev/tartan/monorepo/-/x/pulls.tartan.rawkode.academy/36).

How it works:

- **Two assistants.** The main one talks, remembers and plans, and has no tool for commands. It hands a task that needs them to a second one, whose commands and files are all in the second pod. With only one, its memory would live in the pod that holds nothing worth keeping. David can also talk to the second one directly.
- **The second pod** has a small image of ours with a shell, Git, Python, Node.js and common tools. It isn't root, so it can install packages for itself, but not system packages. Those are a change of the image.
- **It is a workbench, not a store.** Its files stay until the pod is replaced, at a release or when it moves. There are no copies. What is worth keeping goes into the chat or the main assistant's workspace.
- **OpenClaw can't fall back** to running a command next to itself: the setting names the second pod as the only place, and a policy denies the other. Its own terminal in the browser, on by default, opens a shell there, so it is off.
- **One way around is left, and only for David:** signed in as administrator, they can allow commands next to OpenClaw for one chat, with full permission. OpenClaw has no setting that forbids it. No assistant can do this, because none has a tool for its settings. The README will say not to.

### D9 The Android app

It can sign in through Warpgate, according to its source and documentation. In the app: **Settings → Gateway → Manual Gateway** with `https://openclaw.rawkode.cloud`, then **Proxy authentication → Browser sign-in**. The app opens Warpgate's page inside itself, David signs in with Rawkode Academy ID, and the app keeps that sign-in for its own connection. OpenClaw then sees the same name as on the web. Warpgate needs no exception.

- **How often:** Warpgate's sign-in lasts 10 hours, and it is one setting for all its apps. Each new one in the app starts without any earlier sign-in, so GitHub asks again too. Hence question B.
- **A passkey may not work** on GitHub's page inside the app. A password with a code does.
- **The app asks for a second approval** to use the phone's camera, notifications and other functions. It stays pending. Chat works without it.
- **If it doesn't work**, the website does, also from the phone's home screen. Nothing else in this change depends on the app.
- **Not tried on a phone.** The version in the Play Store is from 15 December 2026, and its notes don't say whether it has this sign-in. It is rated 2.5 of 5, mostly for unreliable connections.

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
| 4. Sign in | At `https://openclaw.rawkode.cloud`, then in the Android app | Forget the gateway in the app |
| 5. Connect ChatGPT | At his computer: one command in the pod and one that forwards its port, then approve in the browser. Set the weekly limit in [ChatGPT's settings](https://chatgpt.com/settings/usage) | Disconnect it in ChatGPT's settings |

## The way back

| Problem | Way back |
| --- | --- |
| It misbehaves | Set both pods to zero copies. Its data stays. Disconnect it in ChatGPT's settings to be sure |
| The release breaks something | Apply the previous digest. Because that also deletes OpenClaw's volume, make a copy first |
| An update damages the data | Restore the copy from before it, with the version from then |
| Its server is lost | Remove the old pod and volume, restore the newest copy on another server, start it |
| It may have been tricked | Zero copies, disconnect it in ChatGPT's settings, then read Hubble's and Warpgate's logs |

## Limits

- **The subscription is shared.** What OpenClaw uses comes out of the same allowance as David's own ChatGPT use, up to its weekly limit. OpenClaw doesn't show how much is left. ChatGPT's settings do.
- **OpenAI can change the terms** of this sign-in. An API key is the fallback, and needs only a change of settings.
- **Up to an hour of changes** is lost with a server. Restoring is by hand.
- **Removing the role** works at the next sign-in, at most 7 days later (question B). A Warpgate admin can end a session at once.
- **Commands can't reach Tartan**, so they can't clone from `code.rawkode.dev`. Public repositories elsewhere work over HTTPS.
- **Warpgate and Academy must be up** to open it. Schedules keep running without them.
- **Not tried yet:** the Android app, the network policy, the copy to R2 and its restore, OpenClaw on a read-only system in the cluster, the ChatGPT sign-in, and Warpgate's session menu on OpenClaw's page, which OpenClaw's own page rules may block.
