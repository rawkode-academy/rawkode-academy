## Context

Studio already stores when an invite was cancelled and refuses cancelled invites, but nothing sets it. Sending a guest backstage works today and stays as it is.

The room is RealtimeKit. Two facts from its documentation shape this:

- Its tokens last 100 days by default, and kicking someone does not cancel theirs. [Deleting the participant](https://developers.cloudflare.com/realtime/realtimekit/faq/) cancels every token at once and also removes them from the room.
- Everyone in a room receives the same audio. Its way to talk apart is [breakout rooms](https://developers.cloudflare.com/realtime/realtimekit/humans/core/breakout-rooms/), which are in beta and move the person out of the main room.

## Open Decisions

| Question | Suggested | Why |
| --- | --- | --- |
| Is private talk written or spoken? | Written now, voice as its own change | Voice needs a second audio connection for each guest, and a guest on speakers would send the producer's voice into the show. |
| What happens to people who already used an invite when it is cancelled? | They stay, and can rejoin | Cancelling is about the link and removing is about the person, so tidying up links never throws out a guest mid-show. |
| How long does a removal last? | Until a manager lets them back in | Otherwise a removed guest could reload the page and return. |

## Decisions

### Delete the participant instead of kicking them
A kicked guest still holds a working token. Studio deletes the RealtimeKit participant, and its own record of the removal stops it from issuing a new one.

### Record the removal first
Studio saves the removal, takes the guest off air, then deletes them at RealtimeKit. If RealtimeKit fails, the guest is already off air and can't get a new token, and the producer sees that they may still be in the room.

### Check again after issuing a token
A guest can ask for a token at the moment they are removed. Studio checks for a removal once more after RealtimeKit answers, and deletes the participant instead of handing over the token.

### Remove by Academy account
A removal belongs to the person's account and the session, not to the link. It therefore also covers guests listed on the video, who need no invite. Someone with a second account and a link that still has room could return, so removing a guest offers to cancel the link they used.

### Send messages through RealtimeKit's private chat
The installed SDK can already send a message to chosen people, so no new service is needed. Studio keeps no copy.

## Risks

- **Guest presets are shared by the app.** Allowing guests to answer may also let them write to each other. If the presets can't prevent that, guests only receive.
- **What a deleted guest sees is untested.** The documentation describes the screen for a kicked guest only. The rehearsal checks both this and how fast they leave.
- **A message can still be seen.** It shows on the guest's page, so a guest sharing that window would show it on air.
