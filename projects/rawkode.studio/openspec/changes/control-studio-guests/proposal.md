## Why

A producer has little control over guests once a link is out. An invite shared by mistake can't be cancelled, a disruptive guest can be sent backstage but not out of the room, and telling one guest something means saying it to the whole room.

Nothing is built. Approving this also approves the suggested answers to the [open decisions](design.md#open-decisions), unless the review says otherwise.

## What Changes

- **See and cancel invites.** Managers get a list of a session's invites, who used each one, and a Cancel button.
- **Remove a guest.** One action takes them off air, puts them out of the room and keeps them out. A manager can let them back in.
- **Write to a guest privately.** A producer can message one guest or all guests, and a guest can answer. None of it reaches the programme.
- **Guests can reload after their invite expires.** Today someone who was already let in is refused if they reload the page after that. They will be able to come back until they are removed or the session ends.

## Capabilities

### New Capabilities
- `guest-removal`: removing a guest, keeping them out and letting them back in.
- `private-messages`: written messages between producers and guests.

### Modified Capabilities
- `contributor-room`: invites can be listed and cancelled, and cancelling or expiry no longer locks out people already let in.

## Not part of this

- Private voice. See the [first open decision](design.md#open-decisions).
- Removing hosts, producers or other managers.
- Banning someone from every session. Removal applies to one session.
- Separate permission levels for host and producer, a waiting room, and audience chat.

## Impact

- Changed: Studio's Worker, producer page, guest page and dashboard.
- One database migration, which only adds to what is there.
- RealtimeKit: Studio starts deleting participants, and private chat is switched on in the presets.
- Builds on the description of today's Studio in [pull request 256](https://code.rawkode.dev/rawkode-academy/monorepo/-/x/pulls.tartan.rawkode.academy/256), which has to be archived first.
- Merging this document does not deploy Studio. Merging the code will, because main deploys.
