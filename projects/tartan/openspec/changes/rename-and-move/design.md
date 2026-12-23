## Context

Actors are keyed by immutable ids, and the Git host names a repository by its location, which holds the id. Paths are copies: each group stores its children's slugs, and each node, installation, token, placement and notification stores a path. A rename therefore changes copies in several actors, which no single transaction covers.

## Goals / Non-Goals

**Goals:** move any node to any free address, and back; lose nothing when the forge stops part way; never have two nodes at one address.

**Non-Goals:** redirects; declaring the tree in CUE; moving a node to another pool or Git location.

## Decisions

### The forge actor runs one move at a time

It stores the move with its plan and how many steps are done, and a schedule carries it on after a wait, an error or a restart. Every step may be repeated. A move that has begun to change addresses is finished, never rolled back, because each step forward is simpler to repeat than to undo. Several moves at once would have to be checked against each other for no gain on a tree that changes rarely.

### Steps

1. Reserve the new slug in the deepest group that exists on the way. Only the move may create or attach a child there.
2. Hold the builds of every repository that moves and wait for those that run. A build in progress would report and push images under the old address. The move can be cancelled here.
3. Detach the node from its old parent.
4. Delete the groups whose address the node takes (below).
5. Create the missing groups and attach the node.
6. Tell the node and everything below it their addresses.
7. Move tokens, then placements.
8. Release the builds and the slug.

### A node can take the address of the group it is in

`academy` to `academy/monorepo` needs the old address for a group, and the way back needs the group to go. So when a node moves to the address of a group it is in, and nothing but the node is in that group, the group is deleted. It is closed when the move starts, as for a deletion, so nothing is created in it meanwhile. In every other case the group that is left stays, also when it is empty.

### Counts

The old parent forgets the child's count and remembers that the child left, because a late report from the child would otherwise count again. A node that moves back is no longer remembered as gone.

### Who

A forge owner with a browser session. Agents hold tokens and MCP grants, and a changed address breaks clones for everybody.

## Risks / Trade-offs

- The old address stops working at once → the dialog says so, and old addresses are recorded for redirects later.
- Between detaching and attaching, which takes milliseconds, the node is at no address → a request then answers 404. A crash there is resumed when the forge actor starts again.
- Other gateway replicas remember a path for up to 30 seconds → the same as after a deletion.
