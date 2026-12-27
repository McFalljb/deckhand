//! Tokens and money, by day and by whom.

use std::collections::{BTreeMap, BTreeSet};

use proptest::prelude::*;

use super::*;
use crate::usage::sums::{Run, Sums, Turn, sums};

const DAY: i64 = 24 * 60 * 60 * 1000;
const HOUR: i64 = DAY / 24;
/// Today began.
const MIDNIGHT: i64 = 100 * DAY;
const NOW: i64 = MIDNIGHT + 12 * HOUR;

type Chat = (Vec<Turn>, Option<String>, u64);

fn turn(at: i64, provider: &str, model: &str, tokens: u64, usd: f64) -> Turn {
    Turn { at, provider: provider.into(), model: model.into(), tokens, usd }
}
fn all(runs: &[Chat]) -> Sums {
    sums(runs.iter().map(|(turns, role, took)| Run { turns, role: role.as_deref(), took: *took }), Wall::at(NOW), Wall::at(MIDNIGHT))
}
fn role(name: &str) -> Option<String> {
    Some(name.into())
}

/// Today begins at midnight. The other two go back so many days from now, and not from a midnight.
#[test]
fn a_turn_is_in_each_period_that_it_is_in() {
    let used = |at: i64| all(&[(vec![turn(at, "openai", "m", 1, 0.0)], None, 0)]).providers.first().map(|it| it.used.each_ref().map(|sum| sum.turns.get()));
    for (at, expected) in [
        (NOW, Some([1, 1, 1])),
        (MIDNIGHT, Some([1, 1, 1])),
        (MIDNIGHT - 1, Some([0, 1, 1])),
        (NOW - 7 * DAY, Some([0, 1, 1])),
        (NOW - 7 * DAY - 1, Some([0, 0, 1])),
        (NOW - 30 * DAY, Some([0, 0, 1])),
        (NOW - 30 * DAY - 1, None),
    ] {
        assert_eq!(used(at), expected, "{} hours ago", (NOW - at) as f64 / HOUR as f64);
    }
}

/// One file is one run, in each period in which something of it is. What took no time isn't in the average.
#[test]
fn a_file_is_one_run_however_many_turns_it_has() {
    let turns = || vec![turn(NOW, "openai", "m", 10, 0.5), turn(NOW - HOUR, "openai", "m", 10, 0.5), turn(NOW - 2 * DAY, "openai", "m", 10, 0.5)];
    let old = vec![turn(NOW - 20 * DAY, "openai", "m", 10, 0.5)];
    let it = all(&[(turns(), role("worker"), 4000), (old, role("worker"), 0), (vec![], role("worker"), 9000), (turns(), None, 77_000)]);
    let sum = |runs: u32, tokens: u32, usd: f64| json!({ "runs": runs, "tokens": tokens, "usd": usd });
    assert_eq!(
        serde_json::to_value(&it.roles).unwrap(),
        json!([
            { "today": sum(1, 20, 1.0), "week": sum(1, 30, 1.5), "month": sum(1, 30, 1.5) },
            { "role": "worker", "average_ms": 4000, "today": sum(1, 20, 1.0), "week": sum(1, 30, 1.5), "month": sum(2, 40, 2.0) },
        ])
    );
}

/// Whatever there is too much of is in one `other`, with the one that is called that itself.
#[test]
fn too_many_roles_end_in_one_other() {
    let run = |name: &str, tokens: u64| (vec![turn(NOW, "openai", "m", tokens, 0.0)], role(name), 1000);
    let mut runs: Vec<_> = (0..20).map(|n| run(&format!("role-{n:02}"), 1000 - n)).collect();
    runs.push(run("other", 5000));
    let it = all(&runs);
    let names: Vec<_> = it.roles.iter().map(|it| it.role.as_ref().unwrap().to_string()).collect();
    assert_eq!(names, (0..15).map(|n| format!("role-{n:02}")).chain(["other".into()]).collect::<Vec<_>>());
    let other = it.roles.last().unwrap();
    assert_eq!((other.month.runs.get(), other.month.tokens.get()), (6, 5000 + (15..20).map(|n| 1000 - n).sum::<u64>()));
    // As long as there is room for all, it is one like the others.
    let few = all(&runs[16..]);
    assert_eq!((few.roles.len(), &few.roles[0].role), (5, &Some(line("other"))));
}

#[test]
fn antigravity_comes_first_though_it_has_no_price() {
    let one = |provider: &str, usd: f64| (vec![turn(NOW - DAY, provider, "m", 5, usd)], None, 0);
    let it = all(&[one("openai", 3.0), one("anthropic", 9.0), one("antigravity-work", 0.0), one("antigravity", 0.0)]);
    let names: Vec<_> = it.providers.iter().map(|it| it.name.to_string()).collect();
    assert_eq!(names, ["antigravity", "antigravity-work", "anthropic", "openai"]);
}

fn chats() -> impl Strategy<Value = Vec<Chat>> {
    let a_turn = (0..40 * 24_i64, 0..4_usize, 0..3_usize, 0..1_000_000_u64, 0..100_u32)
        .prop_map(|(hours, provider, model, tokens, quarters)| turn(NOW - hours * HOUR, &format!("p{provider}"), ["", "a", "b"][model], tokens, f64::from(quarters) / 4.0));
    let role = prop::option::of((0..30_usize).prop_map(|role| format!("r{role}")));
    prop::collection::vec((prop::collection::vec(a_turn, 0..8), role, 0..5000_u64), 0..30)
}
proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    /// The same as somebody counts who goes through all of it once for each number.
    #[test]
    fn the_sums_are_those_of_all_turns(chats in chats()) {
        let it = all(&chats);
        let since = [MIDNIGHT, NOW - 7 * DAY, NOW - 30 * DAY];
        let turns = || chats.iter().flat_map(|(turns, ..)| turns);
        let count = |which: &dyn Fn(&Turn) -> bool| since.map(|since| {
            let mine: Vec<_> = turns().filter(|turn| turn.at >= since && which(turn)).collect();
            (mine.len() as u64, mine.iter().map(|turn| turn.tokens).sum::<u64>(), mine.iter().map(|turn| turn.usd).sum::<f64>())
        });
        let there: BTreeSet<_> = turns().filter(|turn| turn.at >= since[2]).map(|turn| turn.provider.to_string()).collect();
        prop_assert_eq!(it.providers.iter().map(|it| it.name.to_string()).collect::<BTreeSet<_>>(), there);
        for provider in &it.providers {
            let used = provider.used.each_ref().map(|sum| (sum.turns.get(), sum.tokens.get(), sum.usd));
            prop_assert_eq!(used, count(&|turn| *turn.provider == *provider.name.as_str()));
            for model in &provider.models {
                let used = [&model.today, &model.week, &model.month].map(|sum| (sum.tokens.get(), sum.usd));
                let expected = count(&|turn| *turn.provider == *provider.name.as_str() && *turn.model == *model.model.as_str());
                prop_assert_eq!(used, expected.map(|(_, tokens, usd)| (tokens, usd)));
            }
        }
        // By role: whatever is folded together comes to the same.
        let helpers = || it.roles.iter().filter(|role| role.role.is_some());
        prop_assert!(helpers().count() <= 16);
        let periods = |role: &deckhand_protocol::view::RoleUsage| [role.today.clone(), role.week.clone(), role.month.clone()];
        let by_role = [0, 1, 2].map(|at| it.roles.iter().map(|role| periods(role)[at].clone()).fold((0, 0.0), |all, sum| (all.0 + sum.tokens.get(), all.1 + sum.usd)));
        prop_assert_eq!(by_role, count(&|_| true).map(|(_, tokens, usd)| (tokens, usd)));
        let files = since.map(|since| chats.iter().filter(|(turns, role, _)| role.is_some() && turns.iter().any(|turn| turn.at >= since)).count() as u64);
        prop_assert_eq!([0, 1, 2].map(|at| helpers().map(|role| periods(role)[at].runs.get()).sum::<u64>()), files);
        // How long one takes, for each that has a line of its own.
        let mut took: BTreeMap<&str, Vec<u64>> = BTreeMap::new();
        for (_, role, ms) in chats.iter().filter(|(turns, _, ms)| *ms > 0 && turns.iter().any(|turn| turn.at >= since[2])) {
            role.iter().for_each(|role| took.entry(role).or_default().push(*ms));
        }
        for role in helpers().filter(|role| role.role != Some(line("other"))) {
            let its = took.get(role.role.as_ref().unwrap().as_str()).map(|all| all.iter().sum::<u64>() / all.len() as u64);
            prop_assert_eq!(role.average_ms.map(|it| it.get()), its);
        }
    }
}
