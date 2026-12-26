## 1. Invites

- [x] 1.1 List a session's invites with their state and who used them, for managers only
- [x] 1.2 Cancel an invite, from the dashboard and the producer page
- [x] 1.3 Let people already let in rejoin after cancelling or expiry
- [x] 1.4 Tests: cancelling during a redemption, a cancelled link, rejoining, a guest calling the API

## 2. Removing a guest

- [x] 2.1 Migration for removals, by session and account
- [x] 2.2 Remove: save, take off air, delete at RealtimeKit; show and retry a failed deletion
- [x] 2.3 Refuse tokens to removed guests, and check again after issuing one
- [x] 2.4 Let back in, and offer to cancel the invite that was used
- [x] 2.5 Guest page after a removal, with their local recording still there to download
- [x] 2.6 Tests: invited and listed guests, two open tabs, RealtimeKit failing, a token requested during a removal, managers can't be removed

## 3. Private messages

- [ ] 3.1 Try private chat with the guest and producer presets, and settle whether guests can answer without writing to each other
- [ ] 3.2 Messages on the producer and guest pages, with a clear failure when the guest isn't in the room
- [ ] 3.3 Tests: other guests don't get the message, and it is in neither the programme nor the recording

## 4. Prove it

- [ ] 4.1 Rehearse in a test session with two guests: remove one while on air, reload, use the old link, let them back in, message each
- [ ] 4.2 Update `README.md` and `docs/platform-capabilities.md`
- [ ] 4.3 Run `cuenv task check` and `cuenv task test`
