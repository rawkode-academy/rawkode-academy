# Dern security policy

Dern is a prototype. It has not had an external audit, so do not store
high-value production secrets in it yet. We still want to hear about every
weakness, however small.

## Reporting a vulnerability

Report privately, and never in a public issue, pull request or discussion.

- **Preferred:** open a private advisory on GitHub at
  <https://github.com/rawkode-academy/rawkode-academy/security/advisories/new>
  and start the title with `dern:`.
- **Or email** team@rawkode.academy with `Dern security` in the subject.

Please include:

- what an attacker can do, and what they need first (a malicious PDS, a vault
  member, a web page, local access and so on; see
  [THREAT_MODEL.md](THREAT_MODEL.md));
- the commit or release you tested;
- steps or a test that reproduces it.

## What happens next

| Step | Target |
| --- | --- |
| We confirm we have your report | 3 working days |
| We tell you whether we accept it and how severe we think it is | 10 working days |
| A fix lands for a critical or high issue | 30 days |
| A fix lands for a medium or low issue | 90 days |

We will keep you told about progress, agree a disclosure date with you, and
credit you in the advisory unless you ask us not to. If a fix takes longer,
we will say why.

## Scope

In scope: everything under `projects/dern` in this repository. That covers
the Rust crates, the CLI and agent, the browser extension, the desktop, Android
and iOS apps, the lexicons, the release workflows and the published
`academy.rawkode.dern` app.

Out of scope:

- issues in atproto itself or in a PDS you do not run for Dern (report those
  upstream; we still want to know if Dern relies on the broken behaviour);
- the known limits listed in [THREAT_MODEL.md](THREAT_MODEL.md#accepted-risks);
- attacks that need an unlocked device the attacker already controls;
- denial of service by a PDS, which can always refuse to serve records.

## Safe harbour

We will not pursue anyone who researches in good faith: who tests only
against accounts, vaults and devices they own or have permission to use,
avoids harming other people's data, and gives us reasonable time to fix an
issue before disclosing it.

## Bug bounty

There is no paid bounty yet. We plan one once the external audit
([rawkode/dern#29](https://github.com/rawkode/dern/issues/29)) is complete.
