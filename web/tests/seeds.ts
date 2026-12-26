// How a random test of the documents runs: with three seeds of its own, so that each run of the suite says the same, and with
// each of WEB_SEEDS ("101,202") WEB_RUNS times as long, or four: one seed proves no more than that seed.

const more = (process.env.WEB_SEEDS ?? "").split(",").filter(Boolean).map(Number);
const times = Number(process.env.WEB_RUNS ?? 4);
export const seeded = (numRuns: number): { seed: number; numRuns: number }[] =>
  [...[1, 2, 3].map((seed) => ({ seed, numRuns: Math.ceil(numRuns / 3) })), ...more.map((seed) => ({ seed, numRuns: times * numRuns }))];
