/**
 * How far an agent reaches, and what it hands on (docs/plans/rust-core-rewrite.md §3.13). It is `Reach::carried_to` of
 * `crates/deckhand-protocol/src/policy.rs`, held to every case of it: how far `decide` lets the agent go that another one starts.
 */

import { load, prover } from './prover.mjs';

/** The reach that an agent with `reach` hands on to one that works at `place`, as seen from itself. */
export function carried(p, on, reach, place, off = '') {
  const { If, Int } = p;
  const linked = Int.val(on('reach', 'linked_projects'));
  const paired = Int.val(on('reach', 'paired_machines'));
  // Links are between two projects, and pairings between two machines: neither is handed on.
  const overLink = off === 'links' ? reach : If(reach.eq(linked), Int.val(on('reach', 'same_project')), reach);
  const overPairing = off === 'pairings' ? reach : Int.val(on('reach', 'all_local'));
  return { may: place.le(reach), to: If(place.eq(paired), overPairing, If(place.eq(linked), overLink, reach)) };
}

/** What a child gets of its parent's reach, where nothing else limits it: of the file, the rows that say so. */
export const handedOn = ({ scales, reach }) => ({ scales, reach: reach.filter((it) => it.there === 'paired_machines' && it.asked === null) });

export async function scope(table = handedOn(load('caps'))) {
  const p = await prover('scope');
  const { And, Or, Not, If, Int, Bool, Implies } = p;
  const on = p.on(table.scales);
  const some = p.some(table.scales);

  await p.agrees('the model hands on what the program does', table.reach.map(({ parent, place, child }) => {
    const it = carried(p, on, Int.val(on('reach', parent)), Int.val(on('reach', place)));
    return child === null ? [it.may, false] : [And(it.may, it.to.eq(on('reach', child))), true];
  }));
  if (new Set(table.reach.map(({ parent, place }) => `${parent} ${place}`)).size !== table.scales.reach.length ** 2) throw new Error('scope: not every case is an example');

  // Any number of machines, projects and sessions: only the parent, the child and one thing matter at a time.
  const who = ['parent', 'child', 'thing'].map((name) => ({ name, session: Int.const(`${name}_session`), project: Int.const(`${name}_project`), machine: Int.const(`${name}_machine`) }));
  const linked = (a, b) => Bool.const(`linked_${[a.name, b.name].sort().join('_')}`);
  const pairs = who.flatMap((a, i) => who.slice(i + 1).map((b) => [a, b]));
  const same = (a, b, key) => a[key].eq(b[key]);
  const world = And(...pairs.map(([a, b]) => And(
    Implies(same(a, b, 'session'), same(a, b, 'project')), Implies(same(a, b, 'project'), same(a, b, 'machine')),
    Implies(linked(a, b), And(same(a, b, 'machine'), Not(same(a, b, 'project')))),
  )), ...pairs.flatMap(([a, b]) => who.filter((c) => c !== a && c !== b).map((c) => Implies(same(a, b, 'project'), linked(a, c).eq(linked(b, c))))));
  const reaches = (from, reach, to) => {
    const is = (word) => reach.eq(on('reach', word));
    return Or(same(from, to, 'session'), And(is('same_project'), same(from, to, 'project')), And(is('linked_projects'), Or(same(from, to, 'project'), linked(from, to))), And(is('all_local'), same(from, to, 'machine')), is('paired_machines'));
  };
  const [parent, child, thing] = who;
  const [reach, reachBounds] = some('reach', 'reach');
  const [place, placeBounds] = some('reach', 'place');
  const there = And(world, reachBounds, placeBounds, reaches(parent, place, child));
  const beyond = (off) => {
    const it = carried(p, on, reach, place, off);
    return And(it.may, reaches(child, it.to, thing), Not(reaches(parent, reach, thing)));
  };
  await p.never('a child reaches nothing that its parent does not', there, beyond());
  await p.caught('a child reaches nothing more, if links were handed on', there, beyond('links'));
  // (whoever reaches paired machines has reached everything. What must not happen is a third machine)
  const third = (off) => And(place.eq(on('reach', 'paired_machines')), carried(p, on, reach, place, off).may, reaches(child, carried(p, on, reach, place, off).to, thing), Not(same(child, thing, 'machine')));
  await p.never('an agent on another machine goes no farther from there', there, third());
  await p.caught('an agent on another machine goes no farther, if pairings were handed on', there, third('pairings'));
  await p.sometimes('a child reaches another project by its own place', there, carried(p, on, reach, place).may, reaches(child, carried(p, on, reach, place).to, thing), Not(same(child, thing, 'project')));
  const [wider, widerBounds] = some('reach', 'wider');
  await p.never('a wider reach reaches at least as much', world, reachBounds, widerBounds, reach.le(wider), reaches(parent, reach, thing), Not(reaches(parent, wider, thing)));
  return p.done;
}
