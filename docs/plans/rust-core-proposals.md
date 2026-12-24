# What the new Deckhand would lose without anyone having planned it

**Nothing is open.** One loss was found, and your answer below prevents it. Everything today's Deckhand can do either stays, or changes in a way the plan already describes.

This covers what can be read in the source, tests and docs of today's Deckhand: all of v0.32.0, and what changed up to v0.32.3. What its new window added, such as branches, history and replacing text in a whole project, is on the list too, and stays. Each part of the work is read again by a second person before it starts, and anything they find missing is added here.

## 1. Agents that aren't allowed to run commands

Today an agent whose shell you turned off can still use Deckhand, because Deckhand gives it tools of its own. An example is a Copilot tab started with `--deny-tool shell`.

The plan turned most of these tools into commands, typed in a shell. Without a change, an agent without a shell could no longer:

- read Deckhand's state or your notifications
- open, read or use web pages and apps in tabs, show you a file, or read your comments on them
- search or write memory, where it can today
- find other agents, read its messages again, or take back a question it asked
- leave you a question without waiting for the answer, or be told when another session finishes
- in Pi: use the tools for skills and instructions, or give Deckhand any other command (`desk_run`)

It keeps the nine built-in tools. It can still ask you something and wait, start, message, answer and stop agents, check how one is doing and collect its result, and take a picture of a page or an app.

**Who notices:** only you, if you turned the shell off yourself, for an agent or for a helper you made. Deckhand never does that on its own. The helpers it comes with and its read-only jobs don't have these tools today either, so they lose nothing.

**Suggestion:** give such an agent two more tools, `deckhand_read` and `deckhand_run`, that run Deckhand's commands for it, except those that start a program.

**Your answer:** yes (2026-12-22). One thing follows from it: such an agent can use an app that is already open, but you have to open it.

---

Changes the plan makes on purpose aren't listed here. How many there are for each part of the work: `python3 scripts/check-parity.py --gate`.
