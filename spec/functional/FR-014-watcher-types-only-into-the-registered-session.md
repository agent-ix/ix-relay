---
id: FR-014
title: "The watcher submits input only to the registered, ready session"
type: FR
relationships:
  - target: "ix://agent-ix/ix-relay/US-002"
    type: "implements"
---
# FR-014: The watcher submits input only to the registered, ready session

## Description

For a lead on the terminal route of
[FR-044](./FR-044-watcher-delivers-through-claude-codes-inbox-socket.md) (another
harness, a Claude Code session with no inbox socket, or `delivery = "herdr"`), the
watcher shall type queued messages into a lead's pane only if herdr reports that the
pane's live session id equals the session id the lead registered, the lead is idle,
done, or working in a harness whose transport accepts native mid-turn input, and
herdr's state-change sequence number and status are unchanged between two reads taken
immediately before the pop. A Claude Code session that has an inbox socket is never
on the terminal route.

## Behavior

- If either the registered or the live session id is absent, or they differ,
  then the watcher shall neither pop nor type.
- If a registration is stale, then the watcher shall log it on the first tick of
  each stale episode only.
- While the lead is working in Codex or Claude Code on the terminal route, the
  watcher shall submit ordinary native input without interrupt keys. These
  harnesses consume the input at a tool boundary before the turn ends.
- While a lead of any other harness is working, or any lead's status is unknown,
  the watcher shall not pop or type.
- While the lead is blocked on an approval or question dialog, the watcher shall
  not pop or type, and shall notify the operator once per blocked episode.
- If the pane has no agent, or herdr's status call fails, then the watcher shall
  not pop or type.
- If the state-change sequence number changed between the two reads, then the
  watcher shall not pop or type.
- The watcher shall skip leads with an empty inbox without calling herdr.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-014-AC-1 | For a lead on the terminal route, for every combination of registered session id, live session id, status, both sequence numbers and herdr call outcomes, the watcher calls herdr's prompt only when both session ids are present and equal, the status is idle, done, or working with native mid-turn input supported, and both status and sequence number are unchanged. | Test |
| FR-014-AC-2 | Given a mismatched session id on two consecutive ticks, the stale registration is logged on the first tick only and the inbox is unchanged after both. | Test |
| FR-014-AC-3 | Given a lead blocked on a dialog for three ticks, exactly one notification is raised and the inbox is unchanged. | Test |
| FR-014-AC-4 | Given a lead with an empty inbox, a tick makes no herdr status call for it. | Test |
| FR-014-AC-5 | Given a working Codex or Claude Code lead on the terminal route with matching session ids and unchanged state, the watcher submits a batch once through ordinary native input, with no interrupt key. Unknown harnesses remain idle-only; blocked dialogs and changed sessions or state prevent popping. Submission remains transport evidence, not confirmed consumption. | Test |

## Dependencies

- **Upstream**: [US-002](../usecase/US-002-receive-messages-without-losing-the-turn.md)
- Delivered by AGE-2013.
- Constrained by [NFR-003](../non-functional/NFR-003-watcher-keeps-running.md).
