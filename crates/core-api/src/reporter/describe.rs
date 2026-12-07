// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Evidence phrases for each kind of report item (Reporter's `engine/describe.py`).
//!
//! Phrases about a counterparty refer to it with `{obj}` ("it" / "them") and `{subj}` ("it" /
//! "each"), so two counterparties with the same evidence produce the same text and merge into
//! one item.
//!
//! Player-written text (donation reasons) is only quoted when short, with braces replaced so it
//! can't pass for a placeholder. The web page escapes everything on output.

use super::{blacklist::is_blacklist_source, checks::parse_time, report::Stored};
use chrono::{DateTime, Datelike, Utc};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

const QUOTE_MAX: usize = 30;

/// (actor, phrase): the renderer drops a repeated actor.
pub type Parts = Vec<(String, String)>;
pub type Vars = BTreeMap<String, String>;

pub fn duration(seconds: f64) -> String {
    let s = seconds.round().max(0.0) as i64;
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m {:02}s", s / 60, s % 60)
    } else if s < 86_400 {
        format!("{}h {:02}m", s / 3600, (s % 3600) / 60)
    } else {
        format!("{}d {}h", s / 86_400, (s % 86_400) / 3600)
    }
}

pub fn short_isk(value: f64) -> String {
    let v = value.abs();
    for (size, suffix) in [(1e12, "T"), (1e9, "B"), (1e6, "M"), (1e3, "K")] {
        if v >= size {
            let text = format!("{:.2}", v / size);
            let text = text.trim_end_matches('0').trim_end_matches('.');
            return format!("{text}{suffix}");
        }
    }
    format!("{} ISK", thousands(v.round() as i64))
}

fn thousands(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// "Sep 6", or "Jun 27, 2025" when it isn't this year.
pub fn day(d: Option<DateTime<Utc>>) -> String {
    let Some(d) = d else {
        return "?".into();
    };
    let text = format!("{} {}", d.format("%b"), d.day());
    if d.year() == Utc::now().year() {
        text
    } else {
        format!("{text}, {}", d.year())
    }
}

pub fn when(dates: &[Option<DateTime<Utc>>]) -> String {
    let mut dates: Vec<DateTime<Utc>> = dates.iter().flatten().copied().collect();
    dates.sort();
    let (Some(first), Some(last)) = (dates.first(), dates.last()) else {
        return String::new();
    };
    if first.date_naive() == last.date_naive() {
        format!(" on {}", day(Some(*first)))
    } else {
        format!(" between {} and {}", day(Some(*first)), day(Some(*last)))
    }
}

pub fn times(n: usize) -> String {
    match n {
        1 => "once".into(),
        2 => "twice".into(),
        n => format!("{n} times"),
    }
}

pub fn join<S: AsRef<str>>(items: &[S]) -> String {
    let items: Vec<&str> = items
        .iter()
        .map(AsRef::as_ref)
        .filter(|s| !s.is_empty())
        .collect();
    match items.len() {
        0 => String::new(),
        1 => items[0].to_string(),
        n => format!("{} and {}", items[..n - 1].join(", "), items[n - 1]),
    }
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

fn g(v: f64) -> String {
    // Python's "{:+g}" for standings.
    let text = if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    };
    if v >= 0.0 { format!("+{text}") } else { text }
}

pub fn start(f: &Stored) -> Option<DateTime<Utc>> {
    parse_time(f.evidence["window"]["start"].as_str())
}
pub fn end(f: &Stored) -> Option<DateTime<Utc>> {
    parse_time(f.evidence["window"]["end"].as_str())
}
fn ch(f: &Stored) -> String {
    f.character_name.clone().unwrap_or_else(|| "?".into())
}
pub fn subject_name(f: &Stored) -> String {
    f.evidence["subject"]["name"]
        .as_str()
        .unwrap_or("?")
        .to_string()
}
fn amount(f: &Stored) -> f64 {
    f.evidence["amount"].as_f64().unwrap_or(0.0)
}
fn ids(f: &Stored) -> Vec<i64> {
    f.evidence["source"]["ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .collect()
}
fn strs(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_string))
        .collect()
}
fn sorted_ci(mut v: Vec<String>) -> Vec<String> {
    v.sort_by_key(|s| s.to_lowercase());
    v.dedup();
    v
}

fn quote(text: &str) -> String {
    let text = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('{', "(")
        .replace('}', ")");
    let n = text.chars().count();
    if n > 0 && n <= QUOTE_MAX {
        format!(" marked \"{text}\"")
    } else {
        String::new()
    }
}

pub fn hostile_source(f: &Stored) -> Option<String> {
    let ev = &f.evidence;
    ev["hostile"]["source"]
        .as_str()
        .or(ev["hostile_source"].as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn hostile_entity(f: &Stored) -> Option<i64> {
    let ev = &f.evidence;
    ev["hostile"]["entity_id"]
        .as_i64()
        .or(ev["hostile_entity_id"].as_i64())
}

/// Everything linking one counterparty to the account.
#[derive(Default)]
pub struct Counterparty {
    pub parts: Parts,
    /// ISK or goods went both ways.
    pub both_ways: bool,
}

pub fn counterparty(
    subject_id: i64,
    findings: &[&Stored],
    own_names: &HashMap<i64, String>,
) -> Counterparty {
    let mut out = Counterparty::default();
    let by = |name: &str| -> Vec<&Stored> {
        findings
            .iter()
            .copied()
            .filter(|f| f.check_name == name)
            .collect()
    };
    let bursts = by("donor_burst");
    let in_burst: BTreeSet<i64> = bursts.iter().flat_map(|b| ids(b)).collect();
    let contracts_found = by("contract_with_unregistered");

    // ISK and items through the wallet journal, collapsed per own character.
    let mut flows: BTreeMap<String, BTreeMap<String, Vec<&Stored>>> = BTreeMap::new();
    let mut directions = BTreeSet::new();
    for f in by("isk_with_unregistered") {
        let rows = ids(f);
        let r = f.evidence["ref_type"].as_str().unwrap_or("");
        let direction = f.evidence["direction"].as_str().unwrap_or("").to_string();
        directions.insert(direction.clone());
        if !rows.is_empty() && rows.iter().all(|i| in_burst.contains(i)) {
            continue; // described with the burst
        }
        let kind = if r == "player_trading" {
            "trade".to_string()
        } else if r.starts_with("contract_") {
            if !contracts_found.is_empty() {
                continue; // the contract itself is described below
            }
            format!("contract_{direction}")
        } else {
            format!("donation_{direction}")
        };
        flows
            .entry(ch(f))
            .or_default()
            .entry(kind)
            .or_default()
            .push(f);
    }
    out.both_ways = directions.contains("in") && directions.contains("out");

    let total = |fs: &[&Stored]| fs.iter().map(|x| amount(x).abs()).sum::<f64>();
    let dates = |fs: &[&Stored]| when(&fs.iter().map(|x| start(x)).collect::<Vec<_>>());
    for (char, kinds) in &flows {
        let empty = Vec::new();
        let sent = kinds.get("donation_out").unwrap_or(&empty);
        let back = kinds.get("donation_in").unwrap_or(&empty);
        if !sent.is_empty() && !back.is_empty() {
            let both: Vec<&Stored> = sent.iter().chain(back.iter()).copied().collect();
            let phrase = if total(back) > total(sent) {
                format!(
                    "received {} from {{obj}} and sent {} back",
                    short_isk(total(back)),
                    short_isk(total(sent))
                )
            } else {
                format!(
                    "sent {{obj}} {} and got {} back",
                    short_isk(total(sent)),
                    short_isk(total(back))
                )
            };
            out.parts.push((char.clone(), phrase + &dates(&both)));
        } else if !sent.is_empty() {
            let n = if sent.len() > 1 {
                format!(" in {} donations", sent.len())
            } else {
                String::new()
            };
            let reason = if sent.len() == 1 {
                quote(sent[0].evidence["reason"].as_str().unwrap_or(""))
            } else {
                String::new()
            };
            out.parts.push((
                char.clone(),
                format!(
                    "sent {{obj}} {}{n}{reason}{}",
                    short_isk(total(sent)),
                    dates(sent)
                ),
            ));
        } else if !back.is_empty() {
            let n = if back.len() > 1 {
                format!(" in {} donations", back.len())
            } else {
                String::new()
            };
            let reason = if back.len() == 1 {
                quote(back[0].evidence["reason"].as_str().unwrap_or(""))
            } else {
                String::new()
            };
            out.parts.push((
                String::new(),
                format!(
                    "{{subj}} sent {char} {}{n}{reason}{}",
                    short_isk(total(back)),
                    dates(back)
                ),
            ));
        }
        if let Some(trades) = kinds.get("trade") {
            let value = total(trades);
            let extra = if value > 0.0 {
                format!(" ({} changed hands)", short_isk(value))
            } else {
                String::new()
            };
            out.parts.push((
                char.clone(),
                format!(
                    "traded items with {{obj}} {}{extra}{}",
                    times(trades.len()),
                    dates(trades)
                ),
            ));
        }
        for (kind, actor, verb) in [
            ("contract_out", char.clone(), "paid {obj}".to_string()),
            (
                "contract_in",
                String::new(),
                format!("{{subj}} paid {char}"),
            ),
        ] {
            if let Some(fs) = kinds.get(kind) {
                let what = if fs.len() == 1 {
                    "a contract".to_string()
                } else {
                    format!("{} contracts", fs.len())
                };
                out.parts.push((
                    actor,
                    format!("{verb} {} for {what}{}", short_isk(total(fs)), dates(fs)),
                ));
            }
        }
    }

    // Identical contracts are one phrase with a count.
    let mut contracts = contracts_found.clone();
    contracts.sort_by_key(|f| start(f));
    let mut same: Vec<((String, String), usize)> = Vec::new();
    for f in &contracts {
        let key = contract(f);
        match same.iter_mut().find(|(k, _)| *k == key) {
            Some((_, n)) => *n += 1,
            None => same.push((key, 1)),
        }
    }
    let shown: Vec<_> = same.iter().take(3).cloned().collect();
    for ((actor, phrase), n) in &shown {
        let count = if *n > 1 {
            format!(" ({})", times(*n))
        } else {
            String::new()
        };
        out.parts.push((actor.clone(), format!("{phrase}{count}")));
    }
    let rest = contracts.len() - shown.iter().map(|s| s.1).sum::<usize>();
    if rest > 0 {
        out.parts.push((
            String::new(),
            format!(
                "{rest} more contract{} with {{obj}}",
                if rest == 1 { "" } else { "s" }
            ),
        ));
    }

    let mut bursts = bursts;
    bursts.sort_by_key(|f| start(f));
    for b in bursts {
        let payers = b.evidence["payers"].as_array().cloned().unwrap_or_default();
        let Some(mine) = payers.iter().find(|p| p["id"].as_i64() == Some(subject_id)) else {
            continue;
        };
        let span = match (start(b), end(b)) {
            (Some(s), e) => duration((e.unwrap_or(s) - s).num_seconds() as f64),
            _ => "?".into(),
        };
        let mut own: Vec<String> = payers
            .iter()
            .filter_map(|p| p["id"].as_i64().and_then(|i| own_names.get(&i)).cloned())
            .collect();
        own.sort();
        let note = if own.is_empty() {
            String::new()
        } else {
            format!(" (payers on this account: {})", join(&own))
        };
        out.parts.push((
            String::new(),
            format!(
                "on {} {{subj}} paid {} {} as part of a burst of {} payers within {span}{note}",
                day(start(b)),
                subject_name(b),
                short_isk(mine["amount"].as_f64().unwrap_or(0.0)),
                payers.len()
            ),
        ));
    }

    for f in by("shared_watched_contact")
        .into_iter()
        .chain(by("watched_contact_single"))
    {
        let on = strs(&f.evidence["watched_on"]);
        let verb = if on.len() > 1 { "have" } else { "has" };
        out.parts.push((
            join(&on),
            format!(
                "{verb} {{obj}} watched at {}",
                g(f.evidence["standing"].as_f64().unwrap_or(0.0))
            ),
        ));
    }

    for f in by("shared_corp_history") {
        let shared = f.evidence["shared"].as_array().cloned().unwrap_or_default();
        let together: Vec<&Value> = shared
            .iter()
            .filter(|s| s["together"].as_bool().unwrap_or(false))
            .collect();
        let pool: Vec<&Value> = if together.is_empty() {
            shared.iter().collect()
        } else {
            together
        };
        let shown: Vec<&Value> = pool.into_iter().take(2).collect();
        for s in &shown {
            let char = s["character"].as_str().unwrap_or("?").to_string();
            let corp = s["corporation"].as_str().unwrap_or("?");
            if s["together"].as_bool().unwrap_or(false) {
                let apart = s["apart_days"].as_f64().unwrap_or(0.0);
                let days = apart.ceil() as i64;
                let gap = if apart < 1.0 {
                    "on the same day as {obj}".to_string()
                } else if days == 1 {
                    "within a day of {obj}".to_string()
                } else {
                    format!("within {days} days of {{obj}}")
                };
                out.parts.push((char, format!("joined {corp} {gap}")));
            } else {
                out.parts
                    .push((char, format!("was in {corp} at the same time as {{obj}}")));
            }
        }
        if shared.len() > shown.len() {
            let more = shared.len() - shown.len();
            out.parts.push((
                String::new(),
                format!(
                    "{more} more shared corp{}",
                    if more == 1 { "" } else { "s" }
                ),
            ));
        }
    }

    for f in by("fresh_character") {
        let age = f.evidence["age_days"].as_f64().unwrap_or(0.0);
        let days = age.round() as i64;
        let made = if age < 1.0 {
            "the same day as".to_string()
        } else {
            format!("{days} day{} before", if days == 1 { "" } else { "s" })
        };
        out.parts.push((
            String::new(),
            format!("{{subj}} was created {made} the first dealing with this account"),
        ));
    }
    out
}

fn contract(f: &Stored) -> (String, String) {
    let ev = &f.evidence;
    let char = ch(f);
    let price = short_isk(amount(f));
    let status_raw = ev["status"].as_str().unwrap_or("");
    let status = match status_raw {
        "outstanding" => ", still open".to_string(),
        "in_progress" => ", in progress".to_string(),
        "finished" => String::new(),
        "deleted" => ", since deleted".to_string(),
        other => format!(", {}", other.replace('_', " ")),
    };
    let kind = ev["contract_type"].as_str().unwrap_or("contract");
    let date = format!(" on {}", day(start(f)));
    let issued = ev["direction"].as_str() == Some("issued");
    if ev["giveaway"].as_bool().unwrap_or(false) {
        return (
            char,
            format!("offered {{obj}} an item exchange for {price}{date}{status}"),
        );
    }
    match kind {
        "item_exchange" if issued => (
            char,
            format!("sold {{obj}} items by contract for {price}{date}{status}"),
        ),
        "item_exchange" => (
            String::new(),
            format!("{{subj}} sold {char} items by contract for {price}{date}{status}"),
        ),
        "courier" => {
            let who = if issued {
                "set up a courier contract for {obj}"
            } else {
                "hauled a courier contract for {obj}"
            };
            (char, format!("{who}{date}{status}"))
        }
        k => (
            String::new(),
            format!(
                "{char} and {{obj}} had a {} contract{date}{status}",
                k.replace('_', " ")
            ),
        ),
    }
}

pub fn hostile_why(ev: &Value) -> String {
    let via = ev["hostile_via"]
        .as_str()
        .or(ev["hostile"]["via"].as_str())
        .unwrap_or("");
    let source = ev["hostile_source"]
        .as_str()
        .or(ev["hostile"]["source"].as_str())
        .unwrap_or("hostile list");
    let indirect = !via.is_empty() && via != "direct";
    if is_blacklist_source(source) {
        if indirect {
            format!("its {via} is on the {source}")
        } else {
            format!("on the {source}")
        }
    } else if indirect {
        format!("its {via} is hostile: {source}")
    } else {
        source.to_string()
    }
}

pub fn hostile_parts(findings: &[&Stored]) -> Parts {
    let mut parts = Vec::new();
    for f in findings
        .iter()
        .filter(|x| x.check_name == "hostile_standings")
    {
        let by = strs(&f.evidence["set_by"]);
        parts.push((
            join(&by),
            format!(
                "{} {{obj}} at {}",
                if by.len() > 1 { "have" } else { "has" },
                g(f.evidence["standing"].as_f64().unwrap_or(0.0))
            ),
        ));
    }
    let mails: Vec<&&Stored> = findings
        .iter()
        .filter(|x| x.check_name == "hostile_mail")
        .collect();
    if !mails.is_empty() {
        let chars: BTreeSet<String> = mails.iter().map(|m| ch(m)).collect();
        let n = mails.iter().map(|m| ids(m)).collect::<BTreeSet<_>>().len();
        parts.push((
            String::new(),
            format!(
                "{} with {{obj}} on {}{}",
                plural(n, "mail"),
                join(&chars.into_iter().collect::<Vec<_>>()),
                when(&mails.iter().map(|m| start(m)).collect::<Vec<_>>())
            ),
        ));
    }
    parts
}

/// Template variables for a liquidation, or None if every outflow now goes to a character on
/// Sovrel (paying a corp mate on Sovrel after selling is ordinary).
pub fn liquidation_vars(f: &Stored, kind_of: &HashMap<i64, &'static str>) -> Option<Vars> {
    let ev = &f.evidence;
    let (s, e) = (start(f), end(f));
    let outsiders: Vec<&Value> = ev["outflows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|o| {
            o["id"]
                .as_i64()
                .is_some_and(|i| kind_of.get(&i).copied().unwrap_or("none") == "none")
        })
        .collect();
    let first = outsiders.first()?;
    let name = first["name"].as_str().unwrap_or("?");
    let sent = parse_time(first["date"].as_str());
    let gap = match (sent, e) {
        (Some(sent), Some(e)) if sent >= e => format!(
            " {} after the last sale",
            duration((sent - e).num_seconds() as f64)
        ),
        _ => String::new(),
    };
    let value = first["amount"].as_f64().unwrap_or(0.0);
    let mut outflow = if first["kind"].as_str() == Some("contract") {
        format!("gave {name} an item exchange for {}{gap}", short_isk(value))
    } else if value == 0.0 {
        format!("traded items to {name}{gap}")
    } else {
        format!("sent {} to {name}{gap}", short_isk(value))
    };
    if outsiders.len() > 1 {
        outflow += &format!(
            " (and {} more outflow{} to others)",
            outsiders.len() - 1,
            if outsiders.len() > 2 { "s" } else { "" }
        );
    }
    let items: Vec<String> = ev["items"]
        .as_array()
        .into_iter()
        .flatten()
        .take(3)
        .filter_map(|i| i["name"].as_str().map(str::to_string))
        .collect();
    let count = ev["count"].as_u64().unwrap_or(1);
    let span = match (s, e) {
        (Some(s), Some(e)) if count > 1 && e != s => format!(
            "{count} sales over {}",
            duration((e - s).num_seconds() as f64)
        ),
        _ => "a single sale".into(),
    };
    Some(Vars::from([
        ("char".into(), ch(f)),
        ("sold".into(), short_isk(amount(f))),
        ("span".into(), span),
        ("date".into(), day(s)),
        ("outflow".into(), outflow),
        ("party".into(), name.to_string()),
        ("items".into(), join(&items)),
    ]))
}

fn top_sources(sources: &BTreeMap<String, usize>, n: usize) -> String {
    let mut v: Vec<(&String, &usize)> = sources.iter().filter(|(s, _)| !s.is_empty()).collect();
    v.sort_by_key(|(_, c)| std::cmp::Reverse(**c));
    join(
        &v.into_iter()
            .take(n)
            .map(|(s, _)| s.clone())
            .collect::<Vec<_>>(),
    )
}

/// Every ISK or contract dealing with members of hostile groups, in one summary.
pub fn hostile_dealings(findings: &[&Stored]) -> (Vars, Parts) {
    let mut people: BTreeMap<i64, (String, f64)> = BTreeMap::new();
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    let mut chars = BTreeSet::new();
    let mut sources: BTreeMap<String, usize> = BTreeMap::new();
    let mut total = 0.0;
    for f in findings {
        let p = people
            .entry(f.subject_id.unwrap_or(0))
            .or_insert((subject_name(f), 0.0));
        chars.insert(ch(f));
        *sources
            .entry(
                f.evidence["hostile"]["source"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
            )
            .or_default() += 1;
        if f.check_name == "contract_with_unregistered" {
            *kinds.entry("contract").or_default() += 1;
            continue; // its money is already counted from the journal, if any
        }
        let r = f.evidence["ref_type"].as_str().unwrap_or("");
        let k = if r == "player_trading" {
            "trade"
        } else if r.starts_with("contract_") {
            "contract"
        } else {
            "donation"
        };
        *kinds.entry(k).or_default() += 1;
        p.1 += amount(f).abs();
        total += amount(f).abs();
    }
    let word = |k: &str, n: usize| -> String {
        let (one, many) = match k {
            "donation" => ("donation", "donations"),
            "trade" => ("item trade", "item trades"),
            _ => ("contract payment", "contract payments"),
        };
        format!("{n} {}", if n == 1 { one } else { many })
    };
    let mut kv: Vec<(&&str, &usize)> = kinds.iter().collect();
    kv.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
    let breakdown = join(&kv.iter().map(|(k, n)| word(k, **n)).collect::<Vec<_>>());
    let mut top: Vec<&(String, f64)> = people.values().collect();
    top.sort_by(|a, b| b.1.total_cmp(&a.1));
    let largest = join(
        &top.iter()
            .take(3)
            .filter(|p| p.1 > 0.0)
            .map(|p| format!("{} ({})", p.0, short_isk(p.1)))
            .collect::<Vec<_>>(),
    );
    let mut parts = vec![(
        join(&chars.into_iter().collect::<Vec<_>>()),
        format!(
            "had {breakdown} with them{}",
            when(&findings.iter().map(|f| start(f)).collect::<Vec<_>>())
        ),
    )];
    if total > 0.0 {
        parts.push((String::new(), format!("{} moved in all", short_isk(total))));
    }
    if !largest.is_empty() {
        parts.push((String::new(), format!("the largest with {largest}")));
    }
    let names = if people.len() == 1 {
        people
            .values()
            .next()
            .map(|p| p.0.clone())
            .unwrap_or_default()
    } else {
        format!("{} characters", people.len())
    };
    (
        Vars::from([
            ("people".into(), names),
            ("why".into(), top_sources(&sources, 2)),
        ]),
        parts,
    )
}

/// Mail with members of hostile groups: how many, with whom, when. Never subjects.
pub fn hostile_mail_summary(findings: &[&Stored]) -> (Vars, Parts) {
    let mut per_person: BTreeMap<i64, (String, BTreeSet<Vec<i64>>)> = BTreeMap::new();
    let mut chars = BTreeSet::new();
    let mut sources: BTreeMap<String, usize> = BTreeMap::new();
    let mut mails = BTreeSet::new();
    for f in findings {
        let rows = ids(f);
        mails.insert(rows.clone());
        per_person
            .entry(f.subject_id.unwrap_or(0))
            .or_insert((subject_name(f), BTreeSet::new()))
            .1
            .insert(rows);
        chars.insert(ch(f));
        *sources
            .entry(
                f.evidence["hostile_source"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
            )
            .or_default() += 1;
    }
    let mut top: Vec<&(String, BTreeSet<Vec<i64>>)> = per_person.values().collect();
    top.sort_by_key(|p| (std::cmp::Reverse(p.1.len()), p.0.to_lowercase()));
    let top: Vec<_> = top.into_iter().take(3).collect();
    let most = join(
        &top.iter()
            .map(|p| format!("{} ({})", p.0, p.1.len()))
            .collect::<Vec<_>>(),
    );
    let count = per_person.len();
    let mut parts = vec![(
        join(&chars.into_iter().collect::<Vec<_>>()),
        format!(
            "had {} with them{}",
            plural(mails.len(), "mail"),
            when(&findings.iter().map(|f| start(f)).collect::<Vec<_>>())
        ),
    )];
    if count > 1 {
        parts.push((String::new(), format!("most with {most}")));
    }
    let first = top.first().map(|p| p.0.clone()).unwrap_or_default();
    (
        Vars::from([
            (
                "people".into(),
                if count > 1 {
                    plural(count, "character")
                } else {
                    first.clone()
                },
            ),
            ("why".into(), top_sources(&sources, 2)),
            ("top".into(), first),
        ]),
        parts,
    )
}

/// The account's characters in a hostile group, plus contact with that group's members, which
/// is expected for someone in it. Returns (vars, parts, group names).
pub fn hostile_membership(findings: &[&Stored]) -> (Vars, Parts, Vec<String>) {
    let memberships: Vec<&&Stored> = findings
        .iter()
        .filter(|f| f.check_name == "hostile_membership")
        .collect();
    let rest: Vec<&&Stored> = findings
        .iter()
        .filter(|f| f.check_name != "hostile_membership")
        .collect();
    let groups = sorted_ci(memberships.iter().map(|f| subject_name(f)).collect());
    // A character listed itself is the group: it isn't "in" anything.
    let chars = sorted_ci(
        memberships
            .iter()
            .filter(|f| f.evidence["hostile_via"].as_str() != Some("direct"))
            .flat_map(|f| strs(&f.evidence["characters"]))
            .collect(),
    );
    let mut parts = Vec::new();
    if !chars.is_empty() {
        parts.push((
            join(&chars),
            format!(
                "{} in {{obj}} now",
                if chars.len() > 1 { "are" } else { "is" }
            ),
        ));
    }
    let mut counts = Vec::new();
    let mails: BTreeSet<Vec<i64>> = rest
        .iter()
        .filter(|f| f.check_name == "hostile_mail")
        .map(|f| ids(f))
        .collect();
    if !mails.is_empty() {
        counts.push(plural(mails.len(), "mail"));
    }
    let money = rest
        .iter()
        .filter(|f| {
            f.check_name == "isk_with_unregistered" || f.check_name == "contract_with_unregistered"
        })
        .count();
    if money > 0 {
        let s = if money == 1 { "" } else { "s" };
        counts.push(format!("{money} trade{s} or payment{s}"));
    }
    let fleets: BTreeSet<i64> = rest
        .iter()
        .filter(|f| f.check_name == "hostile_fleet")
        .flat_map(|f| ids(f))
        .collect();
    if !fleets.is_empty() {
        counts.push(format!("{} together", plural(fleets.len(), "kill")));
    }
    let standings = rest
        .iter()
        .filter(|f| f.check_name == "hostile_standings")
        .count();
    if standings > 0 {
        counts.push(plural(standings, "positive standing"));
    }
    if !counts.is_empty() {
        let whose = if chars.is_empty() {
            "their contacts there"
        } else {
            "fellow members"
        };
        parts.push((
            String::new(),
            format!(
                "contact with {whose} ({}) is expected and isn't listed separately",
                join(&counts)
            ),
        ));
    }
    let why: BTreeSet<String> = memberships
        .iter()
        .filter_map(|f| f.evidence["hostile_source"].as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    (
        Vars::from([("why".into(), join(&why.into_iter().collect::<Vec<_>>()))]),
        parts,
        groups,
    )
}

/// Every dealing with blacklisted characters or members of blacklisted groups.
pub fn blacklist_contact(findings: &[&Stored]) -> (Vars, Parts) {
    let mut people: BTreeMap<i64, String> = BTreeMap::new();
    let mut chars = BTreeSet::new();
    let mut sources: BTreeMap<String, usize> = BTreeMap::new();
    let mut vias = BTreeSet::new();
    let (mut mails, mut money, mut standings, mut fleets) =
        (BTreeSet::new(), Vec::new(), 0usize, BTreeSet::new());
    for f in findings {
        let ev = &f.evidence;
        people
            .entry(f.subject_id.unwrap_or(0))
            .or_insert_with(|| subject_name(f));
        *sources
            .entry(hostile_source(f).unwrap_or_else(|| "blacklist".into()))
            .or_default() += 1;
        let via = ev["hostile_via"]
            .as_str()
            .or(ev["hostile"]["via"].as_str())
            .unwrap_or("direct");
        vias.insert(if via == "direct" { "direct" } else { "group" });
        match f.check_name.as_str() {
            "hostile_mail" => {
                mails.insert(ids(f));
                chars.insert(ch(f));
            }
            "hostile_standings" => {
                standings += 1;
                chars.extend(strs(&ev["set_by"]));
            }
            "hostile_fleet" => {
                fleets.extend(ids(f));
                chars.extend(strs(&ev["characters"]));
            }
            _ => {
                money.push(*f);
                chars.insert(ch(f));
            }
        }
    }
    let mut counts = Vec::new();
    if !money.is_empty() {
        let total: f64 = money
            .iter()
            .filter(|f| f.check_name == "isk_with_unregistered")
            .map(|f| amount(f).abs())
            .sum();
        let moved = if total > 0.0 {
            format!(" ({} in all)", short_isk(total))
        } else {
            String::new()
        };
        let s = if money.len() == 1 { "" } else { "s" };
        counts.push(format!("{} trade{s} or payment{s}{moved}", money.len()));
    }
    if !mails.is_empty() {
        counts.push(plural(mails.len(), "mail"));
    }
    if standings > 0 {
        counts.push(plural(standings, "positive standing"));
    }
    if !fleets.is_empty() {
        counts.push(format!("{} together", plural(fleets.len(), "kill")));
    }
    chars.remove("?");
    let parts = vec![(
        join(&sorted_ci(chars.into_iter().collect())),
        format!(
            "had {} with them{}",
            join(&counts),
            when(&findings.iter().map(|f| start(f)).collect::<Vec<_>>())
        ),
    )];
    let names = sorted_ci(people.into_values().collect());
    let people_text = if names.len() == 1 {
        names[0].clone()
    } else {
        format!(
            "{} characters ({}{})",
            names.len(),
            join(&names[..names.len().min(3)]),
            if names.len() > 3 { ", ..." } else { "" }
        )
    };
    let label = sources
        .iter()
        .max_by_key(|(_, n)| **n)
        .map(|(s, _)| s.clone())
        .unwrap_or_else(|| "blacklist".into());
    let why = match (vias.contains("direct"), vias.contains("group")) {
        (true, false) => format!("on the {label}"),
        (false, true) => format!("in a corporation or alliance on the {label}"),
        _ => format!("on the {label}, or in a corporation or alliance on it"),
    };
    (
        Vars::from([("people".into(), people_text), ("why".into(), why)]),
        parts,
    )
}

/// Template variables for a corp cluster, or None once fewer than `minimum` of its members
/// are still off Sovrel.
pub fn cluster_vars(
    f: &Stored,
    kind_of: &HashMap<i64, &'static str>,
    minimum: usize,
) -> Option<Vars> {
    let members: Vec<String> = f.evidence["members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| {
            m["id"]
                .as_i64()
                .is_some_and(|i| kind_of.get(&i).copied().unwrap_or("none") == "none")
        })
        .map(|m| m["name"].as_str().unwrap_or("?").to_string())
        .collect();
    if members.len() < minimum {
        return None;
    }
    let shown = if members.len() <= 4 {
        join(&members)
    } else {
        format!("{} and {} more", members[..4].join(", "), members.len() - 4)
    };
    Some(Vars::from([
        ("count".into(), members.len().to_string()),
        ("people".into(), shown),
    ]))
}

/// Kills of pilots who were in a home corp or alliance at the time.
pub fn awox_summary(findings: &[&Stored]) -> (Vars, Parts) {
    let mut sorted: Vec<&Stored> = findings.to_vec();
    sorted.sort_by_key(|f| start(f));
    let mut by_char: Vec<(String, Vec<&Stored>)> = Vec::new();
    for f in sorted {
        let c = ch(f);
        match by_char.iter_mut().find(|(k, _)| *k == c) {
            Some((_, v)) => v.push(f),
            None => by_char.push((c, vec![f])),
        }
    }
    let mut parts = Vec::new();
    for (char, fs) in &by_char {
        let shown: Vec<String> = fs[fs.len().saturating_sub(3)..]
            .iter()
            .map(|f| {
                format!(
                    "{} ({}, {}, {})",
                    subject_name(f),
                    f.evidence["victim_group"].as_str().unwrap_or("?"),
                    short_isk(amount(f)),
                    day(start(f))
                )
            })
            .collect();
        let more = if fs.len() > 3 {
            format!(" and {} more", fs.len() - 3)
        } else {
            String::new()
        };
        parts.push((char.clone(), format!("killed {}{more}", join(&shown))));
    }
    let victims = sorted_ci(findings.iter().map(|f| subject_name(f)).collect());
    let people = if victims.len() == 1 {
        victims[0].clone()
    } else {
        format!("{} pilots", victims.len())
    };
    (
        Vars::from([
            ("people".into(), people),
            ("count".into(), findings.len().to_string()),
            ("kills".into(), plural(findings.len(), "kill")),
        ]),
        parts,
    )
}

/// Kills flown alongside pilots of hostile groups, per group.
pub fn fleet_summary(findings: &[&Stored]) -> (Vars, Parts) {
    let mut sorted: Vec<&Stored> = findings.to_vec();
    sorted.sort_by_key(|f| std::cmp::Reverse(f.evidence["count"].as_u64().unwrap_or(0)));
    let mut parts = Vec::new();
    let mut chars = Vec::new();
    let mut sources: BTreeMap<String, usize> = BTreeMap::new();
    for f in &sorted {
        let ev = &f.evidence;
        chars.extend(strs(&ev["characters"]));
        *sources
            .entry(ev["hostile_source"].as_str().unwrap_or("").to_string())
            .or_default() += 1;
        let n = ev["count"].as_u64().unwrap_or(0) as usize;
        let pilots: Vec<String> = ev["pilots"]
            .as_array()
            .into_iter()
            .flatten()
            .take(3)
            .map(|p| p["name"].as_str().unwrap_or("?").to_string())
            .collect();
        let pilots = join(&pilots);
        parts.push((
            String::new(),
            format!(
                "{} with {}{}{}",
                plural(n, "kill"),
                subject_name(f),
                if pilots.is_empty() {
                    String::new()
                } else {
                    format!(" ({pilots})")
                },
                when(&[start(f), end(f)])
            ),
        ));
    }
    let groups: Vec<String> = findings.iter().map(|f| subject_name(f)).collect();
    (
        Vars::from([
            (
                "people".into(),
                if groups.len() == 1 {
                    groups[0].clone()
                } else {
                    format!("{} hostile groups", groups.len())
                },
            ),
            ("who_flew".into(), join(&sorted_ci(chars))),
            ("why".into(), top_sources(&sources, 2)),
        ]),
        parts,
    )
}

pub fn corp_stay_vars(f: &Stored) -> Vars {
    let days = f.evidence["days"]
        .as_f64()
        .map(|d| {
            if d.fract() == 0.0 {
                format!("{}", d as i64)
            } else {
                format!("{d}")
            }
        })
        .unwrap_or_else(|| "?".into());
    Vars::from([
        ("char".into(), ch(f)),
        ("days".into(), days),
        ("date".into(), day(end(f))),
        ("why".into(), hostile_why(&f.evidence)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(short_isk(1_500_000_000.0), "1.5B");
        assert_eq!(short_isk(-2_000_000.0), "2M");
        assert_eq!(short_isk(950.0), "950 ISK");
        assert_eq!(join(&["a", "b", "c"]), "a, b and c");
        assert_eq!(duration(3725.0), "1h 02m");
        assert_eq!(g(10.0), "+10");
        assert_eq!(g(-5.5), "-5.5");
        assert_eq!(quote("hi {x}"), " marked \"hi (x)\"");
        assert_eq!(quote(&"x".repeat(40)), "");
    }
}
