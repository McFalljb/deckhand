// A Pi in print mode, for link.test.ts: one prompt, one turn, and it ends. Nobody tells it to exit: nothing of ours may hold it.

import "../subagent-env.ts";
import { agentAt, ready, StandInPi } from "./core.ts";

const agent = agentAt(process.argv[2]), pi = new StandInPi(), deckhand = ready(agent, pi);
void deckhand.report([{ fact: "turn_began", prompt: "one prompt" } as never]);
void deckhand.report([{ fact: "turn_ended", result: "finished" } as never]);
console.log(process.argv[3] ?? ((await agent.ends()) ? "told" : "not told"));
